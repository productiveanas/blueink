use blueink_daemon::{relay, start_daemon, tls_enabled_from_env, APP_VERSION};
use std::env;
use std::thread;
use std::time::Duration;

fn parse_port_flag(args: &[String]) -> Option<u16> {
    let mut i = 0;
    while i < args.len() {
        if (args[i] == "--port" || args[i] == "-p") && i + 1 < args.len() {
            return args[i + 1].parse::<u16>().ok();
        }
        i += 1;
    }
    env::var("BLUEINK_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
}

fn main() {
    let args: Vec<String> = env::args().collect();

    // Optional self-hosted zero-disk E2E encrypted blind relay server (`blueink relay --port 4320`)
    if args.get(1).map(|s| s.as_str()) == Some("relay") {
        let port = parse_port_flag(&args).unwrap_or(4320);
        if let Err(err) = relay::run_relay_server(port) {
            eprintln!("Relay error: {}", err);
            std::process::exit(1);
        }
        return;
    }

    let preferred_port = parse_port_flag(&args);
    let enable_tls = tls_enabled_from_env(&args);
    let no_browser = args.iter().any(|a| a == "--no-browser")
        || env::var("BLUEINK_NO_BROWSER").as_deref() == Ok("1");

    match start_daemon(preferred_port, enable_tls, !no_browser) {
        Ok(handle) => {
            let mdns = handle.display_local_url();
            let ip_url = {
                let st = handle.state.lock().unwrap();
                format!("http://{}:{}/", st.lan_ip, st.port)
            };
            println!("BlueInk v{} (headless CLI / server mode)", APP_VERSION);
            println!("  Local address : {}", mdns);
            println!("  Wi-Fi IP      : {}", ip_url);
            println!("  API base      : {}", handle.local_api_base);
            println!("  Tip           : Run `blueink relay --port 4320` to host an E2E blind relay.");
            loop {
                thread::sleep(Duration::from_secs(3600));
            }
        }
        Err(err) => {
            eprintln!("BlueInk failed to start: {}", err);
            std::process::exit(1);
        }
    }
}
