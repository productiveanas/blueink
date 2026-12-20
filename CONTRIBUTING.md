# Contributing to BlueInk

Thank you for helping make **BlueInk** safer, faster, and easier to use.

## Development Setup

Requirements:
- Rust stable toolchain (`1.80+`, tested on `1.100.1`) with `clippy` (`rustup component add clippy`).

```bash
git clone https://github.com/productiveanas/blueink.git
cd blueink
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run --release --example bench_blueink
```

## Pull Request Standards

1. **Zero Clippy Warnings:** `cargo clippy --workspace --all-targets -- -D warnings` must pass.
2. **Tests First:** Every bug fix or security change must include a focused regression test.
3. **Zero External Network Calls in UI:** Keep `crates/blueink-daemon/ui/*.html` 100% offline (no CDN fonts/scripts) and never interpolate untrusted filenames via `.innerHTML`.
4. **Honest Documentation:** Distinguish clearly between *Works Today* and *In Testing / Planned*, and never commit unmeasured performance claims.
5. **Dual Licensing:** By contributing, you agree your contributions are licensed under **`MIT OR Apache-2.0`**.

## Security Bugs

Do **not** report security vulnerabilities in public issues. Email **`productiveanas@gmail.com`** per [`SECURITY.md`](SECURITY.md).
