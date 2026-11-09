//! One cw-orch suite for the host-hash WAT contract.
//!
//! Spawns a local wasmvm node, or attaches when `TERP_GRPC` is set.
//! Each execute is one algorithm and one call shape. Gas is the tx `gas_used`.
//!
//! ```sh
//! cargo run -p ict-rs-cw-orch --example hash_bench --features docker
//! TERP_GRPC=http://127.0.0.1:9090 CHAIN_ID=test-1 HASH_BENCH_MNEMONIC="..." \
//!   cargo run -p ict-rs-cw-orch --example hash_bench --features docker
//! ```
//!
//! `HASH_BENCH_FULL=1` adds the 64 KiB message and the 64-wide batch.
//! `TERP_MAINNET=1` is required before `CHAIN_ID=morocco-1`.

use cw_orch::daemon::CosmTxResponse;
use cw_orch::prelude::*;
use cw_orch_core::contract::interface_traits::Uploadable;
use cw_orch_core::contract::WasmPath;
use cw_orch_core::environment::{ChainInfoOwned, ChainKind, IndexResponse, NetworkInfoOwned};
use ict_rs::cosmos::interchain::wait_for_blocks;
use ict_rs::prelude::*;
use ict_rs_cw_orch::daemon_builder_from_chain;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

const LAB_MNEMONIC: &str =
    "notice oak worry limit wrap speak medal online prefer cluster roof addict wrist behave treat actual wasp year salad speed social layer crew genius";

static WASM_FILE: OnceLock<PathBuf> = OnceLock::new();

struct HashBenchContract;

impl Uploadable for HashBenchContract {
    fn wasm(_chain: &ChainInfoOwned) -> WasmPath {
        WasmPath::new(WASM_FILE.get().expect("wasm written")).expect("wasm path")
    }
}

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    algo: u32,
    method: u32,
    n: u32,
}

fn cases() -> Vec<Case> {
    let mut out = vec![
        Case {
            name: "blake3 one 64",
            algo: 2,
            method: 1,
            n: 64,
        },
        Case {
            name: "blake3 one 1024",
            algo: 2,
            method: 1,
            n: 1024,
        },
        Case {
            name: "blake3 batch64 x8",
            algo: 2,
            method: 2,
            n: 8,
        },
        Case {
            name: "blake3 pieces x8",
            algo: 2,
            method: 3,
            n: 8,
        },
        Case {
            name: "blake3 mixed",
            algo: 2,
            method: 4,
            n: 0,
        },
        Case {
            name: "blake2 one 1024",
            algo: 1,
            method: 1,
            n: 1024,
        },
        Case {
            name: "pallas one 1",
            algo: 3,
            method: 1,
            n: 1,
        },
        Case {
            name: "pallas one 6",
            algo: 3,
            method: 1,
            n: 6,
        },
        Case {
            name: "pallas batch x4",
            algo: 3,
            method: 2,
            n: 4,
        },
        Case {
            name: "poseidon377 one 1",
            algo: 5,
            method: 1,
            n: 1,
        },
        Case {
            name: "poseidon377 pieces x4",
            algo: 5,
            method: 3,
            n: 4,
        },
    ];
    if std::env::var("HASH_BENCH_FULL").ok().as_deref() == Some("1") {
        out.extend([
            Case {
                name: "blake3 one 65536",
                algo: 2,
                method: 1,
                n: 65536,
            },
            Case {
                name: "blake3 batch64 x64",
                algo: 2,
                method: 2,
                n: 64,
            },
            Case {
                name: "blake2 mixed",
                algo: 1,
                method: 4,
                n: 0,
            },
            Case {
                name: "vesta one 6",
                algo: 4,
                method: 1,
                n: 6,
            },
            Case {
                name: "poseidon377 mixed",
                algo: 5,
                method: 4,
                n: 0,
            },
        ]);
    }
    out
}

fn write_wasm() -> PathBuf {
    let wat_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../cosmwasm/packages/vm/testdata/hash_bench/hash_bench_contract.wat");
    let src = std::fs::read_to_string(&wat_path)
        .unwrap_or_else(|err| panic!("read {}: {err}", wat_path.display()));
    let wasm = wat::parse_str(&src).expect("parse hash_bench_contract.wat");
    let out = std::env::temp_dir().join("hash_bench_contract.wasm");
    std::fs::write(&out, &wasm).expect("write wasm");
    out
}

fn mainnet_requested() -> bool {
    std::env::var("TERP_MAINNET").ok().as_deref() == Some("1")
}

fn chain_info_existing() -> ChainInfoOwned {
    let chain_id = std::env::var("CHAIN_ID").unwrap_or_else(|_| "test-1".into());
    if chain_id == "morocco-1" && !mainnet_requested() {
        panic!("hash_bench refuses morocco-1 unless TERP_MAINNET=1");
    }
    let grpc = std::env::var("TERP_GRPC").unwrap_or_else(|_| "http://127.0.0.1:9090".into());
    ChainInfoOwned {
        chain_id: chain_id.clone(),
        gas_denom: std::env::var("GAS_DENOM").unwrap_or_else(|_| "uterp".into()),
        gas_price: 0.025,
        grpc_urls: vec![grpc],
        rpc_urls: vec![],
        lcd_url: None,
        fcd_url: None,
        network_info: NetworkInfoOwned {
            chain_name: "terp".into(),
            pub_address_prefix: "terp".into(),
            coin_type: 118,
        },
        kind: if chain_id == "morocco-1" {
            ChainKind::Mainnet
        } else {
            ChainKind::Local
        },
    }
}

