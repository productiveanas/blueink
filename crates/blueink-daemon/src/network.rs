use if_addrs::{get_if_addrs, IfAddr};
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, TcpListener};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkAdapter {
    pub name: String,
    pub ip: String,
    pub netmask: String,
    pub broadcast: String,
    pub is_virtual: bool,
    pub is_wifi_preferred: bool,
    pub priority: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirewallStatus {
    pub platform: String,
    pub status: String, // "allowed" | "missing" | "non_windows"
    pub rule_name: String,
    pub message: String,
}

fn is_virtual_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [
        "vethernet",
        "wsl",
        "hyper-v",
        "docker",
        "br-",
        "veth",
        "virtualbox",
        "vbox",
        "vmware",
        "vmnet",
        "loopback",
        "bluetooth",
        "teredo",
        "isatap",
        "tailscale",
        "wireguard",
        "wg",
        "tun",
        "tap",
        "vpn",
        "nordlynx",
        "hamachi",
        "radmin",
        "zerotier",
        "utun",
    ]
    .iter()
    .any(|kw| l.contains(kw))
}

fn is_wifi_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    ["wi-fi", "wifi", "wlan", "wireless", "en0", "wlp"].iter().any(|kw| l.contains(kw))
}

fn is_usb_tether_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [
        "rndis",
        "usb0",
        "ncm",
        "tether",
        "usbnet",
        "android",
        "apple mobile device ethernet",
        "iphone",
        "usbrndis",
    ]
    .iter()
    .any(|kw| l.contains(kw))
}

fn compute_broadcast(ip: Ipv4Addr, mask: Ipv4Addr) -> Ipv4Addr {
    let ip_u = u32::from(ip);
    let mask_u = u32::from(mask);
    Ipv4Addr::from((ip_u & mask_u) | !mask_u)
}

fn is_private_lan_ip(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    // 192.168.0.0/16 or 10.0.0.0/8 or 172.16.0.0/12 (deprioritized vs 192.168/10)
    (o[0] == 192 && o[1] == 168)
        || o[0] == 10
        || (o[0] == 172 && (16..=31).contains(&o[1]))
}

/// Scores an IPv4 network interface so real Wi-Fi/Ethernet adapters ALWAYS beat
/// WSL/Hyper-V/Docker virtual switches (`172.25.x.x`) and VPN tunnels.
pub fn score_adapter(name: &str, ip: Ipv4Addr) -> (bool, bool, i32) {
    let oct = ip.octets();
    let virtual_name = is_virtual_name(name);
    let wifi = is_wifi_name(name);
    let usb_tether = is_usb_tether_name(name);
    let is_wsl_range = oct[0] == 172 && (16..=31).contains(&oct[1]);
    let is_vbox_hostonly = oct[0] == 192 && oct[1] == 168 && oct[2] == 56;
    let is_cgnat = oct[0] == 100 && (64..=127).contains(&oct[1]);

    if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() {
        return (true, false, -1000);
    }

    // Real USB tethering (Android RNDIS / iPhone USB) is always treated as a physical link
    let is_virtual = !usb_tether && (virtual_name || is_cgnat || is_vbox_hostonly);
    let mut priority = 0;

    if !is_virtual {
        priority += 100;
    } else {
        priority -= 100;
    }

    if is_vbox_hostonly {
        priority -= 40;
    } else if oct[0] == 192 && oct[1] == 168 {
        priority += 60;
    } else if oct[0] == 10 {
        priority += 45;
    } else if is_wsl_range {
        // WSL2/Hyper-V commonly uses 172.16-31.x.x
        priority -= 25;
    } else if is_private_lan_ip(ip) {
        priority += 10;
    }

    // Prioritize USB-tether (rndis/usb0/ncm/tether) over Wi-Fi when plugged in for maximum throughput
    if usb_tether {
        priority += 45;
    } else if wifi {
        priority += 30;
    } else if name.to_ascii_lowercase().contains("ethernet") || name.to_ascii_lowercase().starts_with("eth") {
        priority += 20;
    }

    (is_virtual, wifi, priority)
}

