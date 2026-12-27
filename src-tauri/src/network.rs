//! LAN play helper: opens a TCP port on the user's router via UPnP IGD so
//! friends can join a Minecraft world opened to LAN. This is port forwarding,
//! not a relay tunnel: it needs a UPnP-capable router and a public IP.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use igd_next::aio::Gateway;
use igd_next::aio::tokio::{Tokio, search_gateway};
use igd_next::{PortMappingProtocol, SearchOptions};
use serde::Serialize;
use tauri::AppHandle;

type IgdGateway = Gateway<Tokio>;

const LEASE_SECS: u32 = 3600;
const MAPPING_DESCRIPTION: &str = "Vibauncher LAN";
const MIN_LAN_PORT: u16 = 1024;
const LOG_TAIL_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone)]
struct ActiveMapping {
    internal_ip: IpAddr,
    external_ip: IpAddr,
}

static ACTIVE: LazyLock<Mutex<HashMap<u16, ActiveMapping>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MappedPort {
    pub port: u16,
    pub public_address: String,
    pub internal_ip: String,
    pub external_ip: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkStatus {
    pub upnp_available: bool,
    pub gateway: Option<String>,
    pub local_ip: Option<String>,
    pub external_ip: Option<String>,
    pub warning: Option<String>,
    pub error: Option<String>,
    pub mapped_ports: Vec<MappedPort>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedPort {
    pub port: u16,
    pub public_address: String,
    pub internal_ip: String,
    pub external_ip: String,
    pub lease_secs: u32,
}

fn format_address(ip: IpAddr, port: u16) -> String {
    match ip {
        IpAddr::V4(v4) => format!("{v4}:{port}"),
        IpAddr::V6(v6) => format!("[{v6}]:{port}"),
    }
}

fn validate_port(port: u16) -> Result<(), String> {
    if (MIN_LAN_PORT..=u16::MAX).contains(&port) {
        Ok(())
    } else {
        Err(format!(
            "Некорректный порт: {port}. Укажите порт от {MIN_LAN_PORT} до 65535 (обычно 25565 или порт из чата Minecraft)."
        ))
    }
}

fn is_cgnat(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v4) if {
        let octets = v4.octets();
        octets[0] == 100 && (octets[1] & 0xc0) == 64
    })
}

fn is_local_network_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || is_cgnat(IpAddr::V4(v4))
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

fn external_ip_warning(external: IpAddr, local: IpAddr) -> Option<String> {
    if is_cgnat(external) {
        return Some(
            "Роутер сообщает адрес из диапазона 100.64.0.0/10 (CGNAT). Скорее всего, провайдер использует общий NAT, и подключение из интернета не сработает. Помогут Radmin VPN, ZeroTier, Tailscale или ручной проброс на стороне провайдера.".to_string(),
        );
    }
    if external == local || is_local_network_ip(external) {
        return Some(
            "Внешний IP выглядит локальным: возможно, роутер не имеет публичного адреса или работает двойной NAT. Если друг не подключается, используйте Radmin VPN, ZeroTier или Tailscale.".to_string(),
        );
    }
    None
}

fn detect_local_ip() -> Option<IpAddr> {
    for target in ["8.8.8.8:80", "1.1.1.1:80"] {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
            continue;
        };
        if sock.connect(target).is_err() {
            continue;
        }
        if let Ok(local) = sock.local_addr() {
            if !local.ip().is_unspecified() {
                return Some(local.ip());
            }
        }
    }
    None
}

async fn local_ip() -> Result<IpAddr, String> {
    match tokio::task::spawn_blocking(detect_local_ip).await {
        Ok(Some(ip)) => Ok(ip),
        Ok(None) => Err(
            "Не удалось определить локальный IP (нет сети?). Проверьте подключение к роутеру."
                .to_string(),
        ),
        Err(e) => Err(format!("Не удалось определить локальный IP: {e}")),
    }
}

/// Specific, actionable message for a failed UPnP gateway search.
fn search_error_message() -> String {
    "UPnP-роутер не найден. Включите UPnP (IGD) в настройках роутера и проверьте, что компьютер в той же локальной сети. Если UPnP недоступен, пробросьте TCP-порт вручную или используйте Radmin VPN / ZeroTier / Tailscale.".to_string()
}

