#!/usr/bin/env bash
# ITL / Speak-ez local session environment for ict-rs.
#
# Spawns (or reuses) a loopback-only ephemeral stack:
#   - single-node Terp (terpd + zk-wasmvm)
#   - single-node Zcash regtest (zakurad, when ZAKURAD_BIN is a Linux ELF + Docker)
#   - compact/light wallet sidecar (when LIGHTWALLETD_BIN or ZCASH_DEVTOOL is set)
#   - single-node Penumbra (pd + cometbft + kms, when those bins are set)
#   - Penumbra↔Terp IBC relayer (Hermes / Rotko fork, when HERMES_BIN is set)
#   - session backends: minirelay, frostd-lite, bouncer, splash, root publisher
#
# There is no IBC relayer for Zcash↔Penumbra in this tree: Zcash is not a
# Cosmos chain. This script records that gap honestly and does not fake one.
#
# Binds 127.0.0.1 only. Never joins rotko, relay.zafu.pro, penumbra.zone,
# morocco-1, or mainnet. Does not print keys, seeds, or .env values.
#
# Usage:
#   scripts/itl_session_env.sh up|health|status|seed|down
#   cargo run -p ict-rs --example itl_session_env -- up
set -euo pipefail

cmd="${1:-health}"

refuse_public() {
  local name="$1" val="${2:-}"
  case "$val" in
    *rotko*|*relay.zafu.pro*|*penumbra.zone*|*penumbra-1*|*morocco-1*|*zcash.rotko*)
      echo "refusing public endpoint in $name" >&2
      exit 2
      ;;
  esac
}

for v in PENUMBRA_PD_JOIN_URL JOIN_RPC PENUMBRA_RPC PD_JOIN HERMES_PENUMBRA_RPC \
         ITL_ZIRC_RELAY ITL_FROST_BOUNCER ZCASH_DEVTOOL_SERVER ZAKURA_RPC; do
  refuse_public "$v" "${!v:-}"
done

log() { printf '[itl-session] %s\n' "$*"; }

need_loopback_bind() {
  # Every listen address we write must be loopback.
  local addr="$1"
  case "$addr" in
    127.0.0.1:*|tcp://127.0.0.1:*|http://127.0.0.1:*|http://localhost:*|tcp://localhost:*|127.0.0.1) return 0 ;;
    *) echo "refusing non-loopback bind: $addr" >&2; exit 2 ;;
  esac
}

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${ITL_SESSION_ROOT:-${ITL_SESSION_ROOT_DEFAULT:-}}"
if [[ -z "$ROOT" ]]; then
  if [[ -f /tmp/itl-session/current/session.json ]]; then
    ROOT="$(python3 -c 'import json,sys; print(json.load(open("/tmp/itl-session/current/session.json")).get("root",""))' 2>/dev/null || true)"
  fi
fi
if [[ -z "$ROOT" ]]; then
  ROOT="$(mktemp -d "${TMPDIR:-/tmp}/itl-session-XXXX")"
fi
mkdir -p "$ROOT/logs" "$ROOT/run" "$ROOT/data"
chmod 700 "$ROOT" "$ROOT/run" 2>/dev/null || true
SESSION="$ROOT/session.json"
PIDFILE="$ROOT/run/pids"
: > "$PIDFILE.entering" 2>/dev/null || true

HOME_DIR="${HOME:-/Users/returniflost}"
ITL_APP="${ITL_APP:-$HOME_DIR/abstract/itl-app/apps/itl}"
TERPD="${TERPD:-$HOME_DIR/abstract/terp-core/build/terpd}"
LOCALTERP="$ITL_APP/dev/localterp/start.sh"