/// Enumerates all usable IPv4 network interfaces ordered from best physical LAN adapter first.
pub fn list_network_adapters() -> Vec<NetworkAdapter> {
    let Ok(ifaces) = get_if_addrs() else {
        return vec![];
    };
    let mut out = Vec::new();
    for iface in ifaces {
        if iface.is_loopback() {
            continue;
        }
        if let IfAddr::V4(v4) = iface.addr {
            let ip = v4.ip;
            if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() {
                continue;
            }
            let (is_virtual, is_wifi_preferred, priority) = score_adapter(&iface.name, ip);
            let bcast = v4
                .broadcast
                .unwrap_or_else(|| compute_broadcast(ip, v4.netmask));
            out.push(NetworkAdapter {
                name: iface.name,
                ip: ip.to_string(),
                netmask: v4.netmask.to_string(),
                broadcast: bcast.to_string(),
                is_virtual,
                is_wifi_preferred,
                priority,
            });
        }
    }
    out.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Picks the best real physical Wi-Fi/Ethernet IPv4 address (never picks WSL/Hyper-V when Wi-Fi exists).
pub fn pick_best_lan_ip(preferred_ip: Option<&str>) -> String {
    let adapters = list_network_adapters();
    if let Some(pref) = preferred_ip {
        if let Some(found) = adapters.iter().find(|a| a.ip == pref) {
            return found.ip.clone();
        }
    }
    adapters
        .first()
        .map(|a| a.ip.clone())
        .unwrap_or_else(|| "127.0.0.1".to_string())
}

/// Returns broadcast addresses for all non-virtual LAN adapters (plus global 255.255.255.255 fallback).
pub fn physical_broadcast_addrs() -> Vec<String> {
    let mut addrs: Vec<String> = list_network_adapters()
        .into_iter()
        .filter(|a| !a.is_virtual)
        .map(|a| a.broadcast)
        .collect();
    addrs.sort();
    addrs.dedup();
    if addrs.is_empty() {
        addrs.push("255.255.255.255".to_string());
    }
    addrs
}

/// Formats a clean browser origin omitting `:80` on HTTP and `:443` on HTTPS.
pub fn format_origin(scheme: &str, host: &str, port: u16) -> String {
    if (scheme == "http" && port == 80) || (scheme == "https" && port == 443) {
        format!("{}://{}/", scheme, host)
    } else {
        format!("{}://{}:{}/", scheme, host, port)
    }
}

/// Binds the HTTP listener: when no explicit port is passed, attempts clean port `80` first
/// (so guest browsers type just `imonline.local`), silently falling back to `:4310` if occupied
/// or restricted by the OS.
fn bind_tuned_listener(port: u16) -> std::io::Result<TcpListener> {
    let sock = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )?;
    #[cfg(not(target_os = "windows"))]
    let _ = sock.set_reuse_address(true);
    // Set 2 MiB buffers BEFORE bind/listen so RFC 7323 window scale is negotiated in SYN-ACK.
    let _ = sock.set_recv_buffer_size(2 * 1024 * 1024);
    let _ = sock.set_send_buffer_size(2 * 1024 * 1024);
    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], port));
    sock.bind(&addr.into())?;
    sock.listen(128)?;
    Ok(sock.into())
}

pub fn bind_http_listener(preferred_port: Option<u16>) -> Result<(TcpListener, u16, bool), String> {
    if let Some(p) = preferred_port {
        let listener = bind_tuned_listener(p)
            .map_err(|e| format!("Could not bind port {}: {}", p, e))?;
        let bound = listener.local_addr().map(|a| a.port()).unwrap_or(p);
        return Ok((listener, bound, bound == 80));
    }

    if !cfg!(any(target_os = "android", target_os = "ios")) {
        if let Ok(listener) = bind_tuned_listener(80) {
            return Ok((listener, 80, true));
        }
    }
    if let Ok(listener) = bind_tuned_listener(4310) {
        return Ok((listener, 4310, false));
    }
    let listener = bind_tuned_listener(0)
        .map_err(|e| format!("Could not bind any local port: {}", e))?;
    let bound = listener.local_addr().map(|a| a.port()).unwrap_or(4310);
    Ok((listener, bound, bound == 80))
}

/// Detects the current host OS label for peer device icons.
pub fn current_os_label() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "android") {
        "android"
    } else if cfg!(target_os = "ios") {
        "ios"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "desktop"
    }
}

pub const FIREWALL_RULE_NAME: &str = "BlueInk Local Sharing";
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Parses `netsh advfirewall firewall show rule` output strictly by `Action:` and `Profiles:`
/// lines so `LocalIP: Any` / `RemoteIP: Any` never falsely satisfy the Public profile check.
pub fn parse_netsh_rule_allows_public(output: &str) -> bool {
    let mut has_allow = false;
    let mut covers_public = false;
    for line in output.lines() {
        let lower = line.trim().to_ascii_lowercase();
        if let Some(val) = lower.strip_prefix("action:") {
            if val.trim().contains("allow") {
                has_allow = true;
            }
        } else if let Some(val) = lower.strip_prefix("profiles:") {
            let v = val.trim();
            if v.contains("public") || v.contains("any") {
                covers_public = true;
            }
        }
    }
    has_allow && covers_public
}