async fn find_gateway() -> Result<IgdGateway, String> {
    let mut options = SearchOptions::default();
    options.timeout = Some(Duration::from_secs(5));
    options.single_search_timeout = Some(Duration::from_secs(3));
    options.gateway_ip_version = igd_next::GatewayIpVersion::V4;
    match tokio::time::timeout(Duration::from_secs(7), search_gateway(options)).await {
        Ok(Ok(gateway)) => Ok(gateway),
        Ok(Err(_)) => Err(search_error_message()),
        Err(_) => Err(
            "Поиск UPnP-роутера занял слишком много времени. Проверьте, что UPnP включён, и попробуйте снова."
                .to_string(),
        ),
    }
}

fn mapped_ports_snapshot() -> Vec<MappedPort> {
    let guard = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    let mut ports: Vec<MappedPort> = guard
        .iter()
        .map(|(port, mapping)| MappedPort {
            port: *port,
            public_address: format_address(mapping.external_ip, *port),
            internal_ip: mapping.internal_ip.to_string(),
            external_ip: mapping.external_ip.to_string(),
        })
        .collect();
    ports.sort_by_key(|p| p.port);
    ports
}

#[tauri::command]
pub async fn network_status() -> NetworkStatus {
    let mapped_ports = mapped_ports_snapshot();
    let local = match local_ip().await {
        Ok(ip) => ip,
        Err(message) => {
            return NetworkStatus {
                upnp_available: false,
                gateway: None,
                local_ip: None,
                external_ip: None,
                warning: None,
                error: Some(message),
                mapped_ports,
            };
        }
    };

    let gateway = match find_gateway().await {
        Ok(gw) => gw,
        Err(message) => {
            return NetworkStatus {
                upnp_available: false,
                gateway: None,
                local_ip: Some(local.to_string()),
                external_ip: None,
                warning: None,
                error: Some(message),
                mapped_ports,
            };
        }
    };

    let mut error = None;
    let external = match tokio::time::timeout(Duration::from_secs(5), gateway.get_external_ip())
        .await
    {
        Ok(Ok(ip)) => Some(ip),
        Ok(Err(_)) => {
            error = Some(
                "UPnP-роутер найден, но не удалось получить внешний IP. Попробуйте открыть доступ или проверьте настройки роутера."
                    .to_string(),
            );
            None
        }
        Err(_) => {
            error = Some("Роутер не ответил на запрос внешнего IP.".to_string());
            None
        }
    };

    NetworkStatus {
        upnp_available: true,
        gateway: Some(gateway.addr.to_string()),
        local_ip: Some(local.to_string()),
        external_ip: external.map(|ip| ip.to_string()),
        warning: external.and_then(|ip| external_ip_warning(ip, local)),
        error,
        mapped_ports,
    }
}

#[tauri::command]
pub async fn open_lan_port(port: u16) -> Result<OpenedPort, String> {
    validate_port(port)?;
    let local = local_ip().await?;
    if !is_local_network_ip(local) && !local.is_ipv4() {
        return Err(
            "Не удалось определить адрес компьютера в локальной сети. Проверьте подключение к роутеру."
                .to_string(),
        );
    }
    let gateway = find_gateway().await?;

    let external = match tokio::time::timeout(
        Duration::from_secs(5),
        gateway.get_external_ip(),
    )
    .await
    {
        Ok(Ok(ip)) => ip,
        Ok(Err(_)) => {
            return Err(
                "Не удалось получить внешний IP роутера. Проверьте подключение к интернету и настройки UPnP."
                    .to_string(),
            );
        }
        Err(_) => return Err("Роутер не ответил на запрос внешнего IP.".to_string()),
    };

    let target = SocketAddr::new(local, port);
    match tokio::time::timeout(
        Duration::from_secs(8),
        gateway.add_port(
            PortMappingProtocol::TCP,
            port,
            target,
            LEASE_SECS,
            MAPPING_DESCRIPTION,
        ),
    )
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            return Err(format!(
                "Роутер отклонил проброс порта ({e:?}). Возможно, порт уже занят другим правилом, UPnP запрещает изменения или включён только режим постоянных правил. Попробуйте другой порт или настройте проброс вручную."
            ));
        }
        Err(_) => {
            return Err(
                "Роутер не ответил при создании правила проброса порта. Попробуйте ещё раз."
                    .to_string(),
            );
        }
    }

    {
        let mut guard = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            port,
            ActiveMapping {
                internal_ip: local,
                external_ip: external,
            },
        );
    }

    Ok(OpenedPort {
        port,
        public_address: format_address(external, port),
        internal_ip: local.to_string(),
        external_ip: external.to_string(),
        lease_secs: LEASE_SECS,
    })
}