# Default ports: reuse the established ITL loopback map when free, else keep them
# if ITL_SESSION_REUSE=1 (default) and a service is already healthy.
BIND="127.0.0.1"
TERP_CHAIN_ID="${ITL_CHAIN_ID:-itl-local-1}"
TERP_RPC_PORT="${ITL_RPC_PORT:-26657}"
TERP_P2P_PORT="${ITL_P2P_PORT:-26656}"
TERP_LCD_PORT="${ITL_LCD_PORT:-1317}"
TERP_GRPC_PORT="${ITL_GRPC_PORT:-9090}"
ZAKURA_RPC_PORT="${ZAKURA_RPC_PORT:-18232}"
PENUMBRA_RPC_PORT="${PENUMBRA_RPC_PORT:-27657}"
PENUMBRA_GRPC_PORT="${PENUMBRA_GRPC_PORT:-28080}"
NEXT_PORT="${ITL_NEXT_PORT:-3051}"
SPLASH_PORT="${ITL_SPLASH_PORT:-3052}"
RELAY_PORT="${ITL_RELAY_PORT:-3053}"
BOUNCER_PORT="${ITL_BOUNCER_PORT:-3055}"
FROSTD_PORT="${FROSTD_LITE_PORT:-3056}"

need_loopback_bind "$BIND:$TERP_RPC_PORT"
need_loopback_bind "http://$BIND:$SPLASH_PORT"

tcp_up() {
  python3 - "$BIND" "$1" << 'PY'
import socket, sys
host, port = sys.argv[1], int(sys.argv[2])
s = socket.socket()
s.settimeout(0.4)
try:
    s.connect((host, port))
    sys.exit(0)
except Exception:
    sys.exit(1)
finally:
    s.close()
PY
}

http_up() {
  local url="$1"
  refuse_public url "$url"
  curl -sf --max-time 2 "$url" >/dev/null 2>&1
}

record_pid() {
  local name="$1" pid="$2" owned="${3:-1}"
  mkdir -p "$ROOT/run"
  printf '%s %s %s\n' "$name" "$pid" "$owned" >>"$ROOT/run/pidlist"
}

write_session() {
  python3 - "$SESSION" "$ROOT" << PY
import json, pathlib, sys, os
out, root = pathlib.Path(sys.argv[1]), sys.argv[2]
prev = {}
if out.exists():
    try:
        prev = json.loads(out.read_text())
    except Exception:
        prev = {}
# Ports and health only. Never keys.
data = {
    "root": root,
    "bind": "127.0.0.1",
    "terp": {"chain_id": os.environ.get("ITL_CHAIN_ID", "itl-local-1"),
             "rpc": f"http://127.0.0.1:{os.environ.get('ITL_RPC_PORT','26657')}",
             "lcd": f"http://127.0.0.1:{os.environ.get('ITL_LCD_PORT','1317')}",
             "grpc": f"127.0.0.1:{os.environ.get('ITL_GRPC_PORT','9090')}"},
    "zakura": {"rpc": f"http://127.0.0.1:{os.environ.get('ZAKURA_RPC_PORT','18232')}"},
    "penumbra": {"rpc": f"http://127.0.0.1:{os.environ.get('PENUMBRA_RPC_PORT','27657')}",
                 "grpc": f"http://127.0.0.1:{os.environ.get('PENUMBRA_GRPC_PORT','28080')}"},
    "backends": {
        "next": f"http://127.0.0.1:{os.environ.get('ITL_NEXT_PORT','3051')}",
        "splash": f"http://127.0.0.1:{os.environ.get('ITL_SPLASH_PORT','3052')}",
        "minirelay": f"http://127.0.0.1:{os.environ.get('ITL_RELAY_PORT','3053')}",
        "bouncer": f"http://127.0.0.1:{os.environ.get('ITL_BOUNCER_PORT','3055')}",
        "frostd_lite": f"http://127.0.0.1:{os.environ.get('FROSTD_LITE_PORT','3056')}",
    },
    "relayers": {
        "penumbra_terp": "hermes when HERMES_BIN is set",
        "zcash_penumbra": "not implemented: Zcash is not an IBC chain; no relayer exists in this tree",
    },
    "notes": prev.get("notes", []),
}
pathlib.Path(out).write_text(json.dumps(data, indent=2) + "\n")
# convenience pointer (no secrets)
ptr = pathlib.Path("/tmp/itl-session/current")
ptr.mkdir(parents=True, exist_ok=True)
(ptr / "session.json").write_text(json.dumps({"root": root, "session": str(out)}) + "\n")
print("session written", out)
PY
}

