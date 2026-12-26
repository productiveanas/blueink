use blueink_daemon::{create_folder_zip_file, push_file_lan_turbo, start_daemon_with_config, DaemonStartConfig};
use std::fs::{self, File};
use std::io::Write;
use std::time::Instant;

fn main() {
    let base = std::env::temp_dir().join("blueink_bench_v201");
    let _ = fs::remove_dir_all(&base);
    let recv_dir = base.join("recv");
    let state_dir = base.join("state");
    let zip_src = base.join("zip_src");
    fs::create_dir_all(&recv_dir).unwrap();
    fs::create_dir_all(&state_dir).unwrap();
    fs::create_dir_all(&zip_src).unwrap();

    // 1. Direct LAN Turbo 100 MiB loopback benchmark (1 MiB buffers + TCP_NODELAY + 4 parallel streams)
    let size_100m: usize = 100 * 1024 * 1024;
    let src_100m = base.join("payload_100m.bin");
    {
        let mut f = File::create(&src_100m).unwrap();
        let block = vec![0x5Au8; 1024 * 1024];
        for _ in 0..100 {
            f.write_all(&block).unwrap();
        }
    }
    let daemon = start_daemon_with_config(DaemonStartConfig {
        preferred_port: Some(0),
        enable_tls: false,
        open_browser: false,
        state_dir: Some(state_dir),
        received_dir: Some(recv_dir.clone()),
        device_name: Some("BenchHost".into()),
    })
    .expect("start bench daemon");

    let t0 = Instant::now();
    push_file_lan_turbo(
        &daemon.state,
        &daemon.local_api_base,
        &src_100m,
        "bench_100m.bin",
        size_100m as u64,
        "BenchClient",
        "",
    )
    .expect("LAN turbo push");
    let lan_secs = t0.elapsed().as_secs_f64();
    let lan_mbs = 100.0 / lan_secs;
    let out_len = fs::metadata(recv_dir.join("bench_100m.bin")).unwrap().len();
    assert_eq!(out_len, size_100m as u64, "100 MiB file size mismatch");
    println!(
        "BENCH_LAN_TURBO_100MB secs={:.3} speed_mbs={:.2}",
        lan_secs, lan_mbs
    );

    // 2. Smart-ZIP 50 MiB mixed media folder benchmark (35 MiB Stored .mp4/.jpg + 15 MiB Deflated .txt)
    let block = vec![0x33u8; 1024 * 1024];
    {
        let mut f = File::create(zip_src.join("video_25m.mp4")).unwrap();
        for _ in 0..25 {
            f.write_all(&block).unwrap();
        }
        let mut f = File::create(zip_src.join("photo_10m.jpg")).unwrap();
        for _ in 0..10 {
            f.write_all(&block).unwrap();
        }
        let mut f = File::create(zip_src.join("logs_15m.txt")).unwrap();
        let line = b"blueink smart zip benchmark log line 0123456789\n";
        let mut written = 0usize;
        while written < 15 * 1024 * 1024 {
            f.write_all(line).unwrap();
            written += line.len();
        }
    }
    let out_zip = base.join("mixed_50m.zip");
    let tz = Instant::now();
    let zip_bytes = create_folder_zip_file(&zip_src, &out_zip).expect("smart zip");
    let zip_secs = tz.elapsed().as_secs_f64();
    let zip_mbs = 50.0 / zip_secs;
    println!(
        "BENCH_SMART_ZIP_50MB secs={:.3} speed_mbs={:.2} out_mb={:.2}",
        zip_secs,
        zip_mbs,
        zip_bytes as f64 / (1024.0 * 1024.0)
    );

    if lan_mbs < 80.0 {
        let td = Instant::now();
        let copy_dst = base.join("seq_copy_100m.bin");
        let copied = fs::copy(&src_100m, &copy_dst).unwrap_or(0);
        let copy_secs = td.elapsed().as_secs_f64();
        let copy_mbs = (copied as f64 / (1024.0 * 1024.0)) / copy_secs.max(0.0001);
        println!(
            "BENCH_LAN_TURBO_DIAG seq_copy_secs={:.3} seq_copy_mbs={:.2} copied_bytes={}",
            copy_secs, copy_mbs, copied
        );
    }

    let _ = fs::remove_dir_all(&base);
    assert!(
        lan_mbs >= 80.0,
        "LAN Turbo 100 MB speed {:.2} MB/s < 80 MB/s gate",
        lan_mbs
    );
}
