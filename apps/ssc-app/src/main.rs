//! SSC desktop application entry point.
//!
//! M0: plain binary scaffold. The Tauri 2 shell and role UI are added in M2/M6
//! per `ROADMAP.md`; keep logic out of this crate until then.
#![forbid(unsafe_code)]

fn main() {
    println!(
        "ssc-app {} (M0 scaffold: Tauri shell arrives at M2)",
        ssc_core::VERSION
    );
}