/// Removes all active UPnP mappings. Returns combined error text, if any.
/// Ports stay tracked until the router confirms removal, so a failed close can
/// be retried instead of silently forgetting the rule.
async fn close_all_mappings() -> Result<(), String> {
    let ports: Vec<u16> = {
        let guard = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        guard.keys().copied().collect()
    };
    if ports.is_empty() {
        return Ok(());
    }

    let gateway = find_gateway().await?;
    let mut removed: Vec<u16> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    for port in ports {
        match tokio::time::timeout(
            Duration::from_secs(5),
            gateway.remove_port(PortMappingProtocol::TCP, port),
        )
        .await
        {
            Ok(Ok(())) => removed.push(port),
            Ok(Err(_)) => errors.push(format!("порт {port}: роутер не снял правило")),
            Err(_) => errors.push(format!("порт {port}: роутер не ответил")),
        }
    }
    if !removed.is_empty() {
        let mut guard = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        for port in removed {
            guard.remove(&port);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Не удалось снять все правила UPnP ({}). Они истекут автоматически через час; при необходимости удалите их в настройках роутера.",
            errors.join(", ")
        ))
    }
}

#[tauri::command]
pub async fn close_lan_port(port: u16) -> Result<(), String> {
    validate_port(port)?;
    let had_mapping = {
        let guard = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        guard.contains_key(&port)
    };
    if !had_mapping {
        return Ok(());
    }
    let gateway = find_gateway().await?;
    match tokio::time::timeout(
        Duration::from_secs(5),
        gateway.remove_port(PortMappingProtocol::TCP, port),
    )
    .await
    {
        Ok(Ok(())) => {
            let mut guard = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
            guard.remove(&port);
            Ok(())
        }
        Ok(Err(_)) => Err(format!(
            "Роутер не снял правило для порта {port} — оно истечёт автоматически через час. Можно также удалить его в настройках роутера."
        )),
        Err(_) => Err(format!(
            "Роутер не ответил при закрытии порта {port} — правило истечёт автоматически через час."
        )),
    }
}

#[tauri::command]
pub async fn close_all_lan_ports() -> Result<(), String> {
    close_all_mappings().await
}

/// Best-effort cleanup when the game or the launcher exits.
pub async fn cleanup_mappings() {
    let _ = close_all_mappings().await;
}

fn tail_text(path: &std::path::Path, max_bytes: u64) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(max_bytes);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(max_bytes).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    // Drop a possibly cut first line when we started in the middle of the log.
    if start > 0 {
        match text.find('\n') {
            Some(pos) => Some(text[pos + 1..].to_string()),
            None => None,
        }
    } else {
        Some(text.into_owned())
    }
}

