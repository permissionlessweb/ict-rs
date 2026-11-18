#!/usr/bin/env bash
# Loopback-only Hermes for the SEZS session: Penumbra (pd :27657 / :28080)
# <-> Terp (sezs-local-1 :26657 / :9090). Never points at hs-preview, rotko,
# relay.zafu.pro, penumbra.zone, or any public network.
#
# Prepares keys and a transfer channel, then can start the daemon.
# Spend keys and mnemonics stay in 0600 files under the session root and
# are never printed or logged.
set -euo pipefail

log() { printf '[sezs-hermes] %s\n' "$*"; }

for v in PENUMBRA_PD_JOIN_URL JOIN_RPC PENUMBRA_RPC PD_JOIN HERMES_PENUMBRA_RPC \
         SEZS_ZIRC_RELAY HERMES_CFG; do
  case "${!v:-}" in
    *rotko*|*relay.zafu.pro*|*penumbra.zone*|*penumbra-1*|*morocco-1*|*hs-preview*|*47080*|*47657*|*47658*)
      echo "refusing public or hs-preview endpoint in $v" >&2
      exit 2
      ;;
  esac
done

HOME_DIR="${HOME:-/Users/returniflost}"
SEZS_BINS="${SEZS_BINS:-$HOME_DIR/.ict-rs/bins}"
HERMES_BIN="${HERMES_BIN:-$SEZS_BINS/hermes}"
PCLI_BIN="${PCLI_BIN:-$SEZS_BINS/pcli}"
TERPD="${TERPD:-$HOME_DIR/abstract/terp-core/build/terpd}"
LAB="${SEZS_LOCALTERP_HOME:-$HOME_DIR/abstract/sezs-app/e2e/lab/.localterp}"
ROOT="${SEZS_SESSION_ROOT:-/tmp/sezs-session-real}"
BIND="127.0.0.1"
TERP_CHAIN_ID="${SEZS_CHAIN_ID:-sezs-local-1}"
PENUMBRA_CHAIN_ID="${PENUMBRA_CHAIN_ID:-penumbra-sezs-local}"
TERP_RPC_PORT="${SEZS_RPC_PORT:-26657}"
TERP_GRPC_PORT="${SEZS_GRPC_PORT:-9090}"
PENUMBRA_RPC_PORT="${PENUMBRA_RPC_PORT:-27657}"
PENUMBRA_GRPC_PORT="${PENUMBRA_GRPC_PORT:-28080}"

HERE="$(cd "$(dirname "$0")" && pwd)"
UTIL="$HERE/sezs_hermes_util.py"
WRITE_CFG="$HERE/sezs_hermes_write_config.py"

HDIR="$ROOT/hermes"
CFG="$HDIR/config.toml"
HHOME="$HDIR/home"
VIEW_DIR="$HDIR/view"
PCLI_HOME="$ROOT/pcli/hermes-rly"
TERP_KR="$HDIR/terp-keyring"
MNEMONIC_FILE="$HDIR/rly-terp.mnemonic"
CHANNEL_FILE="$HDIR/channel.txt"
ADDR_FILE="$HDIR/addresses.txt"
cmd="${1:-prepare}"

refuse_loopback() {
  local name="$1" val="$2"
  case "$val" in
    http://127.0.0.1:*|https://127.0.0.1:*|tcp://127.0.0.1:*|ws://127.0.0.1:*|127.0.0.1:*)
      return 0
      ;;
    *)
      echo "refusing non-loopback $name=$val" >&2
      exit 2
      ;;
  esac
}

refuse_loopback terp-rpc "http://$BIND:$TERP_RPC_PORT"
refuse_loopback terp-grpc "http://$BIND:$TERP_GRPC_PORT"
refuse_loopback pd-rpc "http://$BIND:$PENUMBRA_RPC_PORT"
refuse_loopback pd-grpc "http://$BIND:$PENUMBRA_GRPC_PORT"

hermes() {
  HOME="$HHOME" "$HERMES_BIN" --config "$CFG" "$@"
}

ensure_dirs() {
  mkdir -p "$HDIR" "$HHOME" "$VIEW_DIR" "$TERP_KR" "$ROOT/logs" "$ROOT/pcli"
  chmod 700 "$HDIR" "$HHOME" "$VIEW_DIR" "$TERP_KR"
}