status_one() {
  local name="$1" port="$2" kind="${3:-tcp}" url="${4:-}"
  local ok="down"
  if [[ "$kind" == "http" && -n "$url" ]]; then
    if http_up "$url"; then ok="up"; fi
  else
    if tcp_up "$port"; then ok="up"; fi
  fi
  printf '  %-16s %s :%s\n' "$name" "$ok" "$port"
  [[ "$ok" == "up" ]]
}

do_health() {
  log "health @ $ROOT"
  local fails=0
  status_one terp-rpc "$TERP_RPC_PORT" || fails=$((fails+1))
  status_one terp-lcd "$TERP_LCD_PORT" http "http://$BIND:$TERP_LCD_PORT/cosmos/base/tendermint/v1beta1/node_info" || fails=$((fails+1))
  status_one splash "$SPLASH_PORT" http "http://$BIND:$SPLASH_PORT/itl/session/me" || fails=$((fails+1))
  status_one minirelay "$RELAY_PORT" http "http://$BIND:$RELAY_PORT/health" || fails=$((fails+1))
  status_one bouncer "$BOUNCER_PORT" http "http://$BIND:$BOUNCER_PORT/bouncer/health" || fails=$((fails+1))
  status_one frostd-lite "$FROSTD_PORT" http "http://$BIND:$FROSTD_PORT/health" || fails=$((fails+1))
  # optional chains
  if tcp_up "$ZAKURA_RPC_PORT"; then
    status_one zakura-rpc "$ZAKURA_RPC_PORT" || true
  else
    printf '  %-16s %s :%s\n' "zakura-rpc" "optional-down" "$ZAKURA_RPC_PORT"
  fi
  if tcp_up "$PENUMBRA_RPC_PORT"; then
    status_one penumbra-rpc "$PENUMBRA_RPC_PORT" || true
  else
    printf '  %-16s %s :%s\n' "penumbra-rpc" "optional-down" "$PENUMBRA_RPC_PORT"
  fi
  if [[ -n "${HERMES_BIN:-}" ]] || pgrep -f 'hermes start' >/dev/null 2>&1; then
    printf '  %-16s %s\n' "hermes-penumbra-terp" "configured-or-running"
  else
    printf '  %-16s %s\n' "hermes-penumbra-terp" "not-started (set HERMES_BIN)"
  fi
  printf '  %-16s %s\n' "zcash-penumbra-relay" "none (not an IBC path; see module docs)"
  write_session >/dev/null
  if [[ "$fails" -gt 0 ]]; then
    log "core services down: $fails"
    return 1
  fi
  log "core backends + terp are up"
  return 0
}

start_terp() {
  if tcp_up "$TERP_RPC_PORT"; then
    log "reusing terpd already listening on $BIND:$TERP_RPC_PORT (not owned by this session)"
    record_pid terpd "reuse" 0
    return 0
  fi
  if [[ ! -x "$TERPD" ]]; then
    log "terpd not executable at \$TERPD — skip terp spawn"
    return 1
  fi
  if [[ ! -f "$LOCALTERP" ]]; then
    log "localterp start.sh missing — skip terp spawn"
    return 1
  fi
  local home="${ITL_LOCALTERP_HOME:-$ROOT/terp}"
  mkdir -p "$home"
  chmod 700 "$home"
  log "starting terpd via localterp (loopback only, home under session root)"
  ITL_LOCALTERP_HOME="$home" \
  ITL_CHAIN_ID="$TERP_CHAIN_ID" \
  ITL_RPC_ADDR="tcp://$BIND:$TERP_RPC_PORT" \
  ITL_P2P_ADDR="tcp://$BIND:$TERP_P2P_PORT" \
  ITL_API_ADDR="tcp://$BIND:$TERP_LCD_PORT" \
  ITL_GRPC_ADDR="$BIND:$TERP_GRPC_PORT" \
  TERPD="$TERPD" \
  ITL_BOOT_OUT="$ROOT/terp-boot.json" \
  bash "$LOCALTERP" >"$ROOT/logs/terp-start.log" 2>&1 || {
    log "localterp start failed (see logs/terp-start.log, no secrets printed here)"
    return 1
  }
  if [[ -f "$home/terpd.pid" ]]; then
    record_pid terpd "$(cat "$home/terpd.pid")" 1
  fi
}