fn parse_lan_port(text: &str) -> Option<u16> {
    const MARKERS: [&str; 2] = ["Local game hosted on port ", "Started on port "];
    let mut found: Option<u16> = None;
    for line in text.lines() {
        for marker in MARKERS {
            let Some(pos) = line.find(marker) else {
                continue;
            };
            let rest = &line[pos + marker.len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(port) = digits.parse::<u16>() {
                if validate_port(port).is_ok() {
                    found = Some(port);
                }
            }
        }
    }
    found
}

#[tauri::command]
pub async fn detect_lan_port(
    app: AppHandle,
    profile_id: Option<String>,
) -> Result<Option<u16>, String> {
    let profile = crate::resolve_profile(&app, profile_id.as_deref())?;
    let game_dir = crate::default_game_dir(&app);
    let instance_dir = crate::profiles::instance_dir(&game_dir, &profile);
    let log_path = instance_dir.join("logs").join("latest.log");
    tokio::task::spawn_blocking(move || {
        if !log_path.is_file() {
            return Ok(None);
        }
        let text = tail_text(&log_path, LOG_TAIL_BYTES).unwrap_or_default();
        Ok(parse_lan_port(&text))
    })
    .await
    .map_err(|e| format!("Не удалось проверить лог Minecraft: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn port_validation_bounds() {
        assert!(validate_port(1024).is_ok());
        assert!(validate_port(25565).is_ok());
        assert!(validate_port(65535).is_ok());
        assert!(validate_port(0).is_err());
        assert!(validate_port(1023).is_err());
    }

    #[test]
    fn parses_last_lan_port_from_log() {
        let text = "\
[12:00:00] [Server thread/INFO]: Started on port 50000
[12:01:00] [Server thread/INFO]: Local game hosted on port 54321
";
        assert_eq!(parse_lan_port(text), Some(54321));
    }

    #[test]
    fn parses_old_and_missing_markers() {
        assert_eq!(
            parse_lan_port("Local game hosted on port 45678"),
            Some(45678)
        );
        assert_eq!(parse_lan_port("Started on port 25565\n"), Some(25565));
        assert_eq!(parse_lan_port("nothing here"), None);
        assert_eq!(parse_lan_port("Started on port 80"), None);
        assert_eq!(parse_lan_port("Started on port 999999"), None);
    }

    #[test]
    fn detects_cgnat_and_private_external_ip() {
        let local = ip("192.168.1.10");
        assert!(external_ip_warning(ip("100.64.0.1"), local).is_some());
        assert!(external_ip_warning(ip("100.127.255.254"), local).is_some());
        assert!(external_ip_warning(ip("192.168.1.10"), local).is_some());
        assert!(external_ip_warning(ip("10.0.0.5"), local).is_some());
        assert!(external_ip_warning(ip("172.16.4.2"), local).is_some());
        assert!(external_ip_warning(ip("203.0.113.7"), local).is_none());
        assert!(!is_cgnat(ip("100.63.255.255")));
        assert!(!is_cgnat(ip("100.128.0.1")));
    }

    #[test]
    fn formats_ipv4_and_ipv6_addresses() {
        assert_eq!(format_address(ip("203.0.113.7"), 25565), "203.0.113.7:25565");
        assert_eq!(format_address(ip("2001:db8::1"), 25565), "[2001:db8::1]:25565");
    }

    #[test]
    fn local_ip_is_private_for_gateway_test() {
        assert!(is_local_network_ip(ip("192.168.1.2")));
        assert!(is_local_network_ip(ip("10.1.2.3")));
        assert!(is_local_network_ip(ip("172.20.1.1")));
        assert!(is_local_network_ip(ip("fd00::1")));
        assert!(!is_local_network_ip(ip("203.0.113.7")));
    }

    #[test]
    fn ipv4_cgnat_check_uses_correct_mask() {
        // 100.64.0.0/10 covers 100.64.0.0 - 100.127.255.255.
        assert!(is_cgnat(ip("100.64.0.0")));
        assert!(is_cgnat(ip("100.100.1.1")));
        assert!(is_cgnat(ip("100.127.255.255")));
        assert!(!is_cgnat(ip("100.0.0.1")));
    }

    #[test]
    fn ip_helpers_handle_ipv6_cgnat_like_ranges() {
        let local = ip("192.168.0.2");
        assert!(external_ip_warning(ip("fe80::1"), local).is_some());
        assert!(external_ip_warning(ip("fd12:3456::1"), local).is_some());
        assert!(external_ip_warning(ip("2001:db8::1"), local).is_none());
    }

    #[test]
    fn mapping_snapshot_contains_inserted_port() {
        {
            let mut guard = ACTIVE.lock().unwrap();
            guard.clear();
            guard.insert(
                25565,
                ActiveMapping {
                    internal_ip: ip("192.168.1.2"),
                    external_ip: ip("203.0.113.7"),
                },
            );
        }
        let snapshot = mapped_ports_snapshot();
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot[0].port, 25565);
        assert_eq!(snapshot[0].public_address, "203.0.113.7:25565");
        let mut guard = ACTIVE.lock().unwrap();
        guard.clear();
    }
}
