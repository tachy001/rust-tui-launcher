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
    pub time: Option<i64>,
    pub last_played: Option<i64>,
    pub difficulty: Option<u8>,
    pub difficulty_locked: bool,
    pub spawn: Option<(i32, i32, i32)>,
    pub raining: bool,
    pub thundering: bool,
}

impl LevelDatSummary {
    pub fn game_mode_label(&self) -> &'static str {
        if self.hardcore {
            return "极限模式";
        }
        match self.game_type {
            Some(0) => "生存模式",
            Some(1) => "创造模式",
            Some(2) => "冒险模式",
            Some(3) => "旁观模式",
            _ => "未知",
        }
    }

    pub fn difficulty_label(&self) -> &'static str {
        match self.difficulty {
            Some(0) => "和平",
            Some(1) => "简单",
            Some(2) => "普通",
            Some(3) => "困难",
            _ => "未知",
        }
    }

    pub fn format_details(&self, folder_name: &str) -> String {
        let mut lines = vec![
            format!(
                "世界名称：{}",
                if self.level_name.is_empty() {
                    folder_name
                } else {
                    &self.level_name
                }
            ),
            format!("存档目录：{folder_name}"),
            format!(
                "Minecraft 版本：{}",
                if self.mc_version.is_empty() {
                    "未知"
                } else {
                    &self.mc_version
                }
            ),
            format!("游戏模式：{}", self.game_mode_label()),
            format!(
                "游戏难度：{}{}",
                self.difficulty_label(),
                if self.difficulty_locked {
                    "（已锁定）"
                } else {
                    ""
                }
            ),
            format!(
                "世界种子：{}",
                self.seed
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "未记录".into())
            ),
            format!(
                "出生点坐标：{}",
                self.spawn
                    .map(|(x, y, z)| format!("X={x}, Y={y}, Z={z}"))
                    .unwrap_or_else(|| "未知".into())
            ),
            format!(
                "允许作弊指令：{}",
                match self.allow_commands {
                    Some(true) => "是",
                    Some(false) => "否",
                    None => "未知",
                }
            ),
            format!(
                "游戏天数：{}",
                self.day_time
                    .map(|t| format!("第 {} 天 ({t} ticks)", t.max(0) / 24000))
                    .unwrap_or_else(|| "未知".into())
            ),
            format!(
                "当前天气：{}",
                if self.thundering {
                    "雷暴"
                } else if self.raining {
                    "下雨"
                } else {
                    "晴朗"
                }
            ),
        ];
        if let Some(lp) = self.last_played {
            if lp > 0 {
                lines.push(format!(
                    "最后游玩：{}",
                    crate::worlds::format_epoch_short((lp / 1000) as u64)
                ));
            }
        }
        lines.join("\n")
    }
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
    let mut spawn_xyz = [None; 3];
    parse_compound(
        &raw,
        &mut pos,
        &mut summary,
        &mut spawn_xyz,
        false,
        false,
        false,
    )?;
    if summary.spawn.is_none() {
        if let (Some(x), Some(y), Some(z)) = (spawn_xyz[0], spawn_xyz[1], spawn_xyz[2]) {
            summary.spawn = Some((x, y, z));
        }
    }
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
    spawn_xyz: &mut [Option<i32>; 3],
    in_data: bool,
    in_version: bool,
    in_world_gen: bool,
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
                } else if in_data && name == "Difficulty" {
                    out.difficulty = Some(v);
                } else if in_data && name == "DifficultyLocked" {
                    out.difficulty_locked = v != 0;
                } else if in_data && name == "raining" {
                    out.raining = v != 0;
                } else if in_data && name == "thundering" {
                    out.thundering = v != 0;
                }
            }
            2 => {
                let _ = read_i16(buf, pos)?;
            }
            3 => {
                let v = read_i32(buf, pos)?;
                if in_data && name == "GameType" {
                    out.game_type = Some(v);
                } else if in_data && name == "SpawnX" {
                    spawn_xyz[0] = Some(v);
                } else if in_data && name == "SpawnY" {
                    spawn_xyz[1] = Some(v);
                } else if in_data && name == "SpawnZ" {
                    spawn_xyz[2] = Some(v);
                }
            }
            4 => {
                let v = read_i64(buf, pos)?;
                if (in_data && name == "RandomSeed" && out.seed.is_none())
                    || (in_world_gen && name == "seed")
                {
                    out.seed = Some(v);
                } else if in_data && name == "DayTime" {
                    out.day_time = Some(v);
                } else if in_data && name == "Time" {
                    out.time = Some(v);
                } else if in_data && name == "LastPlayed" {
                    out.last_played = Some(v);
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
                let next_wg = in_data && name == "WorldGenSettings";
                parse_compound(buf, pos, out, spawn_xyz, next_data, next_ver, next_wg)?;
            }
            11 => {
                let n = read_i32(buf, pos)?.max(0) as usize;
                if in_data && name == "pos" && n == 3 {
                    let x = read_i32(buf, pos)?;
                    let y = read_i32(buf, pos)?;
                    let z = read_i32(buf, pos)?;
                    out.spawn = Some((x, y, z));
                } else {
                    *pos += n * 4;
                }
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
            let mut dummy_spawn = [None; 3];
            parse_compound(buf, pos, &mut dummy, &mut dummy_spawn, false, false, false)?;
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
