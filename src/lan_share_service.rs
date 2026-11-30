use anyhow::Result;
use std::{
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanWorld {
    pub motd: String,
    pub port: u16,
    pub host: String,
}

pub fn parse_lan_announcement(raw: &str, host: &str) -> Option<LanWorld> {
    let motd_start = raw.find("[MOTD]")? + 6;
    let motd_end = raw[motd_start..].find("[/MOTD]")? + motd_start;
    let ad_start = raw.find("[AD]")? + 4;
    let ad_end = raw[ad_start..].find("[/AD]")? + ad_start;
    let port: u16 = raw[ad_start..ad_end].trim().parse().ok()?;
    let motd = raw[motd_start..motd_end].trim().to_owned();
    Some(LanWorld {
        motd,
        port,
        host: host.to_owned(),
    })
}

pub fn scan_lan_worlds(timeout_ms: u64) -> Result<Vec<LanWorld>> {
    let socket = UdpSocket::bind("0.0.0.0:4445")?;
    let _ = socket.join_multicast_v4(&Ipv4Addr::new(224, 0, 2, 60), &Ipv4Addr::UNSPECIFIED);
    socket.set_read_timeout(Some(Duration::from_millis(200)))?;
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(200, 5000));
    let mut found = Vec::new();
    let mut buf = [0u8; 2048];
    while Instant::now() < deadline {
        match socket.recv_from(&mut buf) {
            Ok((n, SocketAddr::V4(addr))) => {
                let text = String::from_utf8_lossy(&buf[..n]);
                if let Some(world) = parse_lan_announcement(&text, &addr.ip().to_string()) {
                    if !found
                        .iter()
                        .any(|w: &LanWorld| w.host == world.host && w.port == world.port)
                    {
                        found.push(world);
                    }
                }
            }
            Ok(_) => {}
            Err(_) => {}
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_minecraft_lan_multicast_packet() {
        let pkt = "[MOTD]Steve's World[/MOTD][AD]54321[/AD]";
        let world = parse_lan_announcement(pkt, "192.168.1.10").unwrap();
        assert_eq!(world.motd, "Steve's World");
        assert_eq!(world.port, 54321);
        assert_eq!(world.host, "192.168.1.10");
    }
}