fn row(tx: &CosmTxResponse, case: &Case) -> Value {
    let digest = tx
        .events
        .iter()
        .flat_map(|ev| ev.attributes.iter())
        .find(|a| a.key == "digest")
        .map(|a| a.value.clone())
        .unwrap_or_default();
    json!({
        "case": case.name,
        "algo": case.algo,
        "method": case.method,
        "n": case.n,
        "gas_used": tx.gas_used,
        "gas_wanted": tx.gas_wanted,
        "code": tx.code,
        "digest": digest,
        "txhash": tx.txhash,
    })
}

fn run_suite(daemon: &Daemon) -> Result<Value, String> {
    let stored = daemon
        .upload(&HashBenchContract)
        .map_err(|err| format!("store: {err}"))?;
    if stored.code != 0 {
        return Err(format!("store code {}: {}", stored.code, stored.raw_log));
    }
    let code_id = stored
        .uploaded_code_id()
        .map_err(|err| format!("code id: {err}"))?;
    let init = daemon
        .instantiate(code_id, &json!({}), Some("hash-bench"), None, &[])
        .map_err(|err| format!("instantiate: {err}"))?;
    if init.code != 0 {
        return Err(format!("instantiate code {}: {}", init.code, init.raw_log));
    }
    let addr = init
        .instantiated_contract_address()
        .map_err(|err| format!("address: {err}"))?;
    let mut rows = Vec::new();
    rows.push(json!({
        "case": "store",
        "gas_used": stored.gas_used,
        "code_id": code_id,
    }));
    rows.push(json!({
        "case": "instantiate",
        "gas_used": init.gas_used,
        "address": addr.to_string(),
    }));
    for case in cases() {
        let msg = json!({"a": case.algo, "m": case.method, "n": case.n});
        let tx = daemon
            .execute(&msg, &[], &addr)
            .map_err(|err| format!("{}: {err}", case.name))?;
        if tx.code != 0 {
            return Err(format!("{} code {}: {}", case.name, tx.code, tx.raw_log));
        }
        let line = row(&tx, &case);
        println!(
            "HASH_BENCH {name} gas_used={gas} digest={digest}",
            name = case.name,
            gas = tx.gas_used,
            digest = line["digest"].as_str().unwrap_or("")
        );
        rows.push(line);
    }
    Ok(json!({
        "ok": true,
        "engine": "cw-orch",
        "rows": rows,
    }))
}

fn attach() -> Result<Value, String> {
    let mnemonic = std::env::var("HASH_BENCH_MNEMONIC")
        .map_err(|_| "HASH_BENCH_MNEMONIC is required when TERP_GRPC is set".to_string())?;
    let mut builder = DaemonBuilder::new(chain_info_existing());
    builder.mnemonic(mnemonic);
    let daemon = builder.build().map_err(|err| format!("daemon: {err}"))?;
    run_suite(&daemon)
}

async fn spawn_local() -> Result<Value, Box<dyn std::error::Error>> {
    let rt = Arc::new(DockerBackend::new(Default::default()).await?);
    let mut cfg = terp_chain_config();
    cfg.chain_id = "hash-bench-1".into();
    cfg.name = "hash-bench".into();
    cfg.genesis_style = GenesisStyle::Legacy;
    cfg.additional_start_args = vec!["--wasm.skip_wasmvm_version_check".into()];
    cfg.faucet = Some(FaucetConfig {
        key_name: "deployer".into(),
        port: 4500,
        start_cmd: vec![],
        env: vec![],
        mnemonic: Some(LAB_MNEMONIC.into()),
        coins: Some("100000000000uterp".into()),
    });
    let _ = std::process::Command::new("docker")
        .args(["rm", "-f", "ict-hash-bench-hash-bench-1-val-0"])
        .status();
    let mut chain = CosmosChain::new(cfg, 1, 0, rt);
    let ctx = TestContext {
        test_name: "hash-bench".into(),
        network_id: "ict-hash-bench".into(),
    };
    chain.initialize(&ctx).await?;
    chain.start(&[]).await?;
    wait_for_blocks(&chain, 2).await?;
    let builder = daemon_builder_from_chain(&chain, Some(LAB_MNEMONIC))?;
    let report = std::thread::spawn(move || -> Result<Value, String> {
        let daemon = builder.build().map_err(|err| format!("daemon: {err}"))?;
        run_suite(&daemon)
    })
    .join()
    .map_err(|_| "cw-orch thread panicked")??;
    let _ = chain.stop().await;
    Ok(report)
}

fn prepare_wasm() {
    let path = write_wasm();
    if !Path::new(&path).is_file() {
        panic!("wasm was not written");
    }
    let _ = WASM_FILE.set(path);
}

#[tokio::main]
async fn main() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    prepare_wasm();
    let attached = std::env::var("TERP_GRPC")
        .ok()
        .filter(|s| !s.is_empty())
        .is_some();
    let result = if attached {
        attach().map_err(|err| err.into())
    } else {
        spawn_local().await
    };
    match result {
        Ok(v) => {
            println!("{v}");
            if v.get("ok") != Some(&Value::Bool(true)) {
                std::process::exit(2);
            }
        }
        Err(err) => {
            eprintln!("{err}");
            println!("{}", json!({"ok": false, "error": err.to_string()}));
            std::process::exit(2);
        }
    }
}
