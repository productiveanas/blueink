use blueink_core::chunker::DEFAULT_CHUNK_SIZE;
use blueink_core::{DeviceIdentity, FileManifest, WorkspaceCrdt};
use std::collections::HashSet;
use std::hint::black_box;
use std::time::Instant;

fn main() {
    // 1. BLAKE3 64 KiB content-addressed chunking across 64 MiB deterministic payload
    let total_bytes: usize = 64 * 1024 * 1024;
    let payload: Vec<u8> = (0..total_bytes)
        .map(|i| {
            let mut x = (i as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            (x ^ (x >> 31)) as u8
        })
        .collect();
    let total_mib = total_bytes as f64 / (1024.0 * 1024.0);

    let t0 = Instant::now();
    let manifest = FileManifest::from_bytes("archive/dataset_64m.bin", &payload, DEFAULT_CHUNK_SIZE);
    let chunk_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let chunk_mbps = total_mib / (chunk_ms / 1000.0);

    // 2. BLAKE3 chunk integrity verification across all 1,024 chunks
    let t1 = Instant::now();
    let mut verified_ok = 0usize;
    for (idx, slice) in payload.chunks(DEFAULT_CHUNK_SIZE).enumerate() {
        if manifest.verify_chunk(idx, slice) {
            verified_ok += 1;
        }
    }
    let verify_ms = t1.elapsed().as_secs_f64() * 1000.0;
    let verify_mbps = total_mib / (verify_ms / 1000.0);
    assert_eq!(verified_ok, manifest.chunks.len());

    // 3. Delta resume diff (95% already cached on peer)
    let cached_count = (manifest.chunks.len() * 95) / 100;
    let have_hashes: HashSet<String> = manifest
        .chunks
        .iter()
        .take(cached_count)
        .map(|c| c.blake3_hex.clone())
        .collect();
    let t2 = Instant::now();
    let missing = black_box(manifest.missing_chunks(&have_hashes));
    let delta_us = t2.elapsed().as_secs_f64() * 1_000_000.0;
    assert!(!missing.is_empty());

    // 4. Ed25519 pairing ticket sign + verify (500 iterations)
    let id = DeviceIdentity::generate("Bench-Workstation");
    let iters = 500u32;
    let t3 = Instant::now();
    let mut tickets = Vec::with_capacity(iters as usize);
    for _ in 0..iters {
        tickets.push(id.create_pairing_ticket("192.168.1.42:4310", 300));
    }
    let sign_ms = t3.elapsed().as_secs_f64() * 1000.0;
    let sign_us = (sign_ms * 1000.0) / f64::from(iters);
    let sign_ops = f64::from(iters) / (sign_ms / 1000.0);

    let t4 = Instant::now();
    let mut valid_tickets = 0u32;
    for ticket in &tickets {
        if ticket.verify().is_ok() {
            valid_tickets += 1;
        }
    }
    let ed_verify_ms = t4.elapsed().as_secs_f64() * 1000.0;
    let ed_verify_us = (ed_verify_ms * 1000.0) / f64::from(iters);
    let ed_verify_ops = f64::from(iters) / (ed_verify_ms / 1000.0);
    assert_eq!(valid_tickets, iters);

    // 5. Workspace CRDT updates + merge (10,000 updates)
    let crdt_ops = 10_000u64;
    let mut a = WorkspaceCrdt::new();
    let mut b = WorkspaceCrdt::new();
    let t5 = Instant::now();
    for i in 0..crdt_ops {
        let key = format!("k{}", i % 256);
        let val = format!("v{}", i);
        if i % 2 == 0 {
            a.set(key, val, 1000 + i, "dev-a");
        } else {
            b.set(key, val, 1000 + i, "dev-b");
        }
    }
    a.merge(&b);
    let crdt_ms = t5.elapsed().as_secs_f64() * 1000.0;
    let crdt_ops_sec = (crdt_ops as f64) / (crdt_ms / 1000.0);
    assert_eq!(a.entries.len(), 256);

    println!("==============================================================");
    println!("  BlueInk Core Rust Benchmark (Release Mode)");
    println!("==============================================================");
    println!(
        "  BLAKE3 chunking (64 MiB / 64 KiB): {:7.2} ms  ({:8.1} MB/s)",
        chunk_ms, chunk_mbps
    );
    println!(
        "  BLAKE3 verify   (1,024 chunks):    {:7.2} ms  ({:8.1} MB/s)",
        verify_ms, verify_mbps
    );
    println!(
        "  Delta diff      (95% cached):      {:7.2} us  ({} missing chunks)",
        delta_us,
        missing.len()
    );
    println!(
        "  Ed25519 sign    (500 tickets):     {:7.2} us/op ({:7.0} ops/s)",
        sign_us, sign_ops
    );
    println!(
        "  Ed25519 verify  (500 tickets):     {:7.2} us/op ({:7.0} ops/s)",
        ed_verify_us, ed_verify_ops
    );
    println!(
        "  CRDT set+merge  (10,000 updates):  {:7.2} ms  ({:8.0} ops/s)",
        crdt_ms, crdt_ops_sec
    );
    println!("==============================================================");
    println!(
        "BLUEINK_CORE_BENCHMARK payload_mib={:.0} chunks={} chunk_ms={:.2} chunk_mbps={:.1} verify_ms={:.2} verify_mbps={:.1} delta_us={:.2} delta_missing={} ed25519_sign_us={:.2} ed25519_sign_ops={:.0} ed25519_verify_us={:.2} ed25519_verify_ops={:.0} crdt_ms={:.2} crdt_ops_sec={:.0}",
        total_mib,
        manifest.chunks.len(),
        chunk_ms,
        chunk_mbps,
        verify_ms,
        verify_mbps,
        delta_us,
        missing.len(),
        sign_us,
        sign_ops,
        ed_verify_us,
        ed_verify_ops,
        crdt_ms,
        crdt_ops_sec
    );
}
