use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub const SERVERS_FILE_NAME: &str = "servers.dat";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ServerEntry {
    #[serde(default)]
    pub ip: String,
    #[serde(default)]
    pub name: String,
    /// Base64-encoded PNG icon shown in the Minecraft server list.
    #[serde(default)]
    pub icon: String,
    #[serde(rename = "acceptTextures", default)]
    pub accept_textures: Option<i8>,
}

/// Root NBT compound of `servers.dat`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ServersDat {
    #[serde(default)]
    servers: Vec<ServerEntry>,
}

pub fn servers_path(game_dir: &Path) -> PathBuf {
    game_dir.join(SERVERS_FILE_NAME)
}

fn decompress_if_gzip(raw: &[u8]) -> Result<Vec<u8>, String> {
    if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        let mut decoder = flate2::read::GzDecoder::new(raw);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|e| format!("Не удалось распаковать servers.dat: {e}"))?;
        Ok(out)
    } else {
        Ok(raw.to_vec())
    }
}

fn is_gzip(raw: &[u8]) -> bool {
    raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b
}

pub fn load_servers(game_dir: &Path) -> Result<Vec<ServerEntry>, String> {
    let path = servers_path(game_dir);
    let Ok(raw) = fs::read(&path) else {
        return Ok(Vec::new());
    };
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let raw = decompress_if_gzip(&raw)?;
    let mut dat: ServersDat = fastnbt::from_bytes(&raw)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", path.display()))?;
    dat.servers.retain(|s| !s.ip.trim().is_empty());
    for s in &mut dat.servers {
        if s.name.trim().is_empty() {
            s.name = s.ip.clone();
        }
    }
    Ok(dat.servers)
}

pub fn save_servers(game_dir: &Path, servers: &[ServerEntry]) -> Result<(), String> {
    fs::create_dir_all(game_dir)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", game_dir.display()))?;
    let dat = ServersDat {
        servers: servers.to_vec(),
    };
    let bytes = fastnbt::to_bytes(&dat)
        .map_err(|e| format!("Не удалось сформировать servers.dat: {e}"))?;
    let path = servers_path(game_dir);

    // Keep a backup of the current file before overwriting.
    if path.is_file() {
        let backup = game_dir.join("servers.dat_old");
        let _ = fs::copy(&path, backup);
    }

    let tmp = game_dir.join("servers.dat.tmp");
    let mut file = fs::File::create(&tmp)
        .map_err(|e| format!("Не удалось записать {}: {e}", tmp.display()))?;
    file.write_all(&bytes)
        .map_err(|e| format!("Не удалось записать {}: {e}", tmp.display()))?;
    drop(file);
    fs::rename(&tmp, &path)
        .map_err(|e| format!("Не удалось сохранить {}: {e}", path.display()))?;
    Ok(())
}

/// Adds a server or updates the existing entry with the same address
/// (`original_ip` lets renaming keep the icon).
pub fn upsert_server(
    mut servers: Vec<ServerEntry>,
    mut entry: ServerEntry,
    original_ip: Option<&str>,
) -> Vec<ServerEntry> {
    entry.ip = entry.ip.trim().to_string();
    entry.name = entry.name.trim().to_string();
    if entry.name.is_empty() {
        entry.name = entry.ip.clone();
    }
    let lookup_ip = original_ip
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(entry.ip.as_str())
        .to_string();
    if let Some(existing) = servers.iter_mut().find(|s| s.ip == lookup_ip) {
        if entry.icon.is_empty() {
            entry.icon = existing.icon.clone();
        }
        if entry.accept_textures.is_none() {
            entry.accept_textures = existing.accept_textures;
        }
        *existing = entry;
    } else {
        servers.push(entry);
    }
    servers
}

pub fn remove_server(servers: Vec<ServerEntry>, ip: &str) -> Vec<ServerEntry> {
    servers.into_iter().filter(|s| s.ip != ip).collect()
}

pub fn sanitize_ip(ip: &str) -> Result<String, String> {
    let ip = ip.trim();
    if ip.is_empty() {
        return Err("Укажите адрес сервера (например, play.example.com или 127.0.0.1:25565).".to_string());
    }
    if ip.len() > 253 || ip.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Некорректный адрес сервера.".to_string());
    }
    Ok(ip.to_string())
}

#[allow(dead_code)]
pub fn gzip_bytes(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(raw)
        .map_err(|e| format!("Ошибка сжатия: {e}"))?;
    encoder.finish().map_err(|e| format!("Ошибка сжатия: {e}"))
}

