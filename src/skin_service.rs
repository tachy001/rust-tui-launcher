use anyhow::{bail, Context, Result};
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use std::{fs, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkinImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub type Avatar8x8 = [[[u8; 3]; 8]; 8];

/// Decode an 8-bit RGB/RGBA/Indexed PNG into RGBA pixels without external image crates.
pub fn decode_skin_png(bytes: &[u8]) -> Result<SkinImage> {
    decode_png_max(bytes, 2048)
}

/// Decode an 8-bit RGB/RGBA/Indexed PNG up to `max_dim` pixels per side.
pub fn decode_png_max(bytes: &[u8], max_dim: u32) -> Result<SkinImage> {
    const SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 8 || &bytes[..8] != SIG {
        bail!("不是有效的 PNG 图片");
    }
    let mut pos = 8usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut color_type = 0u8;
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    let mut idat = Vec::new();

    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start.saturating_add(len);
        if data_end + 4 > bytes.len() {
            bail!("PNG 数据块截断");
        }
        let data = &bytes[data_start..data_end];
        match kind {
            b"IHDR" => {
                if data.len() < 13 {
                    bail!("PNG IHDR 无效");
                }
                width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                let bit_depth = data[8];
                color_type = data[9];
                if width == 0 || height == 0 || width > max_dim || height > max_dim {
                    bail!("PNG 尺寸超出支持范围");
                }
                if bit_depth != 8 || !matches!(color_type, 2 | 3 | 6) {
                    bail!("仅支持 8-bit RGB / RGBA / 索引色 PNG");
                }
            }
            b"PLTE" => {
                for &chunk in data.as_chunks::<3>().0 {
                    palette.push(chunk);
                }
            }
            b"tRNS" => trns = data.to_vec(),
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        pos = data_end + 4;
    }

    let bpp = match color_type {
        2 => 3usize,
        3 => 1usize,
        6 => 4usize,
        _ => bail!("不支持的 PNG 颜色类型"),
    };
    let stride = width as usize * bpp;
    let expected_raw = (stride + 1) * height as usize;
    let raw = crate::deflate_codec::zlib_decompress_bounded(&idat, expected_raw + 1024)?;
    if raw.len() < expected_raw {
        bail!("PNG 像素数据长度不足");
    }

    let mut recon = vec![0u8; height as usize * stride];
    for y in 0..height as usize {
        let filter = raw[y * (stride + 1)];
        let src = &raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        let row_start = y * stride;
        for x in 0..stride {
            let left = if x >= bpp {
                recon[row_start + x - bpp]
            } else {
                0
            };
            let up = if y > 0 {
                recon[(y - 1) * stride + x]
            } else {
                0
            };
            let up_left = if x >= bpp && y > 0 {
                recon[(y - 1) * stride + x - bpp]
            } else {
                0
            };
            let val = match filter {
                0 => src[x],
                1 => src[x].wrapping_add(left),
                2 => src[x].wrapping_add(up),
                3 => src[x].wrapping_add(((u16::from(left) + u16::from(up)) / 2) as u8),
                4 => src[x].wrapping_add(paeth(left, up, up_left)),
                _ => bail!("不支持的 PNG 滤波类型：{filter}"),
            };
            recon[row_start + x] = val;
        }
    }

    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    match color_type {
        6 => rgba.extend_from_slice(&recon),
        2 => {
            for &px in recon.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        3 => {
            for &idx in &recon {
                let rgb = palette.get(usize::from(idx)).copied().unwrap_or([0, 0, 0]);
                let alpha = trns.get(usize::from(idx)).copied().unwrap_or(255);
                rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], alpha]);
            }
        }
        _ => {}
    }

    Ok(SkinImage {
        width,
        height,
        rgba,
    })
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let a = i32::from(a);
    let b = i32::from(b);
    let c = i32::from(c);
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}

