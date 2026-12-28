use crate::{
    create_folder_zip_file, push_file_lan_turbo, relay::http_json_request,
    start_daemon_with_config, DaemonStartConfig, APP_VERSION,
};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    Help,
    Version,
    Serve { port: Option<u16> },
    Relay {
        port: u16,
        hold_dir: Option<String>,
        hold_max_mb: u64,
    },
    Status { port: Option<u16> },
    Devices { port: Option<u16> },
    Send {
        target_path: String,
        to: Option<String>,
        burn: bool,
        port: Option<u16>,
    },
    Drop {
        target_path: String,
        burn: bool,
        receive_only: bool,
        pin: Option<String>,
        expires_in: Option<String>,
        label: Option<String>,
        port: Option<u16>,
    },
}

fn flag_value(args: &[String], names: &[&str]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        for &n in names {
            if args[i] == n && i + 1 < args.len() {
                return Some(args[i + 1].clone());
            }
            if let Some(rest) = args[i].strip_prefix(&format!("{}=", n)) {
                return Some(rest.to_string());
            }
        }
        i += 1;
    }
    None
}

fn has_flag(args: &[String], names: &[&str]) -> bool {
    args.iter().any(|a| names.contains(&a.as_str()))
}

fn parse_port(args: &[String]) -> Option<u16> {
    flag_value(args, &["--port", "-p"])
        .and_then(|s| s.parse::<u16>().ok())
        .or_else(|| env::var("BLUEINK_PORT").ok().and_then(|s| s.parse::<u16>().ok()))
}

fn first_positional(args: &[String], skip_after_value_flags: &[&str]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if skip_after_value_flags.contains(&a.as_str()) {
            i += 2;
            continue;
        }
        if a.starts_with('-') {
            i += 1;
            continue;
        }
        return Some(a.clone());
    }
    None
}

pub fn parse_cli_args(args: &[String]) -> Result<CliAction, String> {
    let Some(cmd) = args.get(1).map(|s| s.as_str()) else {
        return Ok(CliAction::Serve { port: parse_port(args) });
    };
    match cmd {
        "--help" | "-h" | "help" => Ok(CliAction::Help),
        "--version" | "-V" | "version" => Ok(CliAction::Version),
        "serve" | "--no-browser" | "--port" | "-p" | "--tls" => {
            Ok(CliAction::Serve { port: parse_port(&args[1..]) })
        }
        "relay" => {
            let port = flag_value(&args[2..], &["--port", "-p"])
                .and_then(|s| s.parse::<u16>().ok())
                .or_else(|| env::var("BLUEINK_RELAY_PORT").ok().and_then(|s| s.parse::<u16>().ok()))
                .or_else(|| env::var("PORT").ok().and_then(|s| s.parse::<u16>().ok()))
                .unwrap_or(4320);
            let hold_dir = flag_value(&args[2..], &["--hold-dir"])
                .or_else(|| env::var("BLUEINK_HOLD_DIR").ok());
            let hold_max_mb = flag_value(&args[2..], &["--hold-max-mb"])
                .and_then(|s| s.parse::<u64>().ok())
                .or_else(|| env::var("BLUEINK_HOLD_MAX_MB").ok().and_then(|s| s.parse::<u64>().ok()))
                .unwrap_or(500);
            Ok(CliAction::Relay { port, hold_dir, hold_max_mb })
        }
        "status" => Ok(CliAction::Status { port: parse_port(&args[2..]) }),
        "devices" => Ok(CliAction::Devices { port: parse_port(&args[2..]) }),
        "send" => {
            let rest = &args[2..];
            if has_flag(rest, &["--help", "-h"]) {
                return Ok(CliAction::Help);
            }
            let target_path = first_positional(rest, &["--to", "-t", "--port", "-p"])
                .ok_or_else(|| "Usage: blueink send <file-or-folder> [--to <device|lan-url>] [--burn]".to_string())?;
            Ok(CliAction::Send {
                target_path,
                to: flag_value(rest, &["--to", "-t"]),
                burn: has_flag(rest, &["--burn"]),
                port: parse_port(rest),
            })
        }
        "drop" => {
            let rest = &args[2..];
            if has_flag(rest, &["--help", "-h"]) {
                return Ok(CliAction::Help);
            }
            let target_path = first_positional(rest, &["--pin", "--expires", "--name", "--port", "-p"])
                .ok_or_else(|| "Usage: blueink drop <file-or-folder> [--burn] [--receive-only] [--pin <pin>] [--expires 5m|1h|24h|7d]".to_string())?;
            Ok(CliAction::Drop {
                target_path,
                burn: has_flag(rest, &["--burn"]),
                receive_only: has_flag(rest, &["--receive-only", "--drop-box"]),
                pin: flag_value(rest, &["--pin"]),
                expires_in: flag_value(rest, &["--expires"]),
                label: flag_value(rest, &["--name"]),
                port: parse_port(rest),
            })
        }
        other if other.starts_with('-') => Ok(CliAction::Serve { port: parse_port(&args[1..]) }),
        other => Err(format!("Unknown command `{}`. Run `blueink --help` for usage.", other)),
    }
}