ensure_terp_key() {
  if [[ -s "$HDIR/rly-terp.addr" ]]; then
    return 0
  fi
  log "creating session terp relayer key (secrets not logged)"
  "$TERPD" keys add rly-hermes --keyring-backend test --home "$TERP_KR" --output json \
    >"$HDIR/rly-terp.key.json" 2>"$HDIR/rly-terp.key.err" || true
  chmod 600 "$HDIR/rly-terp.key.json" "$HDIR/rly-terp.key.err" 2>/dev/null || true
  python3 "$UTIL" extract_key "$HDIR/rly-terp.key.json" "$MNEMONIC_FILE" "$HDIR/rly-terp.addr"
  chmod 600 "$MNEMONIC_FILE"
  chmod 644 "$HDIR/rly-terp.addr"
  rm -f "$HDIR/rly-terp.key.json"
  log "terp relayer address written (address only)"
}

fund_terp_key() {
  local addr
  addr="$(tr -d '[:space:]' < "$HDIR/rly-terp.addr")"
  [[ "$addr" == terp1* ]] || { log "bad terp relayer address"; return 1; }
  local bal
  bal="$("$TERPD" q bank balances "$addr" --node "tcp://$BIND:$TERP_RPC_PORT" --output json 2>/dev/null || echo '{}')"
  if [[ "$(python3 "$UTIL" funded_uterp "$bal")" == True ]]; then
    log "terp relayer already funded"
    return 0
  fi
  log "funding terp relayer from curator (amount only logged)"
  "$TERPD" tx bank send curator "$addr" 20000000uterp \
    --from curator --keyring-backend test --home "$LAB" \
    --chain-id "$TERP_CHAIN_ID" --node "tcp://$BIND:$TERP_RPC_PORT" \
    --yes --fees 5000uterp --broadcast-mode sync \
    >"$HDIR/fund-terp.out" 2>"$HDIR/fund-terp.err" || true
  chmod 600 "$HDIR/fund-terp.out" "$HDIR/fund-terp.err" 2>/dev/null || true
  local hash
  hash="$(python3 "$UTIL" txhash "$HDIR/fund-terp.out" "$HDIR/fund-terp.err")"
  if [[ -n "$hash" ]]; then
    log "terp fund tx $hash"
    local i
    for i in $(seq 1 20); do
      if "$TERPD" q tx "$hash" --node "tcp://$BIND:$TERP_RPC_PORT" >/dev/null 2>&1; then
        return 0
      fi
      sleep 0.5
    done
  else
    log "terp fund did not return a tx hash (see fund-terp.err, not printed)"
    return 1
  fi
}

ensure_pcli_rly() {
  if [[ -d "$PCLI_HOME" && -f "$PCLI_HOME/config.toml" && -s "$HDIR/rly-um.addr" ]]; then
    return 0
  fi
  mkdir -p "$PCLI_HOME"
  chmod 700 "$PCLI_HOME"
  log "creating session pcli hermes relayer home (secrets not logged)"
  "$PCLI_BIN" --home "$PCLI_HOME" init --grpc-url "http://$BIND:$PENUMBRA_GRPC_PORT" soft-kms generate \
    >/dev/null 2>"$HDIR/pcli-init.err" || true
  chmod 600 "$HDIR/pcli-init.err" 2>/dev/null || true
  "$PCLI_BIN" --home "$PCLI_HOME" view address >"$HDIR/rly-um.addr" 2>"$HDIR/rly-um.addr.err" || true
  chmod 644 "$HDIR/rly-um.addr"
  chmod 600 "$HDIR/rly-um.addr.err" 2>/dev/null || true
  if ! grep -q '^penumbra1' "$HDIR/rly-um.addr"; then
    log "could not derive a relayer pcli address"
    return 1
  fi
  log "penumbra relayer address written (address only)"
}

