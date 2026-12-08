//! ITL / Speak-ez local session environment.
//!
//! A reusable ict-rs capability, in the same shape as the Penumbra local
//! environments (`penumbra_kms_local`, `penumbra_terp_relay`): a supervised
//! loopback stack plus a thin Rust API and example.
//!
//! `scripts/sezs_session_env.sh` (also `LOCAL_ENV_SCRIPT`) does the process
//! lifecycle: `up`, `health`, `seed`, `down`.
//!
//! Stack (all binds are `127.0.0.1`):
//! - single-node Terp (`terpd` + zk-wasmvm), via ITL `localterp` or reuse
//! - single-node Zcash regtest (`zakurad` Linux ELF in Docker) when `ZAKURAD_BIN` is set
//! - compact / light-wallet sidecar when `LIGHTWALLETD_BIN` is set (optional)
//! - single-node Penumbra (`pd` + CometBFT + kms) when those bins are set
//! - Penumbra↔Terp IBC relayer (Hermes) when `HERMES_BIN` is set
//! - session backends: minirelay, frostd-lite, bouncer, splash (root publisher
//!   lives inside splash when a contract address is configured)
//!
//! **Zcash↔Penumbra relayer:** not implemented. Zcash is not an IBC chain, and
//! this repository has no ZEC↔UM bridge or packet relayer. The Penumbra↔Terp
//! path is ICS-20 via the existing `penumbra_terp_relay` environment. A later
//! option would be an application-level watcher, not Hermes.
//!
//! Never joins `relay.zafu.pro`, rotko, `penumbra.zone`, `morocco-1`, or mainnet.
//! The API never logs keys, seeds, or `.env` values.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::error::{IctError, Result};

/// Operator script shipped with this crate (same pattern as `LOCAL_KMS_SCRIPT`).
pub const LOCAL_ENV_SCRIPT: &str = include_str!("../../../scripts/sezs_session_env.sh");

/// Subcommands the operator script accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItlSessionCommand {
    Up,
    Health,
    Seed,
    Down,
}

impl ItlSessionCommand {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Health => "health",
            Self::Seed => "seed",
            Self::Down => "down",
        }
    }
}

impl std::str::FromStr for ItlSessionCommand {
    type Err = IctError;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "up" => Ok(Self::Up),
            "health" | "status" => Ok(Self::Health),
            "seed" => Ok(Self::Seed),
            "down" => Ok(Self::Down),
            other => Err(IctError::Config(format!(
                "unknown itl session command {other} (use up|health|seed|down)"
            ))),
        }
    }
}

/// Hosts that must never appear in a session endpoint.
const REFUSED_HOST_FRAGMENTS: &[&str] = &[
    "rotko",
    "relay.zafu.pro",
    "penumbra.zone",
    "penumbra-1",
    "morocco-1",
    "zcash.rotko",
];

/// Refuse a public or production URL. Loopback is required for session use.
pub fn refuse_public_url(raw: &str) -> Result<()> {
    let lower = raw.to_ascii_lowercase();
    for frag in REFUSED_HOST_FRAGMENTS {
        if lower.contains(frag) {
            return Err(IctError::Config(format!(
                "refusing public endpoint ({frag})"
            )));
        }
    }
    Ok(())
}

/// True when `host` is a loopback name.
pub fn is_loopback_host(host: &str) -> bool {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    matches!(h.as_str(), "127.0.0.1" | "localhost" | "::1" | "::ffff:127.0.0.1")
        || h.ends_with(".localhost")
}

/// Locate the operator script next to the checked-out repo (preferred) or
/// write `LOCAL_ENV_SCRIPT` to `root` when running from a crate-only context.
pub fn resolve_script(root_hint: Option<&Path>) -> Result<PathBuf> {
    let candidates = [
        root_hint.map(|p| p.join("scripts/sezs_session_env.sh")),
        option_env!("CARGO_MANIFEST_DIR")
            .map(PathBuf::from)
            .map(|p| p.join("../scripts/sezs_session_env.sh")),
    ];
    for c in candidates.into_iter().flatten() {
        if c.is_file() {
            return Ok(c);
        }
    }
    Err(IctError::Config(
        "sezs_session_env.sh not found (run from the ict-rs checkout)".into(),
    ))
}

/// Run the operator script. Stdout/stderr are inherited; the script itself
/// refuses to print key material.
pub fn run_script(cmd: ItlSessionCommand, session_root: Option<&Path>) -> Result<Output> {
    let script = resolve_script(session_root.and_then(|p| p.parent()))
        .or_else(|_| resolve_script(None))?;
    let mut command = Command::new("bash");
    command.arg(&script).arg(cmd.as_str());
    if let Some(root) = session_root {
        command.env("ITL_SESSION_ROOT", root);
    }
    let output = command
        .output()
        .map_err(|e| IctError::Runtime(anyhow::anyhow!("spawn sezs_session_env.sh: {e}")))?;
    Ok(output)
}

/// Convenience: require a successful script run.
pub fn run_script_ok(cmd: ItlSessionCommand, session_root: Option<&Path>) -> Result<()> {
    let output = run_script(cmd, session_root)?;
    if output.status.success() {
        return Ok(());
    }
    Err(IctError::Runtime(anyhow::anyhow!(
        "sezs_session_env.sh {} exited {}",
        cmd.as_str(),
        output.status
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_public_relays() {
        assert!(refuse_public_url("https://relay.zafu.pro").is_err());
        assert!(refuse_public_url("https://zcash.rotko.net").is_err());
        assert!(refuse_public_url("https://penumbra.zone").is_err());
        assert!(refuse_public_url("http://127.0.0.1:3055").is_ok());
        assert!(refuse_public_url("http://127.0.0.1:26657").is_ok());
    }

    #[test]
    fn loopback_hosts() {
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("localhost"));
        assert!(!is_loopback_host("relay.zafu.pro"));
    }

    #[test]
    fn command_parse() {
        assert_eq!(
            "health".parse::<ItlSessionCommand>().unwrap(),
            ItlSessionCommand::Health
        );
        assert!("nope".parse::<ItlSessionCommand>().is_err());
    }
}