pub fn print_help() {
    println!(
        r#"BlueInk v{ver} — Local-first file, folder, and clipboard sharing

USAGE:
  blueink [serve] [--port <port>] [--no-browser] [--tls]
  blueink relay [--port 4320] [--hold-dir <path>] [--hold-max-mb 500]
  blueink status [--port <port>]
  blueink devices [--port <port>]
  blueink send <file-or-folder> [--to <device-name|id|http://ip:port>] [--burn]
  blueink drop <file-or-folder> [--burn] [--receive-only] [--pin <pin>] [--expires 5m|1h|24h|7d]
  blueink --version | --help

EXAMPLES:
  blueink relay --port 4320
  blueink send ./report.pdf --to "Pixel" --burn
  blueink send ./photos --to http://192.168.1.40:4310
  blueink drop ./secret.env --burn --expires 5m
  blueink drop ./inbox --receive-only --pin 4821 --expires 24h

ENVIRONMENT:
  BLUEINK_API_BASE    Override running daemon base URL (default: auto-detect :80 / :4310)
  BLUEINK_PORT        Preferred daemon port
  BLUEINK_RELAY_PORT  Relay listen port (default: 4320)
  BLUEINK_NO_BROWSER  Set to 1 to skip opening a browser tab"#,
        ver = APP_VERSION
    );
}

fn detect_local_api(preferred_port: Option<u16>) -> Result<String, String> {
    if let Ok(base) = env::var("BLUEINK_API_BASE") {
        let b = base.trim().trim_end_matches('/').to_string();
        if !b.is_empty() {
            return Ok(b);
        }
    }
    let mut candidates = Vec::new();
    if let Some(p) = preferred_port {
        candidates.push(format!("http://127.0.0.1:{}", p));
    } else {
        candidates.push("http://127.0.0.1:80".to_string());
        candidates.push("http://127.0.0.1:4310".to_string());
    }
    for c in &candidates {
        if let Ok((code, v)) = http_json_request("GET", &format!("{}/api/hello", c), None, None) {
            if code == 200 && v["product"].as_str() == Some("BlueInk") {
                return Ok(c.clone());
            }
        }
    }
    Err(format!(
        "No running BlueInk daemon found ({}). Start BlueInk Desktop or run `blueink serve` first.",
        candidates.join(", ")
    ))
}

fn blake3_hex(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut f = fs::File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => { hasher.update(&buf[..n]); }
            Err(_) => return None,
        }
    }
    Some(hasher.finalize().to_hex().to_string())
}

pub fn run_status(port: Option<u16>) -> Result<(), String> {
    let base = detect_local_api(port)?;
    let (code, st) = http_json_request("GET", &format!("{}/api/status", base), None, None)?;
    if code != 200 {
        return Err(format!("Daemon returned HTTP {}", code));
    }
    println!("BlueInk v{} — {}", st["version"].as_str().unwrap_or(APP_VERSION), st["deviceName"].as_str().unwrap_or("BlueInk"));
    println!("  Local URL        : {}", st["mdnsUrl"].as_str().unwrap_or(""));
    println!("  Wi-Fi IP URL     : {}", st["lanUrl"].as_str().unwrap_or(""));
    println!("  Active transfers : {}", st["activeTransfers"].as_array().map(|a| a.len()).unwrap_or(0));
    println!("  Paired devices   : {}", st["pairedDevices"].as_array().map(|a| a.len()).unwrap_or(0));
    println!("  Shared folders   : {}", st["spaces"].as_array().map(|a| a.len()).unwrap_or(0));
    println!("  Sync rules       : {}", st["syncRules"].as_array().map(|a| a.len()).unwrap_or(0));
    Ok(())
}

pub fn run_devices(port: Option<u16>) -> Result<(), String> {
    let base = detect_local_api(port)?;
    let (code, resp) = http_json_request("GET", &format!("{}/api/devices", base), None, None)?;
    if code != 200 {
        return Err(format!("Daemon returned HTTP {}", code));
    }
    let devs = resp["devices"].as_array().cloned().unwrap_or_default();
    if devs.is_empty() {
        println!("No paired devices yet. Pair one in BlueInk Desktop or the Android app.");
        return Ok(());
    }
    for d in devs {
        let online = if d["online"].as_bool().unwrap_or(false) { "online" } else { "offline" };
        println!(
            "{}  {}  [{}]  ({})",
            d["id"].as_str().unwrap_or(""),
            d["name"].as_str().unwrap_or("Device"),
            d["osLabel"].as_str().unwrap_or("device"),
            online
        );
    }
    Ok(())
}

