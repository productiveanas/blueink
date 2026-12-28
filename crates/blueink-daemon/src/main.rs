use blueink_daemon::cli_commands::{
    parse_cli_args, print_help, run_devices, run_drop, run_send, run_status, CliAction,
};
use blueink_daemon::{relay, start_daemon, tls_enabled_from_env, APP_VERSION};
use std::env;
use std::thread;
use std::time::Duration;

fn main() {
    let args: Vec<String> = env::args().collect();
    let action = match parse_cli_args(&args) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("Error: {}", err);
            std::process::exit(2);
        }
    };

    match action {
        CliAction::Help => print_help(),
        CliAction::Version => println!("blueink {}", APP_VERSION),
        CliAction::Relay { port, hold_dir, hold_max_mb } => {
            if let Err(err) = relay::run_relay_server_with_hold(port, hold_dir.map(std::path::PathBuf::from), hold_max_mb) {
                eprintln!("Relay error: {}", err);
                std::process::exit(1);
            }
        }
        CliAction::Status { port } => {
            if let Err(err) = run_status(port) {
                eprintln!("Error: {}", err);
                std::process::exit(1);
            }
        }
        CliAction::Devices { port } => {
            if let Err(err) = run_devices(port) {
                eprintln!("Error: {}", err);
                std::process::exit(1);
            }
        }
        CliAction::Send { target_path, to, burn, port } => {
            if let Err(err) = run_send(&target_path, to.as_deref(), burn, port) {
                eprintln!("Error: {}", err);
                std::process::exit(1);
            }
        }
        CliAction::Drop { target_path, burn, receive_only, pin, expires_in, label, port } => {
            if let Err(err) = run_drop(
                &target_path,
                burn,
                receive_only,
                pin.as_deref(),
                expires_in.as_deref(),
                label.as_deref(),
                port,
            ) {
                eprintln!("Error: {}", err);
                std::process::exit(1);
            }
        }
        CliAction::Serve { port } => {
            let enable_tls = tls_enabled_from_env(&args);
            let no_browser = args.iter().any(|a| a == "--no-browser")
                || env::var("BLUEINK_NO_BROWSER").as_deref() == Ok("1");
            match start_daemon(port, enable_tls, !no_browser) {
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
                    println!("  Tip           : Run `blueink --help` for send, drop, status, devices, and relay commands.");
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
    }
}