#[allow(dead_code)]
pub fn is_gzip_data(raw: &[u8]) -> bool {
    is_gzip(raw)
}

// ---------------------------------------------------------------------------
// Minecraft Server List Ping (Java Edition status protocol)
// ---------------------------------------------------------------------------

pub const DEFAULT_SERVER_PORT: u16 = 25565;
const STATUS_PROTOCOL_VERSION: i32 = 769;
const PING_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const PING_IO_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatus {
    pub ip: String,
    pub online: bool,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub players_online: u32,
    #[serde(default)]
    pub players_max: u32,
    #[serde(default)]
    pub motd: String,
    /// Full `data:image/png;base64,...` URL reported by the server.
    #[serde(default)]
    pub favicon: Option<String>,
    #[serde(default)]
    pub ping_ms: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
}

/// Splits `host`, `host:port`, `[ipv6]` or `[ipv6]:port` into host and port.
pub fn parse_address(ip: &str) -> Result<(String, u16), String> {
    let ip = sanitize_ip(ip)?;
    if let Some(rest) = ip.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return Err("Некорректный IPv6-адрес сервера.".to_string());
        };
        let host = &rest[..end];
        let tail = &rest[end + 1..];
        if host.trim().is_empty() {
            return Err("Некорректный IPv6-адрес сервера.".to_string());
        }
        if tail.is_empty() {
            return Ok((host.to_string(), DEFAULT_SERVER_PORT));
        }
        let Some(port_str) = tail.strip_prefix(':') else {
            return Err("Некорректный адрес сервера.".to_string());
        };
        let port = parse_port(port_str)?;
        return Ok((host.to_string(), port));
    }
    if ip.matches(':').count() == 1 {
        if let Some((host, port_str)) = ip.rsplit_once(':') {
            if port_str.chars().all(|c| c.is_ascii_digit()) && !port_str.is_empty() {
                if host.is_empty() {
                    return Err("Укажите адрес сервера.".to_string());
                }
                return Ok((host.to_string(), parse_port(port_str)?));
            }
        }
    }
    Ok((ip, DEFAULT_SERVER_PORT))
}

fn parse_port(raw: &str) -> Result<u16, String> {
    let port = raw
        .parse::<u16>()
        .map_err(|_| "Некорректный порт сервера.".to_string())?;
    if port == 0 {
        return Err("Некорректный порт сервера.".to_string());
    }
    Ok(port)
}

fn write_varint(buf: &mut Vec<u8>, mut value: i32) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value = ((value as u32) >> 7) as i32;
        if value != 0 {
            byte |= 0x80;
        }
        buf.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn read_varint_from<R: Read>(reader: &mut R) -> Result<i32, String> {
    let mut result: u32 = 0;
    let mut shift = 0u32;
    loop {
        let mut byte = [0u8; 1];
        reader
            .read_exact(&mut byte)
            .map_err(|e| format!("Сервер закрыл соединение: {e}"))?;
        result |= ((byte[0] & 0x7f) as u32) << shift;
        if byte[0] & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift >= 35 {
            return Err("Слишком длинное значение в ответе сервера.".to_string());
        }
    }
    Ok(result as i32)
}

fn write_string(buf: &mut Vec<u8>, value: &str) {
    write_varint(buf, value.len() as i32);
    buf.extend_from_slice(value.as_bytes());
}

fn build_handshake_packet(host: &str, port: u16) -> Vec<u8> {
    let mut payload = Vec::new();
    write_varint(&mut payload, 0x00);
    write_varint(&mut payload, STATUS_PROTOCOL_VERSION);
    write_string(&mut payload, host);
    payload.extend_from_slice(&port.to_be_bytes());
    write_varint(&mut payload, 1); // next state: status
    let mut frame = Vec::new();
    write_varint(&mut frame, payload.len() as i32);
    frame.extend_from_slice(&payload);
    frame
}

/// Flattens Minecraft chat components (string, `{text, extra}`, arrays) into plain text.
pub fn flatten_chat(value: &serde_json::Value) -> String {
    let mut out = String::new();
    flatten_chat_into(value, &mut out);
    out
}

fn flatten_chat_into(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::String(text) => out.push_str(text),
        serde_json::Value::Array(items) => {
            for item in items {
                flatten_chat_into(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(|v| v.as_str()) {
                out.push_str(text);
            }
            if let Some(extra) = map.get("extra") {
                flatten_chat_into(extra, out);
            }
        }
        _ => {}
    }
}

/// Removes legacy `§a`-style formatting codes from a MOTD.
pub fn strip_formatting(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '§' {
            let _ = chars.next();
        } else {
            out.push(ch);
        }
    }
    out
}

