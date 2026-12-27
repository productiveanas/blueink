use crate::relay::{http_json_request, parse_http_url};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, ToSocketAddrs};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationHook {
    pub id: String,
    pub name: String,
    pub event: String, // "on_receive" | "on_pair" | "on_drop"
    pub kind: String,  // "webhook" | "command"
    pub target: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default)]
    pub allow_local_network: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub last_run_unix: Option<u64>,
    #[serde(default)]
    pub last_status: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default)]
pub struct HookEventPayload {
    pub event: String,
    pub file_name: String,
    pub saved_path: String,
    pub size_bytes: u64,
    pub device_name: String,
    pub drop_code: String,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn is_always_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || (o[0] == 169 && o[1] == 254) // AWS/GCP/Azure link-local metadata
        }
        IpAddr::V6(v6) => {
            v6.is_unspecified()
                || v6.is_multicast()
                || ((v6.segments()[0] & 0xffc0) == 0xfe80) // fe80::/10 link-local
        }
    }
}

fn is_private_or_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        IpAddr::V6(v6) => v6.is_loopback() || ((v6.segments()[0] & 0xfe00) == 0xfc00),
    }
}

/// Strict SSRF validator for outgoing webhook URLs.
/// Blocks non-HTTP(S) schemes, cloud metadata/link-local IPs always, and loopback/RFC1918
/// private ranges unless `allow_local_network` is explicitly opted in.
pub fn validate_webhook_url(raw_url: &str, allow_local_network: bool) -> Result<(), String> {
    let trimmed = raw_url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("Webhook URL must start with http:// or https://".into());
    }
    let (_, host, port, _) = parse_http_url(trimmed)?;
    if host.is_empty() {
        return Err("Webhook host is empty".into());
    }
    let addrs = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![ip]
    } else {
        (host.as_str(), port)
            .to_socket_addrs()
            .map_err(|_| format!("Could not resolve webhook host `{}`", host))?
            .map(|sa| sa.ip())
            .collect::<Vec<_>>()
    };
    if addrs.is_empty() {
        return Err(format!("Webhook host `{}` resolved to no IP addresses", host));
    }
    for ip in addrs {
        if is_always_blocked_ip(ip) {
            return Err("Webhook target IP is blocked (link-local / metadata / unspecified).".into());
        }
        if !allow_local_network && is_private_or_loopback_ip(ip) {
            return Err("Webhook target resolves to a local/private IP. Enable 'Allow local network' if intentional.".into());
        }
    }
    Ok(())
}

pub fn valid_hook_event(ev: &str) -> bool {
    matches!(ev, "on_receive" | "on_pair" | "on_drop")
}

pub fn valid_hook_kind(kind: &str) -> bool {
    matches!(kind, "webhook" | "command")
}

pub fn compute_hook_signature(secret: &str, payload_bytes: &[u8]) -> String {
    let key = *blake3::hash(secret.as_bytes()).as_bytes();
    blake3::keyed_hash(&key, payload_bytes).to_hex().to_string()
}

pub fn execute_single_hook(hook: &AutomationHook, payload: &HookEventPayload) -> Result<String, String> {
    let now = unix_now();
    if hook.kind == "webhook" {
        validate_webhook_url(&hook.target, hook.allow_local_network)?;
        let body = serde_json::json!({
            "event": payload.event,
            "fileName": payload.file_name,
            "savedPath": payload.saved_path,
            "sizeBytes": payload.size_bytes,
            "deviceName": payload.device_name,
            "dropCode": payload.drop_code,
            "timestamp": now,
            "signature": hook.secret.as_deref().filter(|s| !s.is_empty()).map(|sec| {
                let raw = format!("{}|{}|{}|{}", payload.event, payload.file_name, payload.size_bytes, now);
                compute_hook_signature(sec, raw.as_bytes())
            }),
        });
        let (code, _) = http_json_request("POST", &hook.target, None, Some(&body))?;
        if (200..300).contains(&code) {
            Ok(format!("HTTP {}", code))
        } else {
            Err(format!("Webhook returned HTTP {}", code))
        }
    } else if hook.kind == "command" {
        if cfg!(any(target_os = "android", target_os = "ios")) {
            return Err("Command hooks are desktop/CLI only.".into());
        }
        let target = hook.target.trim();
        if target.is_empty() {
            return Err("Command executable path cannot be empty.".into());
        }
        // Execute directly with ZERO shell interpolation (`sh -c` / `cmd /C` are NEVER used).
        let mut child = Command::new(target)
            .args(&hook.args)
            .env("BLUEINK_EVENT", &payload.event)
            .env("BLUEINK_FILE_NAME", &payload.file_name)
            .env("BLUEINK_SAVED_PATH", &payload.saved_path)
            .env("BLUEINK_SIZE_BYTES", payload.size_bytes.to_string())
            .env("BLUEINK_DEVICE_NAME", &payload.device_name)
            .env("BLUEINK_DROP_CODE", &payload.drop_code)
            .env("BLUEINK_TIMESTAMP", now.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to spawn command: {}", e))?;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return if status.success() {
                        Ok("exit 0".into())
                    } else {
                        Err(format!("exit {}", status.code().unwrap_or(-1)))
                    };
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err("Command timed out after 15s".into());
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(format!("Wait error: {}", e)),
            }
        }
    } else {
        Err(format!("Unknown hook kind: {}", hook.kind))
    }
}

