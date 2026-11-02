//! zcinti drill on the SpawnedTerp chain `240u-1`.
//!
//! One chain owns the genesis validator and the extra node. If
//! `ict-cw-orch-spawn-240u-1-val-0` is already running, this joins it.
//! It does not boot a second chain and it does not use `morocco-1`.
//!
//! The extra node sets `priv_validator_laddr` and deletes
//! `priv_validator_key.json` before `terpd` starts again. CometBFT then waits
//! for the Zigner phone. The consensus private key is created on that phone.
//! This workflow does not mount a key file into a container and it does not
//! mount `~/.kms-terp`. The host zcinti console dials the extra node after
//! the phone is paired, the same way `/tmp/tsh-v65` already signs.
//!
//! # Env
//!
//! | Variable | Default | Meaning |
//! | --- | --- | --- |
//! | `ZCINTI_IMAGE` | `kms:zcinti` | Local image tag only. The image is not the key holder. Not pushed. |
//! | `ZCINTI_CHAIN_ID` | `240u-1` | Any other chain id is refused. |
//! | `ZCINTI_PUBKEY` | required | Public key shown by Zigner. Not a file path. |
//! | `ZCINTI_PRIVVAL_PORT` | `26659` | Port the extra node listens on. |
//! | `TERP_IMAGE_VERSION` | required by ict-rs | Tag of the terpd image. |
//!
//! # Command
//!
//! ```sh
//! docker build -t kms:zcinti crates/kms
//! # Generate the key in Zigner. Copy only the public key it shows.
//! ZCINTI_PUBKEY='<phone public key>' TERP_IMAGE_VERSION=v6.3.0 cargo run -p ict-rs --example zcinti_drill
//! ```
//!
//! `create_val --spawn` broadcasts `MsgCreateValidator` on this same chain.
//! It uses the phone's public key. It does not read a private key.

use std::sync::Arc;

use crate::error::{IctError, Result};

pub const SPAWN_TEST_NAME: &str = "cw-orch-spawn";
pub const DEFAULT_CHAIN_ID: &str = "240u-1";
pub const DEFAULT_IMAGE: &str = "kms:zcinti";
pub const DEFAULT_PRIVVAL_PORT: u16 = 26659;
const NODE_HOME_PREFIX: &str = "/var/cosmos-chain";

/// Settings for one local zcinti drill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZcintiDrillConfig {
    pub chain_id: String,
    pub kms_image: String,
    /// Public key displayed by Zigner. This is not a file path.
    pub consensus_pubkey: String,
    pub privval_port: u16,
}

impl ZcintiDrillConfig {
    pub fn from_env() -> std::result::Result<Self, String> {
        let chain_id = locked_chain_id(std::env::var("ZCINTI_CHAIN_ID").ok().as_deref())?;
        let kms_image = locked_image(std::env::var("ZCINTI_IMAGE").ok().as_deref())?;
        let consensus_pubkey = locked_pubkey(std::env::var("ZCINTI_PUBKEY").ok().as_deref())?;
        let privval_port = match std::env::var("ZCINTI_PRIVVAL_PORT") {
            Ok(raw) => raw
                .parse()
                .map_err(|_| format!("ZCINTI_PRIVVAL_PORT {raw} is not a port"))?,
            Err(_) => DEFAULT_PRIVVAL_PORT,
        };
        Ok(Self {
            chain_id,
            kms_image,
            consensus_pubkey,
            privval_port,
        })
    }
}

pub fn network_name() -> String {
    format!("ict-{SPAWN_TEST_NAME}-{DEFAULT_CHAIN_ID}")
}

pub fn validator_container() -> String {
    format!("ict-{SPAWN_TEST_NAME}-{DEFAULT_CHAIN_ID}-val-0")
}

pub fn extra_container() -> String {
    format!("ict-{SPAWN_TEST_NAME}-{DEFAULT_CHAIN_ID}-fn-0")
}

pub fn extra_hostname() -> String {
    format!("{DEFAULT_CHAIN_ID}-fn-0")
}

pub fn validator_hostname() -> String {
    format!("{DEFAULT_CHAIN_ID}-val-0")
}

pub fn node_home() -> String {
    format!("{NODE_HOME_PREFIX}/{DEFAULT_CHAIN_ID}")
}

