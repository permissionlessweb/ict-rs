//! cw-orch deploy of `cw-oracle-registry` and the dex-quote fixture on one local chain.
//!
//! The registry emits `Ibc2Msg::SendPacket` to port `dex-quote`. This tree's
//! Hermes path relays ICS-20 channels, not an IBC v2 payload onto a second
//! wasm port, so this example stops when the send is included. The ack that
//! files `p/q` is `cw-dex-quote-fixture`'s round-trip test:
//!
//! ```sh
//! cargo test -p cw-dex-quote-fixture --lib -- round_trip_files_posted_mid
//! ```
//!
//! Wasm (release, after wasm-opt if the node rejects the guest):
//!
//! - `artifacts/cw_oracle_registry.wasm`
//! - `artifacts/cw_dex_quote_fixture.wasm`
//!
//! ```sh
//! cargo run -p ict-rs-cw-orch --example dex_quote --features docker
//! ```

use std::cell::RefCell;
use std::path::PathBuf;

use cw_orch::environment::TxHandler;
use cw_orch::prelude::*;
use cw_orch_daemon::DaemonBuilder;
use ict_rs::prelude::*;
use ict_rs::testing::{setup_chain, TestEnv};
use ict_rs_cw_orch::daemon_builder_from_chain;
use serde_json::{json, Value};

fn wasm(name: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // Package dir is crates/ict-rs/ict-rs-cw-orch.
    for _ in 0..6 {
        let artifacts = root.join("artifacts").join(name);
        if artifacts.is_file() {
            return Ok(artifacts);
        }
        let release = root
            .join("crates/terp-rs/target/wasm32-unknown-unknown/release")
            .join(name);
        if release.is_file() {
            return Ok(release);
        }
        if !root.pop() {
            break;
        }
    }
    Err(format!("missing {name}. Build the guest or set artifacts/{name}.").into())
}

thread_local! {
    static NEXT_WASM: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

struct Guest;

impl Uploadable for Guest {
    fn wasm(_chain: &ChainInfoOwned) -> WasmPath {
        let path = NEXT_WASM
            .with(|slot| slot.borrow().clone())
            .expect("wasm path");
        WasmPath::new(path).expect("wasm path")
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var("ICT_MOCK").ok().as_deref() == Some("1") {
        return Err("dex_quote uses the terp-core image. Unset ICT_MOCK.".into());
    }
    let registry_wasm = wasm("cw_oracle_registry.wasm")?;
    let fixture_wasm = wasm("cw_dex_quote_fixture.wasm")?;
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(run(registry_wasm, fixture_wasm))
}

async fn run(
    registry_wasm: PathBuf,
    fixture_wasm: PathBuf,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut tc = setup_chain("dex-quote", TestEnv::terp_config()).await?;
    let result = session(&tc.chain, &registry_wasm, &fixture_wasm).await;
    if let Err(e) = tc.cleanup().await {
        eprintln!("cleanup: {e}");
    }
    result
}

async fn session(
    chain: &ict_rs::chain::cosmos::CosmosChain,
    registry_wasm: &std::path::Path,
    fixture_wasm: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let client_id = chain.create_ibc_v2_tendermint_path("validator").await?;
    println!("source client {client_id}");

    let phrase = generate_mnemonic();
    chain.recover_key("orch", &phrase).await?;
    let shown = chain
        .chain_exec(&["keys", "show", "orch", "-a", "--keyring-backend", "test"])
        .await?;
    let orch = shown.stdout_str().trim().to_string();
    if orch.is_empty() {
        return Err("orch key has no address".into());
    }
    let send = chain
        .chain_exec(&[
            "tx",
            "bank",
            "send",
            "validator",
            &orch,
            "5000000uterp",
            "--keyring-backend",
            "test",
            "--gas",
            "auto",
            "--gas-adjustment",
            "1.4",
            "--gas-prices",
            "0uterp",
            "-y",
            "--output",
            "json",
        ])
        .await?;
    if send.exit_code != 0 {
        return Err(format!("fund orch: {}", send.stderr_str()).into());
    }

    let builder = daemon_builder_from_chain(chain, Some(&phrase))?;
    let registry_wasm = registry_wasm.to_path_buf();
    let fixture_wasm = fixture_wasm.to_path_buf();
    let client_id = client_id.clone();
    let orch_addr = orch.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        drive(builder, registry_wasm, fixture_wasm, client_id, orch_addr)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    println!("{outcome}");
    Ok(())
}

fn drive(
    mut builder: DaemonBuilder,
    registry_wasm: PathBuf,
    fixture_wasm: PathBuf,
    client_id: String,
    orch: String,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    builder.is_test(true);
    let daemon = builder.build().map_err(|e| e.to_string())?;
    let registry_id = upload(&daemon, &registry_wasm)?;
    let fixture_id = upload(&daemon, &fixture_wasm)?;
    let admin = Addr::unchecked(orch);
    let registry = daemon
        .instantiate(
            registry_id,
            &json!({
                "admin": admin.to_string(),
                "open_submit": false,
                "bounty": null,
                "note": null
            }),
            Some("oracle-registry"),
            Some(&admin),
            &[],
        )
        .map_err(|e| e.to_string())?;
    let registry_addr = registry
        .instantiated_contract_address()
        .map_err(|e| e.to_string())?;
    let ack = json!({
        "position_id": "pos-9",
        "pair": {"asset_1": "penumbra", "asset_2": "usdc"},
        "reserves": {"r1": "1000", "r2": "4000"},
        "p": "1",
        "q": "4"
    });
    daemon
        .instantiate(
            fixture_id,
            &json!({ "ack": ack }),
            Some("dex-quote-fixture"),
            Some(&admin),
            &[],
        )
        .map_err(|e| e.to_string())?;
    daemon
        .execute(
            &json!({ "register_ibc_v2": { "source_client": client_id } }),
            &[],
            &registry_addr,
        )
        .map_err(|e| e.to_string())?;
    daemon
        .execute(
            &json!({
                "request_quote": {
                    "market_id": "PEN/USD",
                    "pair": {"asset_1": "penumbra", "asset_2": "usdc"},
                    "position_id": ""
                }
            }),
            &[],
            &registry_addr,
        )
        .map_err(|e| e.to_string())?;
    let cfg: Value = daemon
        .query(&json!({"config": {}}), &registry_addr)
        .map_err(|e| e.to_string())?;
    if cfg["ibc2_dest_port"].as_str() != Some("dex-quote") {
        return Err(format!("registry did not store dex-quote: {cfg}").into());
    }
    Ok(format!(
        "request_quote included on {registry_addr}. dest_port is dex-quote. No v2 relay delivered an ack, so Latest stays empty until a counterparty answers. Posted mid 0.25 is the fixture round-trip."
    ))
}

fn upload(
    daemon: &cw_orch_daemon::Daemon,
    path: &std::path::Path,
) -> Result<u64, Box<dyn std::error::Error + Send + Sync>> {
    NEXT_WASM.with(|slot| *slot.borrow_mut() = Some(path.to_path_buf()));
    let tx = TxHandler::upload(daemon, &Guest).map_err(|e| e.to_string())?;
    tx.uploaded_code_id().map_err(|e| e.to_string().into())
}
