//! Join the extra node to the SpawnedTerp chain `240u-1`.
//!
//! See `ict_rs::chain::zcinti`. The consensus key is created on the Zigner
//! phone. This example does not mount a key file. `/tmp/tsh-v65` is not touched.

#[tokio::main]
async fn main() {
    let drill = ict_rs::chain::zcinti::spawn_drill()
        .await
        .expect("zcinti drill");
    println!("chain {}", drill.chain_id);
    println!("extra node {}", drill.validator_host);
    println!("host zcinti console dials {}", drill.privval_dial);
    println!("consensus pubkey {}", drill.consensus_pubkey);
    println!("local image tag kms:zcinti");
    println!("leave this process running. ICT_KEEP_CONTAINERS=1 keeps the containers after exit.");
    tokio::signal::ctrl_c().await.expect("ctrl-c");
}
