use crate::config::Config;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    time::{Duration, Instant},
};

const MAX_NBT_BYTES: usize = 16 * 1024 * 1024;
const MAX_NBT_DEPTH: usize = 32;
const MAX_SLP_PACKET: usize = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerEntry {
    pub name: String,
    pub ip: String,
    pub hide_address: bool,
    pub has_icon: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerPingStatus {
    pub address: String,
    pub latency_ms: u64,
    pub version_name: String,
    pub online_players: u64,
    pub max_players: u64,
    pub motd: String,
}

#[derive(Clone, Debug, PartialEq)]
enum NbtTag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<u8>),
    String(String),
    List(u8, Vec<NbtTag>),
    Compound(Vec<(String, NbtTag)>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl NbtTag {
    fn id(&self) -> u8 {
        match self {
            Self::Byte(_) => 1,
            Self::Short(_) => 2,
            Self::Int(_) => 3,
            Self::Long(_) => 4,
            Self::Float(_) => 5,
            Self::Double(_) => 6,
            Self::ByteArray(_) => 7,
            Self::String(_) => 8,
            Self::List(_, _) => 9,
            Self::Compound(_) => 10,
            Self::IntArray(_) => 11,
            Self::LongArray(_) => 12,
        }
    }
}

struct NbtReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> NbtReader<'a> {
    fn read_u8(&mut self) -> Result<u8> {
        let b = *self.data.get(self.pos).context("NBT 数据意外结束")?;
        self.pos += 1;
        Ok(b)
    }

    fn read_exact(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(len).context("NBT 长度溢出")?;
        let slice = self.data.get(self.pos..end).context("NBT 数据截断")?;
        self.pos = end;
        Ok(slice)
    }

    fn read_i16(&mut self) -> Result<i16> {
        Ok(i16::from_be_bytes(self.read_exact(2)?.try_into()?))
    }

    fn read_u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.read_exact(2)?.try_into()?))
    }

    fn read_i32(&mut self) -> Result<i32> {
        Ok(i32::from_be_bytes(self.read_exact(4)?.try_into()?))
    }

    fn read_i64(&mut self) -> Result<i64> {
        Ok(i64::from_be_bytes(self.read_exact(8)?.try_into()?))
    }

    fn read_string(&mut self) -> Result<String> {
        let len = self.read_u16()? as usize;
        let bytes = self.read_exact(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn read_payload(&mut self, tag_id: u8, depth: usize) -> Result<NbtTag> {
        if depth > MAX_NBT_DEPTH {
            bail!("NBT 嵌套层级过深");
        }
        Ok(match tag_id {
            1 => NbtTag::Byte(self.read_u8()? as i8),
            2 => NbtTag::Short(self.read_i16()?),
            3 => NbtTag::Int(self.read_i32()?),
            4 => NbtTag::Long(self.read_i64()?),
            5 => NbtTag::Float(f32::from_be_bytes(self.read_exact(4)?.try_into()?)),
            6 => NbtTag::Double(f64::from_be_bytes(self.read_exact(8)?.try_into()?)),
            7 => {
                let len = usize::try_from(self.read_i32()?).context("NBT ByteArray 长度无效")?;
                NbtTag::ByteArray(self.read_exact(len)?.to_vec())
            }
            8 => NbtTag::String(self.read_string()?),
            9 => {
                let elem_id = self.read_u8()?;
                let len = usize::try_from(self.read_i32()?).context("NBT List 长度无效")?;
                let mut items = Vec::with_capacity(len.min(1024));
                for _ in 0..len {
                    items.push(self.read_payload(elem_id, depth + 1)?);
                }
                NbtTag::List(elem_id, items)
            }
            10 => {
                let mut fields = Vec::new();
                loop {
                    let child_id = self.read_u8()?;
                    if child_id == 0 {
                        break;
                    }
                    let name = self.read_string()?;
                    let value = self.read_payload(child_id, depth + 1)?;
                    fields.push((name, value));
                }
                NbtTag::Compound(fields)
            }
            11 => {
                let len = usize::try_from(self.read_i32()?).context("NBT IntArray 长度无效")?;
                let mut arr = Vec::with_capacity(len.min(1024));
                for _ in 0..len {
                    arr.push(self.read_i32()?);
                }
                NbtTag::IntArray(arr)
            }
            12 => {
                let len = usize::try_from(self.read_i32()?).context("NBT LongArray 长度无效")?;
                let mut arr = Vec::with_capacity(len.min(1024));
                for _ in 0..len {
                    arr.push(self.read_i64()?);
                }
                NbtTag::LongArray(arr)
            }
            _ => bail!("未知 NBT 标签类型：{tag_id}"),
        })
    }
}

fn write_nbt_string(out: &mut Vec<u8>, s: &str) -> Result<()> {
    let bytes = s.as_bytes();
    let len = u16::try_from(bytes.len()).context("NBT 字符串过长")?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

fn write_nbt_payload(out: &mut Vec<u8>, tag: &NbtTag) -> Result<()> {
    match tag {
        NbtTag::Byte(v) => out.push(*v as u8),
        NbtTag::Short(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::Float(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::Double(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::ByteArray(arr) => {
            let len = i32::try_from(arr.len()).context("ByteArray 过长")?;
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(arr);
        }
        NbtTag::String(s) => write_nbt_string(out, s)?,
        NbtTag::List(elem_id, items) => {
            out.push(*elem_id);
            let len = i32::try_from(items.len()).context("List 过长")?;
            out.extend_from_slice(&len.to_be_bytes());
            for item in items {
                write_nbt_payload(out, item)?;
            }
        }
        NbtTag::Compound(fields) => {
            for (name, val) in fields {
                out.push(val.id());
                write_nbt_string(out, name)?;
                write_nbt_payload(out, val)?;
            }
            out.push(0);
        }
        NbtTag::IntArray(arr) => {
            let len = i32::try_from(arr.len()).context("IntArray 过长")?;
            out.extend_from_slice(&len.to_be_bytes());
            for v in arr {
                out.extend_from_slice(&v.to_be_bytes());
            }
        }
        NbtTag::LongArray(arr) => {
            let len = i32::try_from(arr.len()).context("LongArray 过长")?;
            out.extend_from_slice(&len.to_be_bytes());
            for v in arr {
                out.extend_from_slice(&v.to_be_bytes());
            }
        }
    }
    Ok(())
}

fn parse_root_nbt(bytes: &[u8]) -> Result<(String, NbtTag)> {
    if bytes.len() > MAX_NBT_BYTES {
        bail!("servers.dat 文件过大");
    }
    let mut reader = NbtReader {
        data: bytes,
        pos: 0,
    };
    let root_id = reader.read_u8()?;
    if root_id != 10 {
        bail!("servers.dat 根节点必须为 Compound");
    }
    let root_name = reader.read_string()?;
    let root_val = reader.read_payload(10, 0)?;
    Ok((root_name, root_val))
}

fn encode_root_nbt(name: &str, root: &NbtTag) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    out.push(10);
    write_nbt_string(&mut out, name)?;
    write_nbt_payload(&mut out, root)?;
    Ok(out)
}

fn reject_link(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let linked = meta.file_type().is_symlink();
            #[cfg(windows)]
            let linked = {
                use std::os::windows::fs::MetadataExt;
                linked || meta.file_attributes() & 0x400 != 0
            };
            if linked {
                bail!("拒绝跟随符号链接：{}", path.display());
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn load_servers_nbt(path: &Path) -> Result<(String, Vec<(String, NbtTag)>)> {
    reject_link(path)?;
    match fs::read(path) {
        Ok(bytes) => {
            let (name, tag) = parse_root_nbt(&bytes)?;
            let NbtTag::Compound(fields) = tag else {
                bail!("servers.dat 根节点格式错误");
            };
            Ok((name, fields))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((String::new(), Vec::new())),
        Err(e) => Err(e.into()),
    }
}

fn extract_servers_list(fields: &[(String, NbtTag)]) -> Vec<Vec<(String, NbtTag)>> {
    for (k, v) in fields {
        if k == "servers" {
            if let NbtTag::List(_, items) = v {
                return items
                    .iter()
                    .filter_map(|item| match item {
                        NbtTag::Compound(f) => Some(f.clone()),
                        _ => None,
                    })
                    .collect();
            }
        }
    }
    Vec::new()
}

fn set_servers_list(fields: &mut Vec<(String, NbtTag)>, list: Vec<Vec<(String, NbtTag)>>) {
    let items: Vec<NbtTag> = list.into_iter().map(NbtTag::Compound).collect();
    let tag = NbtTag::List(if items.is_empty() { 0 } else { 10 }, items);
    if let Some((_, existing)) = fields.iter_mut().find(|(k, _)| k == "servers") {
        *existing = tag;
    } else {
        fields.push(("servers".into(), tag));
    }
}

fn compound_str(fields: &[(String, NbtTag)], key: &str) -> String {
    fields
        .iter()
        .find(|(k, _)| k == key)
        .and_then(|(_, v)| match v {
            NbtTag::String(s) => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

fn set_compound_str(fields: &mut Vec<(String, NbtTag)>, key: &str, val: String) {
    if let Some((_, existing)) = fields.iter_mut().find(|(k, _)| k == key) {
        *existing = NbtTag::String(val);
    } else {
        fields.push((key.into(), NbtTag::String(val)));
    }
}

pub fn list(config: &Config, id: &str) -> Result<Vec<ServerEntry>> {
    let path = config.effective(id)?.instance_path(id)?.join("servers.dat");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let (_, fields) = load_servers_nbt(&path)?;
    Ok(extract_servers_list(&fields)
        .into_iter()
        .map(|entry| ServerEntry {
            name: compound_str(&entry, "name"),
            ip: compound_str(&entry, "ip"),
            hide_address: entry
                .iter()
                .find(|(k, _)| k == "hideAddress")
                .is_some_and(|(_, v)| matches!(v, NbtTag::Byte(1))),
            has_icon: entry.iter().any(|(k, _)| k == "icon"),
        })
        .collect())
}

fn validate_server_fields(name: &str, ip: &str) -> Result<(String, String)> {
    let clean_name = name.trim();
    if clean_name.is_empty() || clean_name.chars().any(char::is_control) {
        bail!("服务器名称不能为空且不能包含控制字符");
    }
    let clean_ip = crate::launch_options::quickplay_address(ip.trim())?;
    if clean_ip.is_empty() {
        bail!("服务器地址不能为空");
    }
    Ok((clean_name.to_owned(), clean_ip))
}

fn save_servers_file(
    config: &Config,
    id: &str,
    root_name: &str,
    fields: &[(String, NbtTag)],
) -> Result<()> {
    let dir = config.effective(id)?.instance_dir(id)?;
    fs::create_dir_all(&dir)?;
    let path = dir.join("servers.dat");
    reject_link(&path)?;
    if path.is_file() {
        let old = dir.join("servers.dat_old");
        let _ = fs::copy(&path, old);
    }
    let bytes = encode_root_nbt(root_name, &NbtTag::Compound(fields.to_vec()))?;
    crate::storage::atomic_write(&path, &bytes)
}

pub fn add(config: &Config, id: &str, name: &str, ip: &str) -> Result<()> {
    let (name, ip) = validate_server_fields(name, ip)?;
    let _mutation = crate::instance_service::InstanceMutation::begin(&config.root()?, id)?;
    let path = config.effective(id)?.instance_dir(id)?.join("servers.dat");
    let (root_name, mut fields) = load_servers_nbt(&path)?;
    let mut servers = extract_servers_list(&fields);
    servers.push(vec![
        ("name".into(), NbtTag::String(name)),
        ("ip".into(), NbtTag::String(ip)),
    ]);
    set_servers_list(&mut fields, servers);
    save_servers_file(config, id, &root_name, &fields)
}

pub fn update(config: &Config, id: &str, index: usize, name: &str, ip: &str) -> Result<()> {
    let (name, ip) = validate_server_fields(name, ip)?;
    let _mutation = crate::instance_service::InstanceMutation::begin(&config.root()?, id)?;
    let path = config.effective(id)?.instance_dir(id)?.join("servers.dat");
    let (root_name, mut fields) = load_servers_nbt(&path)?;
    let mut servers = extract_servers_list(&fields);
    let entry = servers.get_mut(index).context("服务器索引超出范围")?;
    set_compound_str(entry, "name", name);
    set_compound_str(entry, "ip", ip);
    set_servers_list(&mut fields, servers);
    save_servers_file(config, id, &root_name, &fields)
}

pub fn remove(config: &Config, id: &str, index: usize) -> Result<ServerEntry> {
    let _mutation = crate::instance_service::InstanceMutation::begin(&config.root()?, id)?;
    let path = config.effective(id)?.instance_dir(id)?.join("servers.dat");
    let (root_name, mut fields) = load_servers_nbt(&path)?;
    let mut servers = extract_servers_list(&fields);
    if index >= servers.len() {
        bail!("服务器索引超出范围");
    }
    let removed = servers.remove(index);
    let summary = ServerEntry {
        name: compound_str(&removed, "name"),
        ip: compound_str(&removed, "ip"),
        hide_address: false,
        has_icon: removed.iter().any(|(k, _)| k == "icon"),
    };
    set_servers_list(&mut fields, servers);
    save_servers_file(config, id, &root_name, &fields)?;
    Ok(summary)
}

pub fn move_entry(config: &Config, id: &str, index: usize, delta: isize) -> Result<usize> {
    let _mutation = crate::instance_service::InstanceMutation::begin(&config.root()?, id)?;
    let path = config.effective(id)?.instance_dir(id)?.join("servers.dat");
    let (root_name, mut fields) = load_servers_nbt(&path)?;
    let mut servers = extract_servers_list(&fields);
    if index >= servers.len() {
        bail!("服务器索引超出范围");
    }
    let target =
        (index as isize + delta).clamp(0, servers.len().saturating_sub(1) as isize) as usize;
    if target != index {
        servers.swap(index, target);
        set_servers_list(&mut fields, servers);
        save_servers_file(config, id, &root_name, &fields)?;
    }
    Ok(target)
}

fn split_host_port(raw: &str) -> Result<(String, u16)> {
    let addr = crate::launch_options::quickplay_address(raw.trim())?;
    if addr.is_empty() {
        bail!("服务器地址不能为空");
    }
    if let Some(rest) = addr.strip_prefix('[') {
        let (host, after) = rest.split_once(']').context("IPv6 地址缺少右括号")?;
        let port = if let Some(p) = after.strip_prefix(':') {
            p.parse::<u16>().context("端口无效")?
        } else {
            25565
        };
        return Ok((host.to_owned(), port));
    }
    if let Some((host, port_str)) = addr.rsplit_once(':') {
        if !host.contains(':') {
            let port = port_str.parse::<u16>().context("端口无效")?;
            return Ok((host.to_owned(), port));
        }
    }
    Ok((addr, 25565))
}

fn encode_varint(mut val: u32, out: &mut Vec<u8>) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

fn read_varint(stream: &mut TcpStream) -> Result<u32> {
    let mut val = 0u32;
    let mut shift = 0u32;
    let mut buf = [0u8; 1];
    loop {
        stream.read_exact(&mut buf)?;
        let b = buf[0];
        val |= u32::from(b & 0x7F) << shift;
        if b & 0x80 == 0 {
            return Ok(val);
        }
        shift += 7;
        if shift >= 35 {
            bail!("VarInt 编码过长");
        }
    }
}

fn strip_mc_formatting(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '§' {
            let _ = chars.next();
            continue;
        }
        if !ch.is_control() || ch == ' ' {
            out.push(ch);
        } else if ch == '\n' {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_motd(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr.iter().map(extract_motd).collect::<Vec<_>>().join(""),
        Value::Object(map) => {
            let mut out = map
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if let Some(extra) = map.get("extra").and_then(Value::as_array) {
                for item in extra {
                    out.push_str(&extract_motd(item));
                }
            }
            out
        }
        _ => String::new(),
    }
}

pub fn ping_server(raw_address: &str) -> Result<ServerPingStatus> {
    let (host, port) = split_host_port(raw_address)?;
    let addrs: Vec<_> = (host.as_str(), port)
        .to_socket_addrs()
        .with_context(|| format!("无法解析服务器地址：{host}:{port}"))?
        .collect();
    let addr = addrs.first().context("未找到可用网络地址")?;
    let start_connect = Instant::now();
    let mut stream = TcpStream::connect_timeout(addr, Duration::from_secs(4))
        .with_context(|| format!("连接服务器超时或失败：{host}:{port}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(4)))?;
    stream.set_write_timeout(Some(Duration::from_secs(4)))?;

    let mut handshake = Vec::new();
    encode_varint(0, &mut handshake);
    encode_varint(767, &mut handshake);
    encode_varint(host.len() as u32, &mut handshake);
    handshake.extend_from_slice(host.as_bytes());
    handshake.extend_from_slice(&port.to_be_bytes());
    encode_varint(1, &mut handshake);

    let mut packet = Vec::new();
    encode_varint(handshake.len() as u32, &mut packet);
    packet.extend_from_slice(&handshake);
    packet.extend_from_slice(&[0x01, 0x00]); // Status Request
    stream.write_all(&packet)?;
    stream.flush()?;

    let pkt_len = read_varint(&mut stream)? as usize;
    if pkt_len == 0 || pkt_len > MAX_SLP_PACKET {
        bail!("服务器响应包大小无效：{pkt_len}");
    }
    let mut pkt = vec![0u8; pkt_len];
    stream.read_exact(&mut pkt)?;
    if pkt[0] != 0x00 {
        bail!("服务器返回了非 Status 数据包");
    }
    let mut idx = 1usize;
    let mut str_len = 0usize;
    let mut shift = 0u32;
    while idx < pkt.len() {
        let b = pkt[idx];
        idx += 1;
        str_len |= usize::from(b & 0x7F) << shift;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    let json_bytes = pkt.get(idx..idx + str_len).context("Status JSON 截断")?;
    let val: Value = serde_json::from_slice(json_bytes).context("服务器 Status JSON 解析失败")?;

    let ping_start = Instant::now();
    let mut ping_pkt = vec![0x09, 0x01];
    ping_pkt.extend_from_slice(&123456789i64.to_be_bytes());
    let latency_ms = if stream.write_all(&ping_pkt).is_ok() {
        let _ = stream.flush();
        if read_varint(&mut stream).is_ok() {
            ping_start.elapsed().as_millis() as u64
        } else {
            start_connect.elapsed().as_millis() as u64
        }
    } else {
        start_connect.elapsed().as_millis() as u64
    };

    let version_name = val["version"]["name"]
        .as_str()
        .unwrap_or("Unknown")
        .to_owned();
    let online_players = val["players"]["online"].as_u64().unwrap_or(0);
    let max_players = val["players"]["max"].as_u64().unwrap_or(0);
    let motd = val
        .get("description")
        .map(extract_motd)
        .map(|s| strip_mc_formatting(&s))
        .unwrap_or_default();

    Ok(ServerPingStatus {
        address: format!("{host}:{port}"),
        latency_ms,
        version_name,
        online_players,
        max_players,
        motd,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn lossless_nbt_roundtrip_preserves_unknown_fields() {
        let ws = crate::test_support::Workspace::new();
        let ver_dir = ws.path.join("versions/1.21.1");
        fs::create_dir_all(&ver_dir).unwrap();
        fs::write(
            ver_dir.join("1.21.1.json"),
            r#"{"id":"1.21.1","mainClass":"net.minecraft.client.main.Main"}"#,
        )
        .unwrap();
        let config = Config {
            game_dir: ws.path.clone(),
            isolated: true,
            ..Config::default()
        };

        let raw = NbtTag::Compound(vec![(
            "servers".into(),
            NbtTag::List(
                10,
                vec![NbtTag::Compound(vec![
                    ("name".into(), NbtTag::String("Hypixel".into())),
                    ("ip".into(), NbtTag::String("mc.hypixel.net".into())),
                    ("icon".into(), NbtTag::String("base64-icon-data".into())),
                    ("acceptTextures".into(), NbtTag::Byte(1)),
                ])],
            ),
        )]);
        fs::write(
            ver_dir.join("servers.dat"),
            encode_root_nbt("", &raw).unwrap(),
        )
        .unwrap();

        add(&config, "1.21.1", "Local", "127.0.0.1:25565").unwrap();
        update(&config, "1.21.1", 0, "Hypixel Main", "mc.hypixel.net").unwrap();
        let items = list(&config, "1.21.1").unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "Hypixel Main");
        assert!(items[0].has_icon);

        let (_, fields) = load_servers_nbt(&ver_dir.join("servers.dat")).unwrap();
        let servers = extract_servers_list(&fields);
        assert_eq!(compound_str(&servers[0], "icon"), "base64-icon-data");

        let moved = move_entry(&config, "1.21.1", 1, -1).unwrap();
        assert_eq!(moved, 0);
        let removed = remove(&config, "1.21.1", 0).unwrap();
        assert_eq!(removed.name, "Local");
    }

    #[test]
    fn pings_local_mock_slp_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                let mut buf = [0u8; 512];
                let _ = sock.read(&mut buf);
                let json = r#"{"version":{"name":"1.21.1","protocol":767},"players":{"max":100,"online":42},"description":{"text":"§aHello §bWorld"}}"#;
                let mut payload = Vec::new();
                payload.push(0x00);
                encode_varint(json.len() as u32, &mut payload);
                payload.extend_from_slice(json.as_bytes());
                let mut pkt = Vec::new();
                encode_varint(payload.len() as u32, &mut pkt);
                pkt.extend_from_slice(&payload);
                let _ = sock.write_all(&pkt);
                let _ = sock.flush();

                let mut ping_buf = [0u8; 16];
                if let Ok(n) = sock.read(&mut ping_buf) {
                    let _ = sock.write_all(&ping_buf[..n]);
                }
            }
        });

        let status = ping_server(&format!("127.0.0.1:{port}")).unwrap();
        assert_eq!(status.version_name, "1.21.1");
        assert_eq!(status.online_players, 42);
        assert_eq!(status.max_players, 100);
        assert_eq!(status.motd, "Hello World");
    }
}