pub fn run_send(target_path: &str, to: Option<&str>, burn: bool, port: Option<u16>) -> Result<(), String> {
    let src = PathBuf::from(target_path);
    if !src.exists() {
        return Err(format!("Path does not exist: {}", target_path));
    }
    let abs = fs::canonicalize(&src).unwrap_or_else(|_| src.clone());

    // Direct LAN Turbo push when `--to http://ip:port` is provided
    if let Some(dest) = to {
        if dest.starts_with("http://") || dest.starts_with("https://") {
            let (send_file, temp_zip, rel_name) = if abs.is_dir() {
                let folder_name = abs.file_name().and_then(|n| n.to_str()).unwrap_or("folder");
                let tmp = env::temp_dir().join(format!("blueink_cli_{}.zip", std::process::id()));
                create_folder_zip_file(&abs, &tmp)?;
                (tmp.clone(), Some(tmp), format!("{}.zip", folder_name))
            } else {
                let name = abs.file_name().and_then(|n| n.to_str()).unwrap_or("file.bin").to_string();
                (abs.clone(), None, name)
            };
            let size = fs::metadata(&send_file).map_err(|e| e.to_string())?.len();
            let temp_state_dir = env::temp_dir().join("blueink_cli_tmp_state");
            let temp_recv_dir = env::temp_dir().join("blueink_cli_tmp_recv");
            let dummy = start_daemon_with_config(DaemonStartConfig {
                preferred_port: Some(0),
                enable_tls: false,
                open_browser: false,
                state_dir: Some(temp_state_dir),
                received_dir: Some(temp_recv_dir),
                device_name: Some("BlueInk CLI".into()),
            })?;
            let res = push_file_lan_turbo(&dummy.state, dest, &send_file, &rel_name, size, "BlueInk CLI", "");
            if let Some(z) = temp_zip {
                let _ = fs::remove_file(z);
            }
            res?;
            println!("Sent {} ({} bytes) directly to {}", rel_name, size, dest);
            return Ok(());
        }
    }

    let base = detect_local_api(port)?;
    let (dcode, dresp) = http_json_request("GET", &format!("{}/api/devices", base), None, None)?;
    if dcode != 200 {
        return Err(format!("Could not list devices (HTTP {})", dcode));
    }
    let devs = dresp["devices"].as_array().cloned().unwrap_or_default();
    if devs.is_empty() {
        return Err("No paired devices found. Pass --to http://<peer-ip>:4310 or pair a device first.".into());
    }
    let chosen = match to {
        Some(q) => {
            let ql = q.to_ascii_lowercase();
            devs.iter()
                .find(|d| d["id"].as_str() == Some(q))
                .or_else(|| {
                    devs.iter().find(|d| {
                        d["name"].as_str().unwrap_or("").to_ascii_lowercase().contains(&ql)
                    })
                })
                .ok_or_else(|| format!("No paired device matches `{}`. Run `blueink devices`.", q))?
        }
        None => {
            if devs.len() == 1 {
                &devs[0]
            } else {
                return Err("Multiple paired devices found. Specify --to <name-or-id>.".into());
            }
        }
    };
    let dev_id = chosen["id"].as_str().ok_or("Invalid device id")?;
    let dev_name = chosen["name"].as_str().unwrap_or("Device");
    let body = serde_json::json!({
        "paths": [abs.to_string_lossy().to_string()],
        "burnAfterRead": burn,
    });
    let (scode, sresp) = http_json_request(
        "POST",
        &format!("{}/api/devices/{}/send", base, dev_id),
        None,
        Some(&body),
    )?;
    if scode != 200 || !sresp["ok"].as_bool().unwrap_or(false) {
        return Err(format!(
            "Send failed: {}",
            sresp["error"].as_str().unwrap_or("unknown error")
        ));
    }
    if sresp["queued"].as_bool() == Some(true) {
        println!(
            "{}",
            sresp["message"]
                .as_str()
                .unwrap_or("Device is offline — queued in Outbox until it reconnects.")
        );
    } else {
        println!(
            "Queued {} → {}{}",
            abs.file_name().and_then(|n| n.to_str()).unwrap_or(target_path),
            dev_name,
            if burn { " (Burn After Read)" } else { "" }
        );
    }
    Ok(())
}