/// Parses the JSON document returned by a status response packet.
pub fn parse_status_json(raw: &str, ip: &str, ping_ms: u64) -> Result<ServerStatus, String> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("Некорректный ответ сервера: {e}"))?;
    let version = value
        .get("version")
        .and_then(|v| v.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let players = value.get("players");
    let players_online = players
        .and_then(|p| p.get("online"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
        .min(u32::MAX as u64) as u32;
    let players_max = players
        .and_then(|p| p.get("max"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
        .min(u32::MAX as u64) as u32;
    let motd = value
        .get("description")
        .map(flatten_chat)
        .map(|text| strip_formatting(&text))
        .unwrap_or_default()
        .trim()
        .to_string();
    let favicon = value
        .get("favicon")
        .and_then(|v| v.as_str())
        .filter(|s| s.starts_with("data:image/"))
        .map(|s| s.to_string());
    Ok(ServerStatus {
        ip: ip.to_string(),
        online: true,
        version,
        players_online,
        players_max,
        motd,
        favicon,
        ping_ms: Some(ping_ms),
        error: None,
    })
}

fn offline_status(ip: &str, message: String) -> ServerStatus {
    ServerStatus {
        ip: ip.to_string(),
        online: false,
        error: Some(message),
        ..Default::default()
    }
}

/// Blocking status ping; use inside `spawn_blocking`. Network failures are
/// reported as `online: false` with the error text instead of `Err`.
pub fn ping_blocking(ip: &str) -> Result<ServerStatus, String> {
    let (host, port) = parse_address(ip)?;
    let ip_text = ip.trim().to_string();
    let started = Instant::now();
    let addrs: Vec<SocketAddr> = match (host.as_str(), port).to_socket_addrs() {
        Ok(iter) => iter.collect(),
        Err(e) => {
            return Ok(offline_status(
                &ip_text,
                format!("Не удалось найти сервер: {e}"),
            ))
        }
    };
    if addrs.is_empty() {
        return Ok(offline_status(
            &ip_text,
            "Не удалось найти адрес сервера.".to_string(),
        ));
    }
    let mut stream = None;
    let mut last_err = String::new();
    for addr in &addrs {
        match TcpStream::connect_timeout(addr, PING_CONNECT_TIMEOUT) {
            Ok(connected) => {
                stream = Some(connected);
                break;
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    let Some(mut stream) = stream else {
        return Ok(offline_status(
            &ip_text,
            format!("Не удалось подключиться: {last_err}"),
        ));
    };
    let _ = stream.set_read_timeout(Some(PING_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(PING_IO_TIMEOUT));
    let handshake = build_handshake_packet(&host, port);
    let sent = stream
        .write_all(&handshake)
        .and_then(|_| stream.write_all(&[0x01, 0x00]))
        .and_then(|_| stream.flush());
    if let Err(e) = sent {
        return Ok(offline_status(
            &ip_text,
            format!("Не удалось отправить запрос: {e}"),
        ));
    }
    let ping_ms = started.elapsed().as_millis() as u64;
    let raw = (|| -> Result<String, String> {
        let packet_len = read_varint_from(&mut stream)?;
        if packet_len <= 0 || packet_len > 2 * 1024 * 1024 {
            return Err("Некорректный размер ответа сервера.".to_string());
        }
        let mut packet = vec![0u8; packet_len as usize];
        stream
            .read_exact(&mut packet)
            .map_err(|e| format!("Сервер не ответил: {e}"))?;
        let mut cursor = std::io::Cursor::new(packet.as_slice());
        let packet_id = read_varint_from(&mut cursor)?;
        if packet_id != 0x00 {
            return Err("Сервер прислал неожиданный пакет.".to_string());
        }
        let str_len = read_varint_from(&mut cursor)?;
        if str_len < 0 {
            return Err("Некорректный ответ сервера.".to_string());
        }
        let start = cursor.position() as usize;
        let end = start
            .checked_add(str_len as usize)
            .filter(|end| *end <= packet.len())
            .ok_or_else(|| "Некорректный ответ сервера.".to_string())?;
        Ok(String::from_utf8_lossy(&packet[start..end]).to_string())
    })();
    match raw {
        Ok(text) => match parse_status_json(&text, &ip_text, ping_ms) {
            Ok(status) => Ok(status),
            Err(e) => Ok(offline_status(&ip_text, e)),
        },
        Err(e) => Ok(offline_status(&ip_text, e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_address_handles_ports_and_ipv6() {
        assert_eq!(parse_address("play.example.com").unwrap(), ("play.example.com".to_string(), 25565));
        assert_eq!(parse_address(" play.example.com:25566 ").unwrap(), ("play.example.com".to_string(), 25566));
        assert_eq!(parse_address("127.0.0.1:1").unwrap(), ("127.0.0.1".to_string(), 1));
        assert_eq!(parse_address("[::1]:25570").unwrap(), ("::1".to_string(), 25570));
        assert_eq!(parse_address("[::1]").unwrap(), ("::1".to_string(), 25565));
        assert_eq!(parse_address("::1").unwrap(), ("::1".to_string(), 25565));
        assert!(parse_address("").is_err());
        assert!(parse_address("host with space").is_err());
        assert!(parse_address("host:0").is_err());
        assert!(parse_address("host:99999").is_err());
        assert!(parse_address("[::1").is_err());
        assert!(parse_address(":25565").is_err());
    }

    #[test]
    fn varint_roundtrip_and_handshake_frame() {
        for value in [0i32, 1, 127, 128, 255, 767, 25565, 2_000_000] {
            let mut buf = Vec::new();
            write_varint(&mut buf, value);
            let mut cursor = std::io::Cursor::new(buf.as_slice());
            assert_eq!(read_varint_from(&mut cursor).unwrap(), value);
            assert_eq!(cursor.position() as usize, buf.len());
        }
        let frame = build_handshake_packet("example.com", 25565);
        let mut cursor = std::io::Cursor::new(frame.as_slice());
        let len = read_varint_from(&mut cursor).unwrap();
        assert_eq!(len as usize, frame.len() - 1);
        assert_eq!(read_varint_from(&mut cursor).unwrap(), 0x00);
        assert_eq!(read_varint_from(&mut cursor).unwrap(), STATUS_PROTOCOL_VERSION);
        let host_len = read_varint_from(&mut cursor).unwrap();
        let start = cursor.position() as usize;
        assert_eq!(&frame[start..start + host_len as usize], b"example.com");
        cursor.set_position((start + host_len as usize) as u64);
        let mut port = [0u8; 2];
        cursor.read_exact(&mut port).unwrap();
        assert_eq!(u16::from_be_bytes(port), 25565);
        assert_eq!(read_varint_from(&mut cursor).unwrap(), 1);
    }

    #[test]
    fn flatten_chat_handles_strings_objects_and_arrays() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{"text":"Привет, ","color":"gold","extra":[{"text":"мир"},{"translate":"x","with":["!"]},"!"]}"#,
        )
        .unwrap();
        assert_eq!(flatten_chat(&value), "Привет, мир!");
        let simple: serde_json::Value = serde_json::from_str("\"Просто текст\"").unwrap();
        assert_eq!(flatten_chat(&simple), "Просто текст");
        let list: serde_json::Value = serde_json::from_str(r#"[{"text":"A"},"B",{"text":"C"}]"#).unwrap();
        assert_eq!(flatten_chat(&list), "ABC");
    }

    #[test]
    fn parse_status_json_extracts_fields() {
        let raw = r#"{
            "version": { "name": "Paper 1.21.1", "protocol": 767 },
            "players": { "max": 100, "online": 7, "sample": [] },
            "description": { "text": "§6Добро пожаловать §r", "extra": [{ "text": "на сервер" }] },
            "favicon": "data:image/png;base64,AAAA"
        }"#;
        let status = parse_status_json(raw, "play.example.com", 42).unwrap();
        assert!(status.online);
        assert_eq!(status.version, "Paper 1.21.1");
        assert_eq!(status.players_online, 7);
        assert_eq!(status.players_max, 100);
        assert_eq!(status.motd, "Добро пожаловать на сервер");
        assert_eq!(status.favicon.as_deref(), Some("data:image/png;base64,AAAA"));
        assert_eq!(status.ping_ms, Some(42));
        assert!(status.error.is_none());

        let plain = parse_status_json(
            r#"{"version":{"name":"Vanilla"},"players":{"max":20,"online":0},"description":"Old MOTD §a!"}"#,
            "localhost",
            10,
        )
        .unwrap();
        assert_eq!(plain.motd, "Old MOTD !");
        assert_eq!(plain.favicon, None);
        assert!(parse_status_json("not json", "x", 1).is_err());
    }
}