pub fn extract_avatar_8x8(skin: &SkinImage) -> Result<Avatar8x8> {
    if skin.width < 64 || skin.height < 32 {
        bail!("皮肤图片尺寸至少应为 64x32");
    }
    let scale = (skin.width / 64).max(1) as usize;
    let mut out = [[[0u8; 3]; 8]; 8];
    let sample = |x: usize, y: usize| -> [u8; 4] {
        let px = x * scale;
        let py = y * scale;
        let idx = (py * skin.width as usize + px) * 4;
        [
            skin.rgba[idx],
            skin.rgba[idx + 1],
            skin.rgba[idx + 2],
            skin.rgba[idx + 3],
        ]
    };
    for (y, row) in out.iter_mut().enumerate() {
        for (x, cell) in row.iter_mut().enumerate() {
            let base = sample(8 + x, 8 + y);
            let hat = sample(40 + x, 8 + y);
            let a = u16::from(hat[3]);
            let inv = 255 - a;
            *cell = [
                ((u16::from(hat[0]) * a + u16::from(base[0]) * inv) / 255) as u8,
                ((u16::from(hat[1]) * a + u16::from(base[1]) * inv) / 255) as u8,
                ((u16::from(hat[2]) * a + u16::from(base[2]) * inv) / 255) as u8,
            ];
        }
    }
    Ok(out)
}

pub fn render_avatar_lines(avatar: &Avatar8x8) -> Vec<Line<'static>> {
    (0..4)
        .map(|row| {
            let top_y = row * 2;
            let bot_y = top_y + 1;
            let spans = (0..8)
                .map(|x| {
                    let t = avatar[top_y][x];
                    let b = avatar[bot_y][x];
                    Span::styled(
                        "▀",
                        Style::default()
                            .fg(Color::Rgb(t[0], t[1], t[2]))
                            .bg(Color::Rgb(b[0], b[1], b[2])),
                    )
                })
                .collect::<Vec<_>>();
            Line::from(spans)
        })
        .collect()
}

pub fn save_offline_skin(uuid: &str, png_path: &Path) -> Result<()> {
    let bytes = fs::read(png_path).context("读取皮肤文件失败")?;
    let skin = decode_skin_png(&bytes)?;
    if skin.width < 64 || skin.height < 32 {
        bail!("无效的 Minecraft 皮肤尺寸");
    }
    let dir = crate::paths::data_dir().join("skins");
    fs::create_dir_all(&dir)?;
    crate::storage::atomic_write(&dir.join(format!("{uuid}.png")), &bytes)
}

pub fn load_cached_avatar(key: &str) -> Option<Avatar8x8> {
    let safe: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let path = crate::paths::data_dir()
        .join("cache/avatars")
        .join(format!("{safe}.png"));
    let bytes = fs::read(path).ok()?;
    let skin = decode_skin_png(&bytes).ok()?;
    extract_avatar_8x8(&skin).ok()
}

pub fn account_avatar_or_default(
    account: Option<&crate::accounts::Account>,
    fallback_name: &str,
) -> Avatar8x8 {
    if let Some(acc) = account {
        let uuid = acc.id.strip_prefix("offline:").unwrap_or(&acc.profile_uuid);
        if !uuid.is_empty() {
            let skin_path = crate::paths::data_dir()
                .join("skins")
                .join(format!("{uuid}.png"));
            if let Ok(bytes) = fs::read(&skin_path) {
                if let Ok(skin) = decode_skin_png(&bytes) {
                    if let Ok(avatar) = extract_avatar_8x8(&skin) {
                        return avatar;
                    }
                }
            }
        }
        if let Some(cached) = load_cached_avatar(&acc.id) {
            return cached;
        }
    }
    let seed_str = account.map(|a| a.id.as_str()).unwrap_or(fallback_name);
    let hash = crate::deflate_codec::crc32(seed_str.as_bytes());
    let hair = [
        ((hash >> 16) & 0x5f) as u8 + 30,
        ((hash >> 8) & 0x4f) as u8 + 20,
        (hash & 0x3f) as u8 + 15,
    ];
    let skin_tone = [218u8, 174, 140];
    let eye_white = [245u8, 245, 245];
    let pupil = [
        45u8,
        ((hash >> 4) & 0x5f) as u8 + 60,
        ((hash >> 12) & 0x6f) as u8 + 90,
    ];
    let mouth = [150u8, 92, 74];
    let mut avatar = [[skin_tone; 8]; 8];
    avatar[0] = [hair; 8];
    avatar[1] = [hair; 8];
    avatar[2][0] = hair;
    avatar[2][7] = hair;
    avatar[4][1] = eye_white;
    avatar[4][2] = pupil;
    avatar[4][5] = pupil;
    avatar[4][6] = eye_white;
    avatar[6][3] = mouth;
    avatar[6][4] = mouth;
    avatar
}