pub fn run_drop(
    target_path: &str,
    burn: bool,
    receive_only: bool,
    pin: Option<&str>,
    expires_in: Option<&str>,
    label: Option<&str>,
    port: Option<u16>,
) -> Result<(), String> {
    let src = PathBuf::from(target_path);
    if !src.exists() {
        return Err(format!("Path does not exist: {}", target_path));
    }
    let abs = fs::canonicalize(&src).unwrap_or_else(|_| src.clone());
    let base = detect_local_api(port)?;

    let (root_dir, rel_path) = if abs.is_dir() {
        (abs.clone(), String::new())
    } else {
        let parent = abs.parent().ok_or("Could not determine parent folder")?.to_path_buf();
        let name = abs.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        (parent, name)
    };
    let space_name = label
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            root_dir.file_name().and_then(|n| n.to_str()).unwrap_or("CLI Drop").to_string()
        });
    let sp_body = serde_json::json!({
        "name": space_name,
        "rootPath": root_dir.to_string_lossy().to_string(),
        "permission": if receive_only { "drop_two_way" } else { "read_download" },
    });
    let (sp_code, sp_resp) = http_json_request("POST", &format!("{}/api/spaces", base), None, Some(&sp_body))?;
    if sp_code != 200 || !sp_resp["ok"].as_bool().unwrap_or(false) {
        return Err(format!(
            "Could not register shared space: {}",
            sp_resp["error"].as_str().unwrap_or("unknown error")
        ));
    }
    let space_id = sp_resp["space"]["id"].as_str().ok_or("Missing space id")?;
    let mut link_body = serde_json::json!({
        "spaceId": space_id,
        "relPath": rel_path,
        "mode": if receive_only { "drop_box" } else { "share" },
        "permission": if receive_only { "drop_two_way" } else { "read_download" },
        "burnAfterRead": burn && !receive_only,
    });
    if let Some(p) = pin {
        link_body["pin"] = serde_json::json!(p);
    }
    if let Some(exp) = expires_in {
        link_body["expiresIn"] = serde_json::json!(exp);
    } else if burn {
        link_body["expiresIn"] = serde_json::json!("5m");
    }
    let (lk_code, lk_resp) = http_json_request("POST", &format!("{}/api/share-links", base), None, Some(&link_body))?;
    if lk_code != 200 || !lk_resp["ok"].as_bool().unwrap_or(false) {
        return Err(format!(
            "Could not create link: {}",
            lk_resp["error"].as_str().unwrap_or("unknown error")
        ));
    }
    println!("BlueInk {} created:", if receive_only { "Drop Box" } else if burn { "Burn-After-Read Link" } else { "Share Link" });
    if let Some(du) = lk_resp["dropUrl"].as_str() {
        println!("  Public Drop URL : {}", du);
    }
    println!("  Local URL       : {}", lk_resp["url"].as_str().unwrap_or(""));
    println!("  Wi-Fi IP URL    : {}", lk_resp["ipUrl"].as_str().unwrap_or(""));
    if let Some(p) = pin {
        println!("  PIN             : {}", p);
    }
    if abs.is_file() {
        if let Some(hash) = blake3_hex(&abs) {
            println!("  BLAKE3          : {}", hash);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn cli_parses_all_power_commands() {
        assert_eq!(parse_cli_args(&sv(&["blueink", "--help"])).unwrap(), CliAction::Help);
        assert_eq!(parse_cli_args(&sv(&["blueink", "--version"])).unwrap(), CliAction::Version);
        assert_eq!(
            parse_cli_args(&sv(&["blueink", "relay", "--port", "5500"])).unwrap(),
            CliAction::Relay { port: 5500, hold_dir: None, hold_max_mb: 500 }
        );
        assert_eq!(
            parse_cli_args(&sv(&["blueink", "relay", "--port", "5500", "--hold-dir", "/tmp/hold", "--hold-max-mb", "100"])).unwrap(),
            CliAction::Relay { port: 5500, hold_dir: Some("/tmp/hold".into()), hold_max_mb: 100 }
        );
        assert_eq!(
            parse_cli_args(&sv(&["blueink", "send", "report.pdf", "--to", "Pixel", "--burn"])).unwrap(),
            CliAction::Send {
                target_path: "report.pdf".into(),
                to: Some("Pixel".into()),
                burn: true,
                port: None,
            }
        );
        assert_eq!(
            parse_cli_args(&sv(&["blueink", "drop", "secret.env", "--burn", "--pin", "1234", "--expires", "5m"])).unwrap(),
            CliAction::Drop {
                target_path: "secret.env".into(),
                burn: true,
                receive_only: false,
                pin: Some("1234".into()),
                expires_in: Some("5m".into()),
                label: None,
                port: None,
            }
        );
        assert!(parse_cli_args(&sv(&["blueink", "send"])).is_err());
        assert!(parse_cli_args(&sv(&["blueink", "bogus"])).is_err());
    }
}