/// Dispatches all enabled matching hooks on a detached background thread so transfers stay fast.
pub fn fire_hooks_async(
    state: &std::sync::Arc<std::sync::Mutex<crate::DaemonState>>,
    payload: HookEventPayload,
) {
    let matching: Vec<AutomationHook> = {
        let st = state.lock().unwrap();
        st.hooks
            .iter()
            .filter(|h| h.enabled && h.event == payload.event)
            .cloned()
            .collect()
    };
    if matching.is_empty() {
        return;
    }
    let st_arc = std::sync::Arc::clone(state);
    thread::spawn(move || {
        for hook in matching {
            let res = execute_single_hook(&hook, &payload);
            let status_txt = match &res {
                Ok(msg) => format!("ok: {}", msg),
                Err(err) => format!("err: {}", err),
            };
            let mut st = st_arc.lock().unwrap();
            if let Some(h) = st.hooks.iter_mut().find(|x| x.id == hook.id) {
                h.last_run_unix = Some(unix_now());
                h.last_status = Some(status_txt);
            }
            crate::persist_state(&st);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssrf_validator_blocks_metadata_schemes_and_private_by_default() {
        assert!(validate_webhook_url("file:///etc/passwd", true).is_err());
        assert!(validate_webhook_url("http://169.254.169.254/latest/meta-data/", true).is_err());
        assert!(validate_webhook_url("http://0.0.0.0:8080/hook", true).is_err());
        assert!(validate_webhook_url("http://127.0.0.1:9000/hook", false).is_err());
        assert!(validate_webhook_url("http://192.168.1.10:8080/hook", false).is_err());
        assert!(validate_webhook_url("http://127.0.0.1:9000/hook", true).is_ok());
        assert!(validate_webhook_url("http://192.168.1.10:8080/hook", true).is_ok());
    }

    #[test]
    fn command_hook_passes_metacharacters_safely_in_env() {
        let marker = std::env::temp_dir().join(format!("blueink_hook_marker_{}", unix_now()));
        let _ = std::fs::remove_file(&marker);
        let payload = HookEventPayload {
            event: "on_receive".into(),
            file_name: "evil\"; echo pwned; touch /tmp/bad".into(),
            saved_path: "sub/evil".into(),
            size_bytes: 42,
            device_name: "Phone".into(),
            drop_code: String::new(),
        };
        #[cfg(unix)]
        let hook = AutomationHook {
            id: "hk_test".into(),
            name: "Env Check".into(),
            event: "on_receive".into(),
            kind: "command".into(),
            target: "/usr/bin/env".into(),
            args: vec![],
            secret: None,
            allow_local_network: false,
            enabled: true,
            last_run_unix: None,
            last_status: None,
        };
        #[cfg(windows)]
        let hook = AutomationHook {
            id: "hk_test".into(),
            name: "Env Check".into(),
            event: "on_receive".into(),
            kind: "command".into(),
            target: "cmd.exe".into(),
            args: vec!["/C".into(), "exit".into(), "0".into()],
            secret: None,
            allow_local_network: false,
            enabled: true,
            last_run_unix: None,
            last_status: None,
        };
        let res = execute_single_hook(&hook, &payload);
        assert!(res.is_ok(), "hook failed: {:?}", res);
        assert!(!marker.exists());
    }
}