/// True when the SpawnedTerp genesis container is running.
pub fn validator_container_running() -> std::result::Result<bool, String> {
    let output = std::process::Command::new("docker")
        .args([
            "inspect",
            "-f",
            "{{.State.Running}}",
            &validator_container(),
        ])
        .output()
        .map_err(|err| format!("zcinti inspect refused: {err}"))?;
    if !output.status.success() {
        return Ok(false);
    }
    Ok(output.stdout.starts_with(b"true"))
}

pub fn locked_chain_id(raw: Option<&str>) -> std::result::Result<String, String> {
    let chain_id = raw.map(str::trim).filter(|value| !value.is_empty()).unwrap_or(DEFAULT_CHAIN_ID);
    refuse_chain_id(chain_id)?;
    Ok(chain_id.to_string())
}

pub fn refuse_chain_id(chain_id: &str) -> std::result::Result<(), String> {
    if chain_id != DEFAULT_CHAIN_ID {
        return Err(format!("zcinti chain is {DEFAULT_CHAIN_ID}; refused {chain_id}"));
    }
    Ok(())
}

pub fn locked_image(raw: Option<&str>) -> std::result::Result<String, String> {
    let image = raw.map(str::trim).filter(|value| !value.is_empty()).unwrap_or(DEFAULT_IMAGE);
    if image != DEFAULT_IMAGE || image.contains("registry.terp.network") {
        return Err(format!("zcinti image is {DEFAULT_IMAGE}"));
    }
    Ok(image.to_string())
}

/// The phone's public key. A file path is refused. The private key stays on Zigner.
pub fn locked_pubkey(raw: Option<&str>) -> std::result::Result<String, String> {
    let value = raw
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or("zcinti pubkey comes from the Zigner phone. Set ZCINTI_PUBKEY.")?;
    if value.contains('/') || value.contains('\\') || value.contains(".kms") || value.contains("priv_validator") {
        return Err("zcinti pubkey is the phone's public key, not a key file".into());
    }
    Ok(value.to_string())
}

/// Shell run inside the extra node. It restarts `terpd` without a consensus key file.
pub fn arm_signer_shell(bin: &str, home: &str, port: u16) -> String {
    format!(
        "set -e\npkill -f '{bin} start' || true\nsleep 1\ncfg={home}/config/config.toml\nif grep -q '^priv_validator_laddr' \"$cfg\"; then sed -i 's|^priv_validator_laddr = .*|priv_validator_laddr = \"tcp://0.0.0.0:{port}\"|' \"$cfg\"; else printf '\\npriv_validator_laddr = \"tcp://0.0.0.0:{port}\"\\n' >> \"$cfg\"; fi\nrm -f {home}/config/priv_validator_key.json\n{bin} start --home {home} > {home}/chain.log 2>&1 &\n"
    )
}

/// Point the extra node at the genesis validator. Does not print or read a key file.
pub fn configure_extra_shell(home: &str, peer: &str, gas_prices: &str) -> String {
    format!(
        "set -e\ncfg={home}/config/config.toml\napp={home}/config/app.toml\nsed -i 's|^persistent_peers = .*|persistent_peers = \"{peer}\"|' \"$cfg\"\nsed -i 's#laddr = \"tcp://127.0.0.1:26657\"#laddr = \"tcp://0.0.0.0:26657\"#' \"$cfg\"\nsed -i 's|^minimum-gas-prices = .*|minimum-gas-prices = \"{gas_prices}\"|' \"$app\"\n"
    )
}

/// A running drill. The extra node waits on chain `240u-1` for the Zigner phone.
pub struct ZcintiDrill {
    pub chain_id: String,
    pub validator_host: String,
    /// Host address the paired zcinti console dials. The container holds no key.
    pub privval_dial: String,
    pub consensus_pubkey: String,
    #[cfg(all(feature = "docker", feature = "testing"))]
    cleanup: Option<DrillCleanup>,
}

#[cfg(all(feature = "docker", feature = "testing"))]
struct DrillCleanup {
    keep: bool,
    started_here: bool,
    chain: crate::chain::cosmos::CosmosChain,
    extra_id: crate::runtime::ContainerId,
    runtime: Arc<dyn crate::runtime::RuntimeBackend>,
}