/// Parses `netsh advfirewall firewall show rule name="..." verbose` output confirming
/// an inbound Allow rule covering Public/Any networks AND matching the active executable path.
pub fn parse_netsh_program_rule_allows_exe(output: &str, exe_path: &str) -> bool {
    let exe_norm = exe_path.trim().replace('/', "\\").to_ascii_lowercase();
    let mut current_allow = false;
    let mut current_public = false;
    let mut current_match = false;
    let mut saw_rule = false;

    let flush = |allow: bool, pub_ok: bool, match_exe: bool| allow && pub_ok && match_exe;
    for line in output.lines() {
        let lower = line.trim().to_ascii_lowercase();
        if lower.starts_with("rule name:") {
            if saw_rule && flush(current_allow, current_public, current_match) {
                return true;
            }
            saw_rule = true;
            current_allow = false;
            current_public = false;
            current_match = false;
        } else if let Some(val) = lower.strip_prefix("action:") {
            current_allow = val.trim().contains("allow");
        } else if let Some(val) = lower.strip_prefix("profiles:") {
            let v = val.trim();
            current_public = v.contains("public") || v.contains("any");
        } else if let Some(val) = lower.strip_prefix("program:") {
            let prog = val.trim().replace('/', "\\");
            current_match = !exe_norm.is_empty() && prog == exe_norm;
        }
    }
    saw_rule && flush(current_allow, current_public, current_match)
}

/// Checks whether Windows Defender Firewall has inbound allow rules covering
/// both Private and Public Wi-Fi/hotspot networks for BlueInk ports AND the active executable.
pub fn check_windows_firewall(_port: u16) -> FirewallStatus {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        let ports_out = Command::new("netsh")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "advfirewall",
                "firewall",
                "show",
                "rule",
                &format!("name={} Ports", FIREWALL_RULE_NAME),
            ])
            .output();
        let ports_ok = matches!(ports_out, Ok(ref res) if res.status.success() && parse_netsh_rule_allows_public(&String::from_utf8_lossy(&res.stdout)));

        let exe_path = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let prog_out = Command::new("netsh")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "advfirewall",
                "firewall",
                "show",
                "rule",
                &format!("name={}", FIREWALL_RULE_NAME),
                "verbose",
            ])
            .output();
        let prog_ok = matches!(prog_out, Ok(ref res) if res.status.success() && parse_netsh_program_rule_allows_exe(&String::from_utf8_lossy(&res.stdout), &exe_path));

        if ports_ok && prog_ok {
            FirewallStatus {
                platform: "windows".into(),
                status: "allowed".into(),
                rule_name: FIREWALL_RULE_NAME.into(),
                message: "Windows Firewall allows BlueInk on Private & Public Wi-Fi networks.".into(),
            }
        } else {
            FirewallStatus {
                platform: "windows".into(),
                status: "missing".into(),
                rule_name: FIREWALL_RULE_NAME.into(),
                message: "Allow BlueInk in Windows Firewall so phones & laptops on this Wi-Fi can connect.".into(),
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        FirewallStatus {
            platform: current_os_label().into(),
            status: "non_windows".into(),
            rule_name: FIREWALL_RULE_NAME.into(),
            message: "Direct Wi-Fi connections are managed by your OS.".into(),
        }
    }
}

