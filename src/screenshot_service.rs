use crate::{
    config::Config,
    metadata::{safe_path, valid_id},
    skin_service::{decode_png_max, SkinImage},
};
use anyhow::{bail, Context, Result};
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone, Debug)]
pub struct ScreenshotEntry {
    pub filename: String,
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<u64>,
    pub dimensions: Option<(u32, u32)>,
}

pub fn read_png_dimensions(path: &Path) -> Option<(u32, u32)> {
    let mut file = fs::File::open(path).ok()?;
    let mut buf = [0u8; 24];
    file.read_exact(&mut buf).ok()?;
    if &buf[..8] != b"\x89PNG\r\n\x1a\n" || &buf[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([buf[16], buf[17], buf[18], buf[19]]);
    let h = u32::from_be_bytes([buf[20], buf[21], buf[22], buf[23]]);
    Some((w, h))
}

pub fn list_screenshots(config: &Config, id: &str) -> Result<Vec<ScreenshotEntry>> {
    valid_id(id)?;
    let dir = config.effective(id)?.instance_path(id)?.join("screenshots");
    let rd = match fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    let mut entries = Vec::new();
    for item in rd.flatten() {
        let path = item.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let filename = item.file_name().to_string_lossy().to_string();
        if !filename.to_ascii_lowercase().ends_with(".png") {
            continue;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        let dimensions = read_png_dimensions(&path);
        entries.push(ScreenshotEntry {
            filename,
            path,
            size: meta.len(),
            modified,
            dimensions,
        });
    }
    entries.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| b.filename.cmp(&a.filename))
    });
    Ok(entries)
}

pub fn remove_screenshot(config: &Config, id: &str, filename: &str) -> Result<PathBuf> {
    valid_id(id)?;
    let dir = config.effective(id)?.instance_dir(id)?;
    let shots_dir = dir.join("screenshots");
    let src = safe_path(&shots_dir, filename)?;
    if !src.is_file() {
        bail!("截图不存在：{filename}");
    }
    let backup_dir = dir.join("tui-mc-removed-screenshots");
    fs::create_dir_all(&backup_dir)?;
    let dst = safe_path(&backup_dir, filename)?;
    fs::rename(&src, &dst).context("移出截图失败")?;
    Ok(dst)
}

pub fn render_screenshot_preview(
    path: &Path,
    max_cols: u16,
    max_rows: u16,
) -> Result<Vec<Line<'static>>> {
    let bytes = fs::read(path).with_context(|| format!("读取截图失败：{}", path.display()))?;
    let image = decode_png_max(&bytes, 8192)?;
    Ok(render_png_truecolor(&image, max_cols, max_rows))
}

pub fn render_png_truecolor(image: &SkinImage, max_cols: u16, max_rows: u16) -> Vec<Line<'static>> {
    if image.width == 0 || image.height == 0 || max_cols == 0 || max_rows == 0 {
        return Vec::new();
    }
    let max_px_w = f64::from(max_cols);
    let max_px_h = f64::from(max_rows) * 2.0;
    let scale = (max_px_w / f64::from(image.width))
        .min(max_px_h / f64::from(image.height))
        .min(1.0);
    let cols = ((f64::from(image.width) * scale).round() as usize).clamp(1, max_cols as usize);
    let px_h = ((f64::from(image.height) * scale).round() as usize).clamp(2, max_rows as usize * 2);
    let rows = px_h.div_ceil(2);

    let sample_box = |cx: usize, cy: usize| -> [u8; 3] {
        let x0 = (cx * image.width as usize) / cols;
        let x1 = (((cx + 1) * image.width as usize) / cols)
            .max(x0 + 1)
            .min(image.width as usize);
        let y0 = (cy * image.height as usize) / (rows * 2);
        let y1 = (((cy + 1) * image.height as usize) / (rows * 2))
            .max(y0 + 1)
            .min(image.height as usize);
        let mut r = 0u64;
        let mut g = 0u64;
        let mut b = 0u64;
        let mut count = 0u64;
        for y in y0..y1 {
            for x in x0..x1 {
                let idx = (y * image.width as usize + x) * 4;
                r += u64::from(image.rgba[idx]);
                g += u64::from(image.rgba[idx + 1]);
                b += u64::from(image.rgba[idx + 2]);
                count += 1;
            }
        }
        [
            r.checked_div(count).unwrap_or(0) as u8,
            g.checked_div(count).unwrap_or(0) as u8,
            b.checked_div(count).unwrap_or(0) as u8,
        ]
    };

    (0..rows)
        .map(|row| {
            let spans = (0..cols)
                .map(|col| {
                    let top = sample_box(col, row * 2);
                    let bot = sample_box(col, row * 2 + 1);
                    Span::styled(
                        "▀",
                        Style::default()
                            .fg(Color::Rgb(top[0], top[1], top[2]))
                            .bg(Color::Rgb(bot[0], bot[1], bot[2])),
                    )
                })
                .collect::<Vec<_>>();
            Line::from(spans)
        })
        .collect()
}

pub fn open_file_in_os(path: &Path) -> Result<()> {
    if !path.is_file() {
        bail!("文件不存在：{}", path.display());
    }
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]).arg(path);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(path);
        c
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path);
        c
    };
    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .with_context(|| format!("无法打开文件：{}", path.display()))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_truecolor_halfblock_preview_from_rgba_image() {
        let mut rgba = vec![0u8; 4 * 4 * 4];
        for px in rgba.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[64, 160, 220, 255]);
        }
        let img = SkinImage {
            width: 4,
            height: 4,
            rgba,
        };
        let lines = render_png_truecolor(&img, 4, 2);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].spans.len(), 4);
    }
}