start_zakura() {
  if tcp_up "$ZAKURA_RPC_PORT"; then
    log "reusing zakura RPC on :$ZAKURA_RPC_PORT"
    record_pid zakura "reuse" 0
    return 0
  fi
  if [[ -z "${ZAKURAD_BIN:-}" ]]; then
    log "ZAKURAD_BIN unset — Zcash regtest not started (optional for this stage)"
    return 0
  fi
  if ! command -v docker >/dev/null; then
    log "docker missing — cannot spawn zakurad Linux ELF"
    return 0
  fi
  if [[ ! -x "$ZAKURAD_BIN" ]]; then
    log "ZAKURAD_BIN is not executable — skip zakura"
    return 0
  fi
  log "zakura spawn is provided by ict-rs spawn_zakura_local (feature zakura)."
  log "Run: ZAKURAD_BIN=… cargo run -p ict-rs --example itl_session_env --features zakura -- up"
  log "The shell path does not reimplement the corridor TOML."
}

start_penumbra() {
  if tcp_up "$PENUMBRA_RPC_PORT"; then
    log "reusing penumbra RPC on :$PENUMBRA_RPC_PORT"
    record_pid penumbra "reuse" 0
    return 0
  fi
  if [[ -z "${PD_BIN:-}" || -z "${COMETBFT_BIN:-}" || -z "${KMS_BIN:-}" ]]; then
    log "PD_BIN / COMETBFT_BIN / KMS_BIN not all set — Penumbra not started"
    return 0
  fi
  local script="$HERE/penumbra_kms_local.sh"
  if [[ ! -f "$script" ]]; then
    log "penumbra_kms_local.sh missing"
    return 0
  fi
  log "starting local Penumbra via penumbra_kms_local.sh (loopback, no public join)"
  PENUMBRA_ROOT="$ROOT/penumbra" \
  CHAIN_ID="${PENUMBRA_CHAIN_ID:-penumbra-kms-local}" \
  RPC_PORT="$PENUMBRA_RPC_PORT" \
  GRPC_PORT="$PENUMBRA_GRPC_PORT" \
  PD_BIN="$PD_BIN" COMETBFT_BIN="$COMETBFT_BIN" KMS_BIN="$KMS_BIN" \
    bash "$script" >"$ROOT/logs/penumbra.log" 2>&1 &
  record_pid penumbra-script "$!" 1
}

start_hermes() {
  if [[ -z "${HERMES_BIN:-}" ]]; then
    log "HERMES_BIN unset — Penumbra↔Terp relayer not started"
    return 0
  fi
  log "Hermes launch is the penumbra_terp_relay.sh path (ICS-20 terp ↔ pd)."
  log "Zcash↔Penumbra has no relayer in this repo."
}

