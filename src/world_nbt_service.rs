use anyhow::{bail, Context, Result};
use std::{fs, path::Path};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LevelDatSummary {
    pub level_name: String,
    pub mc_version: String,
    pub game_type: Option<i32>,
    pub hardcore: bool,
    pub allow_commands: Option<bool>,
    pub seed: Option<i64>,
    pub day_time: Option<i64>,
}

pub fn read_level_dat(path: &Path) -> Result<LevelDatSummary> {
    let compressed = fs::read(path).context("读取 level.dat 失败")?;
    let raw = crate::deflate_codec::gunzip_bounded(&compressed, 16 * 1024 * 1024)
        .context("解压 level.dat 失败")?;
    let mut pos = 0usize;
    let root_tag = read_u8(&raw, &mut pos)?;
    if root_tag != 10 {
        bail!("level.dat 根节点不是 Compound Tag");
    }
    let _root_name = read_string(&raw, &mut pos)?;
    let mut summary = LevelDatSummary::default();
    parse_compound(&raw, &mut pos, &mut summary, false, false)?;
    Ok(summary)
}

fn read_u8(buf: &[u8], pos: &mut usize) -> Result<u8> {
    let b = *buf.get(*pos).context("NBT 意外结束")?;
    *pos += 1;
    Ok(b)
}

fn read_i16(buf: &[u8], pos: &mut usize) -> Result<i16> {
    if *pos + 2 > buf.len() {
        bail!("NBT i16 越界");
    }
    let v = i16::from_be_bytes([buf[*pos], buf[*pos + 1]]);
    *pos += 2;
    Ok(v)
}

fn read_i32(buf: &[u8], pos: &mut usize) -> Result<i32> {
    if *pos + 4 > buf.len() {
        bail!("NBT i32 越界");
    }
    let v = i32::from_be_bytes([buf[*pos], buf[*pos + 1], buf[*pos + 2], buf[*pos + 3]]);
    *pos += 4;
    Ok(v)
}

fn read_i64(buf: &[u8], pos: &mut usize) -> Result<i64> {
    if *pos + 8 > buf.len() {
        bail!("NBT i64 越界");
    }
    let v = i64::from_be_bytes(buf[*pos..*pos + 8].try_into().unwrap());
    *pos += 8;
    Ok(v)
}

fn read_string(buf: &[u8], pos: &mut usize) -> Result<String> {
    let len = read_i16(buf, pos)? as usize;
    if *pos + len > buf.len() {
        bail!("NBT 字符串越界");
    }
    let s = String::from_utf8_lossy(&buf[*pos..*pos + len]).into_owned();
    *pos += len;
    Ok(s)
}

fn parse_compound(
    buf: &[u8],
    pos: &mut usize,
    out: &mut LevelDatSummary,
    in_data: bool,
    in_version: bool,
) -> Result<()> {
    loop {
        let tag = read_u8(buf, pos)?;
        if tag == 0 {
            return Ok(());
        }
        let name = read_string(buf, pos)?;
        match tag {
            1 => {
                let v = read_u8(buf, pos)?;
                if in_data && name == "hardcore" {
                    out.hardcore = v != 0;
                } else if in_data && name == "allowCommands" {
                    out.allow_commands = Some(v != 0);
                }
            }
            2 => {
                let _ = read_i16(buf, pos)?;
            }
            3 => {
                let v = read_i32(buf, pos)?;
                if in_data && name == "GameType" {
                    out.game_type = Some(v);
                }
            }
            4 => {
                let v = read_i64(buf, pos)?;
                if in_data && name == "RandomSeed" {
                    out.seed = Some(v);
                } else if in_data && name == "DayTime" {
                    out.day_time = Some(v);
                }
            }
            5 => *pos += 4,
            6 => *pos += 8,
            7 => {
                let n = read_i32(buf, pos)?.max(0) as usize;
                *pos += n;
            }
            8 => {
                let s = read_string(buf, pos)?;
                if in_data && name == "LevelName" {
                    out.level_name = s;
                } else if in_version && name == "Name" {
                    out.mc_version = s;
                }
            }
            9 => {
                let elem_tag = read_u8(buf, pos)?;
                let count = read_i32(buf, pos)?.max(0) as usize;
                for _ in 0..count {
                    skip_payload(buf, pos, elem_tag)?;
                }
            }
            10 => {
                let next_data = in_data || name == "Data";
                let next_ver = in_data && name == "Version";
                parse_compound(buf, pos, out, next_data, next_ver)?;
            }
            11 => {
                let n = read_i32(buf, pos)?.max(0) as usize;
                *pos += n * 4;
            }
            12 => {
                let n = read_i32(buf, pos)?.max(0) as usize;
                *pos += n * 8;
            }
            _ => bail!("未知 NBT Tag 类型：{tag}"),
        }
    }
}

fn skip_payload(buf: &[u8], pos: &mut usize, tag: u8) -> Result<()> {
    match tag {
        1 => *pos += 1,
        2 => *pos += 2,
        3 | 5 => *pos += 4,
        4 | 6 => *pos += 8,
        7 => {
            let n = read_i32(buf, pos)?.max(0) as usize;
            *pos += n;
        }
        8 => {
            let _ = read_string(buf, pos)?;
        }
        9 => {
            let elem = read_u8(buf, pos)?;
            let count = read_i32(buf, pos)?.max(0) as usize;
            for _ in 0..count {
                skip_payload(buf, pos, elem)?;
            }
        }
        10 => {
            let mut dummy = LevelDatSummary::default();
            parse_compound(buf, pos, &mut dummy, false, false)?;
        }
        11 => {
            let n = read_i32(buf, pos)?.max(0) as usize;
            *pos += n * 4;
        }
        12 => {
            let n = read_i32(buf, pos)?.max(0) as usize;
            *pos += n * 8;
        }
        _ => bail!("未知 NBT Tag 类型：{tag}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gzipped_level_dat_summary() {
        let mut nbt = Vec::new();
        nbt.push(10); // root compound
        nbt.extend_from_slice(&0i16.to_be_bytes());
        nbt.push(10); // Data compound
        nbt.extend_from_slice(&4i16.to_be_bytes());
        nbt.extend_from_slice(b"Data");
        nbt.push(8); // LevelName
        nbt.extend_from_slice(&9i16.to_be_bytes());
        nbt.extend_from_slice(b"LevelName");
        nbt.extend_from_slice(&7i16.to_be_bytes());
        nbt.extend_from_slice(b"MyWorld");
        nbt.push(3); // GameType
        nbt.extend_from_slice(&8i16.to_be_bytes());
        nbt.extend_from_slice(b"GameType");
        nbt.extend_from_slice(&1i32.to_be_bytes());
        nbt.push(0); // end Data
        nbt.push(0); // end root

        let gz = crate::deflate_codec::gzip_compress(&nbt).unwrap();
        let ws = crate::test_support::Workspace::new();
        let p = ws.path.join("level.dat");
        fs::write(&p, gz).unwrap();
        let summary = read_level_dat(&p).unwrap();
        assert_eq!(summary.level_name, "MyWorld");
        assert_eq!(summary.game_type, Some(1));
    }
}