/// Triggers a SINGLE elevated Windows UAC prompt to:
/// 1. Delete ALL existing rules (including Windows' auto-created Block rules!) for the active executable path.
/// 2. Add inbound allow rules (`profile=any`) covering Private, Domain, and Public Wi-Fi/hotspots
///    for the active executable, HTTP (80 / 4310 / bound port), UDP discovery (4311), and mDNS (5353).
pub fn request_windows_firewall_allow(port: u16) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        let exe = std::env::current_exe()
            .map_err(|e| format!("Failed to locate executable: {}", e))?;
        let exe_s = exe.to_string_lossy().replace('\'', "''");
        let cmd_script = format!(
            "netsh advfirewall firewall delete rule name=all program=\"{exe}\" & \
             netsh advfirewall firewall delete rule name=\"{rn}\" & \
             netsh advfirewall firewall delete rule name=\"{rn} Ports\" & \
             netsh advfirewall firewall delete rule name=\"{rn} Discovery\" & \
             netsh advfirewall firewall add rule name=\"{rn}\" dir=in action=allow profile=any program=\"{exe}\" enable=yes && \
             netsh advfirewall firewall add rule name=\"{rn} Ports\" dir=in action=allow profile=any protocol=TCP localport=80,4310,{port} enable=yes && \
             netsh advfirewall firewall add rule name=\"{rn} Discovery\" dir=in action=allow profile=any protocol=UDP localport=4311,5353 enable=yes",
            rn = FIREWALL_RULE_NAME,
            exe = exe_s,
            port = port
        );
        let escaped_cmd = cmd_script.replace('\'', "''");
        let ps_cmd = format!(
            "$p = Start-Process -Verb RunAs -Wait -PassThru -WindowStyle Hidden -FilePath 'cmd.exe' -ArgumentList '/c {script}'; exit $p.ExitCode",
            script = escaped_cmd
        );
        let status = Command::new("powershell")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd])
            .status()
            .map_err(|e| format!("Could not launch firewall prompt: {}", e))?;
        if status.success() {
            Ok("Firewall rules added for Private & Public Wi-Fi networks.".into())
        } else {
            Err("Firewall permission was cancelled or declined.".into())
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = port;
        Ok("No Windows Firewall action needed on this OS.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_wifi_beats_wsl_hyperv_virtual_adapters() {
        let (_, _, wsl) = score_adapter("vEthernet (WSL (Hyper-V firewall))", Ipv4Addr::new(172, 25, 106, 150));
        let (_, _, docker) = score_adapter("docker0", Ipv4Addr::new(172, 17, 0, 1));
        let (is_virt_vbox, _, vbox) = score_adapter("Ethernet", Ipv4Addr::new(192, 168, 56, 1));
        let (is_virt_wifi, is_wifi, wifi) = score_adapter("Wi-Fi", Ipv4Addr::new(192, 168, 1, 42));
        let (is_virt_wifi_10, _, wifi_10) = score_adapter("Wi-Fi", Ipv4Addr::new(10, 164, 7, 150));
        let (is_virt_eth, _, eth) = score_adapter("Ethernet", Ipv4Addr::new(192, 168, 1, 10));

        assert!(!is_virt_wifi && is_wifi);
        assert!(!is_virt_wifi_10);
        assert!(!is_virt_eth);
        assert!(is_virt_vbox);
        assert!(wifi > eth);
        assert!(wifi_10 > vbox);
        assert!(eth > wsl);
        assert!(vbox < 0);
        assert!(wsl < 0);
        assert!(docker < 0);
    }

    #[test]
    fn format_origin_omits_default_http_port() {
        assert_eq!(format_origin("http", "imonline.local", 80), "http://imonline.local/");
        assert_eq!(format_origin("http", "imonline.local", 4310), "http://imonline.local:4310/");
        assert_eq!(format_origin("https", "imonline.local", 443), "https://imonline.local/");
    }

    #[test]
    fn parse_netsh_rule_distinguishes_private_only_from_public() {
        let priv_only = "Rule Name: BlueInk Local Sharing Ports\nEnabled: Yes\nDirection: In\nProfiles: Domain,Private\nLocalIP: Any\nRemoteIP: Any\nAction: Allow\n";
        let with_pub = "Rule Name: BlueInk Local Sharing Ports\nEnabled: Yes\nDirection: In\nProfiles: Domain,Private,Public\nLocalIP: Any\nAction: Allow\n";
        let with_any = "Rule Name: BlueInk Local Sharing Ports\nEnabled: Yes\nDirection: In\nProfiles: Any\nAction: Allow\n";
        assert!(!parse_netsh_rule_allows_public(priv_only));
        assert!(parse_netsh_rule_allows_public(with_pub));
        assert!(parse_netsh_rule_allows_public(with_any));
    }

    #[test]
    fn parse_netsh_program_rule_validates_exact_exe_and_public_profile() {
        let out = "Rule Name: BlueInk Local Sharing\nEnabled: Yes\nDirection: In\nProfiles: Domain,Private,Public\nProgram: C:\\Program Files\\BlueInk\\blueink-desktop.exe\nAction: Allow\n";
        assert!(parse_netsh_program_rule_allows_exe(out, r"C:\Program Files\BlueInk\blueink-desktop.exe"));
        assert!(!parse_netsh_program_rule_allows_exe(out, r"C:\Users\Demo\Desktop\blueink-desktop.exe"));
        let blocked = out.replace("Action: Allow", "Action: Block");
        assert!(!parse_netsh_program_rule_allows_exe(&blocked, r"C:\Program Files\BlueInk\blueink-desktop.exe"));
    }

    #[test]
    fn usb_tethering_beats_virtual_adapters() {
        let (is_virt_rndis, _, rndis) = score_adapter("Remote NDIS Compatible Device (RNDIS)", Ipv4Addr::new(192, 168, 42, 129));
        let (is_virt_iphone, _, iphone) = score_adapter("Apple Mobile Device Ethernet", Ipv4Addr::new(172, 20, 10, 2));
        let (is_virt_eth, _, eth) = score_adapter("Ethernet", Ipv4Addr::new(192, 168, 1, 10));
        let (is_virt_wsl, _, wsl) = score_adapter("vEthernet (WSL)", Ipv4Addr::new(172, 25, 106, 150));

        assert!(!is_virt_rndis);
        assert!(!is_virt_iphone);
        assert!(!is_virt_eth);
        assert!(is_virt_wsl);
        assert!(rndis > eth);
        assert!(rndis > wsl);
        assert!(iphone > wsl);
    }
}
