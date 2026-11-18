//! ITL / Speak-ez local session environment.
//!
//! Loopback-only ephemeral stack: Terp, optional Zakura (Zcash regtest),
//! optional Penumbra, Penumbra↔Terp Hermes, and the Speak-ez backends.
//!
//! ```text
//! cargo run -p ict-rs --example itl_session_env -- up
//! cargo run -p ict-rs --example itl_session_env -- health
//! cargo run -p ict-rs --example itl_session_env -- down
//! ```
//!
//! Or the script directly: `scripts/itl_session_env.sh up`.
//!
//! Requires host bins as documented in `ict_rs::chain::itl_session`.
//! Never joins a public relay or mainnet.

use std::env;
use std::process::{Command, Stdio};

fn main() {
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../scripts/itl_session_env.sh"
    );
    let cmd = env::args().nth(1).unwrap_or_else(|| "health".to_string());
    if matches!(cmd.as_str(), "-h" | "--help" | "help") {
        eprintln!("usage: itl_session_env [up|health|seed|down]");
        std::process::exit(0);
    }
    let status = Command::new("bash")
        .arg(script)
        .arg(&cmd)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .expect("spawn itl_session_env.sh");
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
}