pub fn sync_instance_offline_skin(game_dir: &Path, username: &str, uuid: &str) -> Result<bool> {
    let src = crate::paths::data_dir()
        .join("skins")
        .join(format!("{uuid}.png"));
    if !src.is_file() {
        return Ok(false);
    }
    let bytes = fs::read(&src).context("读取离线皮肤文件失败")?;
    let csl_dir = game_dir.join("CustomSkinLoader/LocalSkin/skins");
    fs::create_dir_all(&csl_dir)?;
    crate::storage::atomic_write(&csl_dir.join(format!("{username}.png")), &bytes)?;

    let rp_dir = game_dir.join("resourcepacks");
    fs::create_dir_all(&rp_dir)?;
    let rp_zip = rp_dir.join("tui-mc-offline-skin.zip");
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("pack.mcmeta", opts)?;
        zip.write_all(br#"{"pack":{"pack_format":15,"description":"tui-launcher offline skin"}}"#)?;
        for target in [
            "assets/minecraft/textures/entity/player/wide/steve.png",
            "assets/minecraft/textures/entity/steve.png",
        ] {
            zip.start_file(target, opts)?;
            zip.write_all(&bytes)?;
        }
        zip.finish()?;
    }
    crate::storage::atomic_write(&rp_zip, &cursor.into_inner())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deflate_codec::crc32;

    fn make_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        push_chunk(&mut out, b"IHDR", &ihdr);

        let mut raw = Vec::new();
        for y in 0..height as usize {
            raw.push(0);
            let row = &rgba[y * width as usize * 4..(y + 1) * width as usize * 4];
            raw.extend_from_slice(row);
        }
        // Build minimal zlib stream using deflate stored block
        let mut zlib = vec![0x78, 0x01];
        let mut offset = 0usize;
        while offset < raw.len() {
            let chunk = (raw.len() - offset).min(65535);
            let last = if offset + chunk == raw.len() { 1 } else { 0 };
            zlib.push(last);
            zlib.extend_from_slice(&(chunk as u16).to_le_bytes());
            zlib.extend_from_slice(&(!(chunk as u16)).to_le_bytes());
            zlib.extend_from_slice(&raw[offset..offset + chunk]);
            offset += chunk;
        }
        zlib.extend_from_slice(&crate::deflate_codec::adler32(&raw).to_be_bytes());
        push_chunk(&mut out, b"IDAT", &zlib);
        push_chunk(&mut out, b"IEND", &[]);
        out
    }

    fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc_input = kind.to_vec();
        crc_input.extend_from_slice(data);
        out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    }

    #[test]
    fn decodes_64x64_skin_and_renders_4x8_halfblock_avatar() {
        let mut rgba = vec![0u8; 64 * 64 * 4];
        for y in 8..16 {
            for x in 8..16 {
                let idx = (y * 64 + x) * 4;
                rgba[idx..idx + 4].copy_from_slice(&[200, 150, 120, 255]);
            }
        }
        let png = make_png(64, 64, &rgba);
        let skin = decode_skin_png(&png).unwrap();
        let avatar = extract_avatar_8x8(&skin).unwrap();
        assert_eq!(avatar[0][0], [200, 150, 120]);
        let lines = render_avatar_lines(&avatar);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].spans.len(), 8);
    }
}