fund_pcli_rly() {
  local addr
  addr="$(tr -d '[:space:]' < "$HDIR/rly-um.addr")"
  "$PCLI_BIN" --home "$PCLI_HOME" view sync >/dev/null 2>"$HDIR/pcli-sync.err" || true
  chmod 600 "$HDIR/pcli-sync.err" 2>/dev/null || true
  if "$PCLI_BIN" --home "$PCLI_HOME" view balance 2>/dev/null | grep -Eq '[1-9][0-9]*penumbra'; then
    log "penumbra relayer already funded"
    return 0
  fi
  log "funding penumbra relayer via 2-of-3 threshold send (10penumbra)"
  SEZS_SESSION_ROOT="$ROOT" \
  SEZS_UM_DEST="$addr" \
  SEZS_UM_AMOUNT="10penumbra" \
  PCLI_BIN="$PCLI_BIN" \
    python3 "$HERE/pcli_threshold_send.py" \
    >"$HDIR/fund-um.out" 2>"$HDIR/fund-um.err" || true
  chmod 600 "$HDIR/fund-um.out" "$HDIR/fund-um.err" 2>/dev/null || true
  if grep -q '^UM_TXID=' "$HDIR/fund-um.out"; then
    log "penumbra relayer fund $(grep '^UM_TXID=' "$HDIR/fund-um.out")"
    "$PCLI_BIN" --home "$PCLI_HOME" view sync >/dev/null 2>>"$HDIR/pcli-sync.err" || true
    return 0
  fi
  log "penumbra relayer fund did not produce a txid (see fund-um.err, not printed)"
  return 1
}

write_config() {
  log "writing loopback hermes config (mode 0600, secrets not logged)"
  python3 "$WRITE_CFG" "$CFG" "$PENUMBRA_CHAIN_ID" "$PENUMBRA_RPC_PORT" "$PENUMBRA_GRPC_PORT" \
    "$TERP_CHAIN_ID" "$TERP_RPC_PORT" "$TERP_GRPC_PORT" "$PCLI_HOME/config.toml" "$VIEW_DIR"
  chmod 600 "$CFG"
}

add_hermes_keys() {
  mkdir -p "$HHOME"
  if HOME="$HHOME" "$HERMES_BIN" --config "$CFG" keys list --chain "$TERP_CHAIN_ID" 2>/dev/null | grep -q rly-terp; then
    log "hermes already has the terp key"
    return 0
  fi
  log "adding terp key to hermes (mnemonic not logged)"
  hermes keys add --chain "$TERP_CHAIN_ID" --key-name rly-terp --mnemonic-file "$MNEMONIC_FILE" >/dev/null
}

create_channel_if_needed() {
  if [[ -s "$CHANNEL_FILE" ]] && grep -q 'channel-' "$CHANNEL_FILE"; then
    log "channel already recorded"
    grep -E 'channel-|connection-' "$CHANNEL_FILE" | head
    return 0
  fi
  log "health-check (SDK 0.55 may report Unhealthy/warn; not a hard fail)"
  hermes health-check >"$HDIR/health.out" 2>"$HDIR/health.err" || true
  chmod 600 "$HDIR/health.out" "$HDIR/health.err" 2>/dev/null || true
  python3 "$UTIL" print_health "$HDIR/health.out" "$HDIR/health.err"
  log "creating transfer clients, connection, and channel (may take a few minutes)"
  hermes create channel \
    --a-chain "$TERP_CHAIN_ID" --b-chain "$PENUMBRA_CHAIN_ID" \
    --a-port transfer --b-port transfer --new-client-connection --yes \
    >"$HDIR/create.out" 2>"$HDIR/create.err" || true
  chmod 600 "$HDIR/create.out" "$HDIR/create.err" 2>/dev/null || true
  python3 "$UTIL" record_channel "$HDIR/create.out" "$HDIR/create.err" "$CHANNEL_FILE"
}

do_prepare() {
  ensure_dirs
  ensure_terp_key
  fund_terp_key
  ensure_pcli_rly
  fund_pcli_rly
  write_config
  add_hermes_keys
  create_channel_if_needed
  {
    echo "terp=$(tr -d '[:space:]' < "$HDIR/rly-terp.addr")"
    echo "um=$(tr -d '[:space:]' < "$HDIR/rly-um.addr")"
  } >"$ADDR_FILE"
  log "prepare complete"
}

cmd_start() {
  if pgrep -f "[h]ermes --config $CFG" >/dev/null 2>&1; then
    log "session hermes already running"
    return 0
  fi
  [[ -f "$CFG" ]] || { log "no config; run prepare first"; return 1; }
  log "starting hermes"
  HOME="$HHOME" nohup "$HERMES_BIN" --config "$CFG" start >"$ROOT/logs/hermes.log" 2>&1 &
  echo $!
}

case "$cmd" in
  prepare) do_prepare ;;
  start) cmd_start ;;
  *)
    echo "usage: $0 prepare|start" >&2
    exit 2
    ;;
esac