start_backends() {
  if [[ ! -d "$ITL_APP" ]]; then
    log "ITL_APP missing at expected path — cannot start backends"
    return 1
  fi
  # Prefer nvm 24 when present; do not print toolchain trivia beyond the version used.
  if [[ -s "$HOME_DIR/.nvm/nvm.sh" ]]; then
    # shellcheck disable=SC1090
    . "$HOME_DIR/.nvm/nvm.sh"
    nvm use 24.18.0 >/dev/null 2>&1 || nvm use 24 >/dev/null 2>&1 || true
  fi
  export PATH="$HOME_DIR/.nvm/versions/node/v24.18.0/bin:/usr/local/bin:/opt/homebrew/bin:$PATH"
  if ! command -v node >/dev/null; then
    log "node not on PATH — cannot start backends"
    return 1
  fi

  export ITL_ZIRC_RELAY="http://$BIND:$RELAY_PORT"
  export ITL_FROST_BOUNCER="http://$BIND:$BOUNCER_PORT"
  export FROSTD_LITE_PORT="$FROSTD_PORT"
  export BOUNCER_PORT
  export RELAY_URL="http://$BIND:$RELAY_PORT"
  export FROST_RELAY_URL="http://$BIND:$FROSTD_PORT"
  export ITL_SPLASH=1
  export NODE_ENV="${NODE_ENV:-development}"
  export ITL_SPLASH_PORT="$SPLASH_PORT"
  export ITL_SPLASH_APP="http://$BIND:$NEXT_PORT"
  refuse_public ITL_ZIRC_RELAY "$ITL_ZIRC_RELAY"
  refuse_public ITL_FROST_BOUNCER "$ITL_FROST_BOUNCER"

  if ! http_up "http://$BIND:$FROSTD_PORT/health"; then
    log "starting frostd-lite on $BIND:$FROSTD_PORT"
    nohup node "$ITL_APP/dev/frost-relay/frostd-lite.mjs" >"$ROOT/logs/frostd-lite.log" 2>&1 &
    record_pid frostd-lite "$!" 1
  else
    log "reusing frostd-lite"
    record_pid frostd-lite "reuse" 0
  fi

  if ! http_up "http://$BIND:$RELAY_PORT/health"; then
    if [[ -x "$ITL_APP/dev/minirelay-loopback/target/release/itl-minirelay-loopback" ]]; then
      log "starting minirelay on $BIND:$RELAY_PORT"
      MINIRELAY_BIND="$BIND" MINIRELAY_PORT="$RELAY_PORT" \
        nohup "$ITL_APP/dev/minirelay-loopback/target/release/itl-minirelay-loopback" \
        >"$ROOT/logs/minirelay.log" 2>&1 &
      record_pid minirelay "$!" 1
    else
      log "minirelay binary missing — skip (build itl-minirelay-loopback)"
    fi
  else
    log "reusing minirelay"
    record_pid minirelay "reuse" 0
  fi

  if ! http_up "http://$BIND:$BOUNCER_PORT/bouncer/health"; then
    log "starting bouncer on $BIND:$BOUNCER_PORT"
    nohup node "$ITL_APP/dev/bouncer/serve.mjs" >"$ROOT/logs/bouncer.log" 2>&1 &
    record_pid bouncer "$!" 1
  else
    log "reusing bouncer"
    record_pid bouncer "reuse" 0
  fi

  if ! http_up "http://$BIND:$SPLASH_PORT/itl/session/me"; then
    log "starting splash on $BIND:$SPLASH_PORT"
    ITL_SPLASH_DIR="${ITL_SPLASH_DIR:-$ROOT/splash}" \
      nohup node "$ITL_APP/dev/splash/server.mjs" >"$ROOT/logs/splash.log" 2>&1 &
    record_pid splash "$!" 1
  else
    log "reusing splash"
    record_pid splash "reuse" 0
  fi

  # Root publisher lives inside splash when ITL_V2_ROOT_CONTRACT is set.
  # Payment watchers for real ZEC/UM are wired in a later stage; this stage
  # only reserves the process slot.
}

wait_core() {
  local i
  for i in $(seq 1 40); do
    if http_up "http://$BIND:$SPLASH_PORT/itl/session/me" \
       && http_up "http://$BIND:$BOUNCER_PORT/bouncer/health"; then
      return 0
    fi
    sleep 0.4
  done
  return 1
}

do_up() {
  log "up, root=$ROOT"
  : >"$ROOT/run/pidlist"
  start_terp || true
  start_zakura || true
  start_penumbra || true
  start_hermes || true
  start_backends
  write_session
  if wait_core && do_health; then
    log "session is up"
    log "status: $SESSION"
    return 0
  fi
  log "session started with some services down — see health"
  return 1
}

do_seed() {
  log "seed: stage 1 only waits for health and records endpoints."
  log "Funding, ticket buys, and payroll spends belong to the payout stage."
  do_health
}

do_down() {
  log "down, root=$ROOT"
  if [[ ! -f "$ROOT/run/pidlist" ]]; then
    log "no pid list; nothing owned to stop"
    return 0
  fi
  while read -r name pid owned; do
    [[ -z "${name:-}" ]] && continue
    if [[ "${owned:-0}" != "1" || "$pid" == "reuse" ]]; then
      log "leaving $name (not owned by this session)"
      continue
    fi
    if kill -0 "$pid" 2>/dev/null; then
      log "stopping $name pid=$pid"
      kill "$pid" 2>/dev/null || true
    fi
  done <"$ROOT/run/pidlist"
  sleep 0.4
  log "session processes stopped (reused services left running)"
}

case "$cmd" in
  up) do_up ;;
  health|status) do_health ;;
  seed) do_seed ;;
  down) do_down ;;
  *)
    echo "usage: $0 up|health|status|seed|down" >&2
    exit 2
    ;;
esac
