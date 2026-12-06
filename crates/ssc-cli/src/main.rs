//! SSC headless CLI: capture tests, host/viewer harness, and benchmarks.
//!
//! Subcommands are added per milestone (M2: `capture-test`, M3: `serve`,
//! `connect`, `bench`). See `TESTING.md` §4.
#![forbid(unsafe_code)]

fn main() {
    println!(
        "ssc-cli {} (M0 scaffold: subcommands arrive with M2/M3)",
        ssc_core::VERSION
    );
}