#[cfg(all(feature = "docker", feature = "testing"))]
pub async fn spawn_drill() -> Result<ZcintiDrill> {
    use base64::Engine;
    use crate::chain::{Chain, TestContext};
    use crate::node::ChainNode;
    use crate::runtime::{ContainerId, IctRuntime, PortBinding};
    use crate::testing::env::TestEnv;

    let cfg = ZcintiDrillConfig::from_env().map_err(|err| chain_err(DEFAULT_CHAIN_ID, err))?;
    let consensus_pubkey = cfg.consensus_pubkey.clone();
    let running = validator_container_running().map_err(|err| chain_err(&cfg.chain_id, err))?;
    let runtime = IctRuntime::Docker(crate::runtime::DockerConfig::default())
        .into_backend()
        .await?;
    let mut chain_config = TestEnv::terp_config();
    chain_config.chain_id = cfg.chain_id.clone();
    let image = chain_config
        .images
        .first()
        .cloned()
        .ok_or_else(|| chain_err(&cfg.chain_id, "no terpd image configured"))?;
    let bin = chain_config.bin.clone();
    let gas_prices = chain_config.gas_prices.clone();
    let genesis_style = chain_config.genesis_style;
    let gas_adjustment = chain_config.gas_adjustment;
    let mut chain = crate::chain::cosmos::CosmosChain::new(chain_config, 1, 0, runtime.clone());
    let started_here = if running {
        let adopted = chain
            .adopt_running_validator(SPAWN_TEST_NAME, &network_name())
            .await?;
        if !adopted {
            return Err(chain_err(
                &cfg.chain_id,
                "240u-1 is running but has no published grpc port",
            ));
        }
        false
    } else {
        chain
            .initialize(&TestContext {
                test_name: SPAWN_TEST_NAME.into(),
                network_id: String::new(),
            })
            .await?;
        chain.start(&[]).await?;
        true
    };

    runtime.pull_image(&image).await?;
    let home = node_home();
    let mut extra = ChainNode::new(
        0,
        false,
        &cfg.chain_id,
        &bin,
        image,
        SPAWN_TEST_NAME,
        &network_name(),
        runtime.clone(),
        None,
        genesis_style,
        &gas_prices,
        gas_adjustment,
    );
    extra.additional_ports.push(PortBinding {
        host_port: 0,
        container_port: cfg.privval_port,
        protocol: "tcp".into(),
    });
    extra.create_container().await?;
    extra.start_container().await?;
    let init = extra.init_home(&extra_hostname()).await?;
    ensure_exec(&cfg.chain_id, init, "extra node init")?;

    let validator = ContainerId(validator_container());
    let genesis_path = format!("{home}/config/genesis.json");
    let genesis = runtime
        .exec_in_container(&validator, &["cat", &genesis_path], &[])
        .await?;
    ensure_exec(&cfg.chain_id, genesis.clone(), "read genesis")?;
    if genesis.stdout.is_empty() {
        return Err(chain_err(&cfg.chain_id, "genesis from the running validator was empty"));
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(&genesis.stdout);
    let write_genesis = extra
        .exec_raw(
            &[
                "sh",
                "-c",
                &format!("echo '{encoded}' | base64 -d > {genesis_path}"),
            ],
            &[],
        )
        .await?;
    ensure_exec(&cfg.chain_id, write_genesis, "write genesis")?;

    let node_id = runtime
        .exec_in_container(
            &validator,
            &[
                &bin,
                "comet",
                "show-node-id",
                "--home",
                &home,
            ],
            &[],
        )
        .await?;
    ensure_exec(&cfg.chain_id, node_id.clone(), "validator node id")?;
    let node_id_text = node_id.stdout_str();
    let node_id = node_id_text.trim();
    if node_id.is_empty() || node_id.contains([' ', '\'', '"']) {
        return Err(chain_err(&cfg.chain_id, "validator node id was empty"));
    }
    let peer = format!("{node_id}@{}:26656", validator_hostname());
    let configured = extra
        .exec_raw(
            &[
                "sh",
                "-c",
                &configure_extra_shell(&home, &peer, &gas_prices),
            ],
            &[],
        )
        .await?;
    ensure_exec(&cfg.chain_id, configured, "configure extra node")?;
    let armed = extra
        .exec_raw(
            &[
                "sh",
                "-c",
                &arm_signer_shell(&bin, &home, cfg.privval_port),
            ],
            &[],
        )
        .await?;
    ensure_exec(&cfg.chain_id, armed, "arm remote signer")?;

    let validator_host = extra.hostname.clone();
    let extra_id = extra
        .container_id
        .clone()
        .ok_or_else(|| chain_err(&cfg.chain_id, "extra node has no container"))?;
    let host_port = runtime
        .get_host_port(&extra_id, cfg.privval_port, "tcp")
        .await?
        .ok_or_else(|| chain_err(&cfg.chain_id, "privval listener was not published"))?;
    let privval_dial = format!("tcp://127.0.0.1:{host_port}");
    Ok(ZcintiDrill {
        chain_id: cfg.chain_id,
        validator_host,
        privval_dial,
        consensus_pubkey,
        cleanup: Some(DrillCleanup {
            keep: TestEnv::keep_containers(),
            started_here,
            chain,
            extra_id,
            runtime,
        }),
    })
}

fn chain_err(chain_id: &str, err: impl std::fmt::Display) -> IctError {
    IctError::Chain {
        chain_id: chain_id.into(),
        source: anyhow::anyhow!("{err}"),
    }
}

#[cfg(all(feature = "docker", feature = "testing"))]
fn ensure_exec(chain_id: &str, output: crate::tx::ExecOutput, what: &str) -> Result<()> {
    if output.exit_code != 0 {
        return Err(chain_err(
            chain_id,
            format!("{what}: {}", output.stderr_str()),
        ));
    }
    Ok(())
}

#[cfg(all(feature = "docker", feature = "testing"))]
impl Drop for ZcintiDrill {
    fn drop(&mut self) {
        use crate::chain::Chain;
        let Some(mut cleanup) = self.cleanup.take() else {
            return;
        };
        if cleanup.keep {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            std::thread::spawn(move || {
                handle.block_on(async {
                    let _ = cleanup.runtime.stop_container(&cleanup.extra_id).await;
                    let _ = cleanup.runtime.remove_container(&cleanup.extra_id).await;
                    if cleanup.started_here {
                        if let Err(err) = cleanup.chain.stop().await {
                            eprintln!("[zcinti] chain cleanup failed: {err}");
                        }
                    }
                });
            })
            .join()
            .ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drill_is_locked_to_the_spawned_chain_and_local_image() {
        assert_eq!(locked_chain_id(None).unwrap(), "240u-1");
        assert_eq!(locked_chain_id(Some("240u-1")).unwrap(), "240u-1");
        assert!(locked_chain_id(Some("morocco-1")).is_err());
        assert!(locked_chain_id(Some("zcinti-drill")).is_err());
        assert!(locked_chain_id(Some("")).unwrap() == "240u-1");
        assert_eq!(locked_image(None).unwrap(), "kms:zcinti");
        assert!(locked_image(Some("registry.terp.network/kms:zcinti")).is_err());
        assert!(locked_image(Some("kms:other")).is_err());
        assert!(locked_pubkey(None).is_err());
        assert!(locked_pubkey(Some("/tmp/zcinti-val/priv_validator_key.json")).is_err());
        assert!(locked_pubkey(Some("/Users/a/.kms-terp/priv_validator_key.json")).is_err());
        assert_eq!(locked_pubkey(Some("phone-public-key")).unwrap(), "phone-public-key");
        assert_eq!(validator_container(), "ict-cw-orch-spawn-240u-1-val-0");
        assert_eq!(extra_container(), "ict-cw-orch-spawn-240u-1-fn-0");
        assert_eq!(network_name(), "ict-cw-orch-spawn-240u-1");
        assert_eq!(extra_hostname(), "240u-1-fn-0");
    }

    #[test]
    fn the_drill_does_not_accept_a_mounted_key_file() {
        assert!(locked_pubkey(Some("priv_validator_key.json")).is_err());
        let script = arm_signer_shell("terpd", "/var/cosmos-chain/240u-1", 26659);
        assert!(!script.contains("backend: file"));
        assert!(!script.contains("key_file"));
    }

    #[test]
    fn the_arm_script_drops_the_key_and_the_join_script_does_not_read_one() {
        let script = arm_signer_shell("terpd", "/var/cosmos-chain/240u-1", 26659);
        assert!(script.contains("rm -f /var/cosmos-chain/240u-1/config/priv_validator_key.json"));
        assert!(script.contains("priv_validator_laddr = \"tcp://0.0.0.0:26659\""));
        assert!(script.contains("terpd start --home /var/cosmos-chain/240u-1"));
        assert!(!script.contains("cat "));
        let join = configure_extra_shell(
            "/var/cosmos-chain/240u-1",
            "ABCDEF@240u-1-val-0:26656",
            "0.025uterp",
        );
        assert!(join.contains("persistent_peers = \"ABCDEF@240u-1-val-0:26656\""));
        assert!(!join.contains("priv_validator_key"));
        assert!(!join.contains("cat "));
    }
}
