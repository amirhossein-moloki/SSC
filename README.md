# SSC — Screen Share & Control

LAN screen sharing with remote mouse/keyboard control and system audio.
Rust + Tauri 2. Windows 10+, macOS 13+, Linux (X11).

**Status:** M2 preview + M3 video pipeline in progress. See `PROGRESS.md` for the real state.

## Docs (read in this order)

1. `SPEC.md` — product scope and acceptance scenarios
2. `ARCHITECTURE.md` — components, wire protocol, pipelines
3. `DECISIONS.md` — locked ADRs
4. `ROADMAP.md` — milestones and gates
5. `TESTING.md` — how done is proven
6. `AGENTS.md` — agent operating contract

## Build

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace
```

Requires the Rust stable toolchain (see `rust-toolchain.toml`) and, on Windows,
MSVC build tools.
