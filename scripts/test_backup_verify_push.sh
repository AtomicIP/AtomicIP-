#!/usr/bin/env bash

################################################################################
# Tests for #1586: timeouts on the metric/alert pushes in
# scripts/ops/backup-verify.sh
#
# backup-verify.sh is run end to end against stubbed aws/docker commands, so
# no cloud or Docker access is needed. Covers:
#   - an unreachable Pushgateway does not hang or fail a passing verification
#   - a Pushgateway that accepts the connection but never responds is bounded
#     by PUSH_MAX_TIME_SECONDS and still reports success
#   - a failed Alertmanager push is a warning, not an extra verification failure
#
# Run with: ./scripts/test_backup_verify_push.sh
################################################################################

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
VERIFY_SCRIPT="$SCRIPT_DIR/ops/backup-verify.sh"
WORK_DIR="$(mktemp -d)"
SERVER_PID=""
trap 'if [[ -n "$SERVER_PID" ]]; then kill "$SERVER_PID" 2>/dev/null || true; fi; rm -rf "$WORK_DIR"' EXIT

failures=0
OUTPUT=""
STATUS=0
REPORT=""

STUB_BIN="$WORK_DIR/bin"
mkdir -p "$STUB_BIN"

# Stub AWS CLI: deterministic backup layout under any s3:// URI.
cat > "$STUB_BIN/aws" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
LATEST_BASE="20261222T000000Z"
now_date=$(date -u +%Y-%m-%d)
now_time=$(date -u +%H:%M:%S)
args=("$@")

if [[ ${#args[@]} -ge 3 && "${args[0]}" == "s3" && "${args[1]}" == "ls" ]]; then
  prefix="${args[2]}"
  recursive="no"
  for arg in "${args[@]}"; do
    [[ "$arg" == "--recursive" ]] && recursive="yes"
  done
  if [[ "$prefix" == *"/postgres/base/" ]]; then
    if [[ "$recursive" == "yes" ]]; then
      if [[ "${STUB_STALE_BASE:-0}" == "1" ]]; then
        old_date=$(date -u -d '2 days ago' +%Y-%m-%d)
        old_time=$(date -u -d '2 days ago' +%H:%M:%S)
        echo "$old_date $old_time 1024 postgres/base/$LATEST_BASE/base.tar.gz"
      else
        echo "$now_date $now_time 1024 postgres/base/$LATEST_BASE/base.tar.gz"
      fi
    else
      echo "                           PRE $LATEST_BASE/"
    fi
  elif [[ "$prefix" == *"/postgres/wal/" ]]; then
    echo "$now_date $now_time 1024 postgres/wal/000000010000000000000001"
  elif [[ "$prefix" == *"/audit/" ]]; then
    echo "$now_date $now_time 1024 audit/2026/12/22/audit.log.gz"
  fi
  exit 0
fi

if [[ ${#args[@]} -ge 4 && "${args[0]}" == "s3" && "${args[1]}" == "cp" ]]; then
  recursive="no"
  for arg in "${args[@]}"; do
    [[ "$arg" == "--recursive" ]] && recursive="yes"
  done
  dest="${args[${#args[@]}-1]}"
  if [[ "$recursive" == "yes" ]]; then
    mkdir -p "$dest"
    tar -czf "$dest/base.tar.gz" --files-from /dev/null
    tar -czf "$dest/pg_wal.tar.gz" --files-from /dev/null
    printf 'manifest\n' > "$dest/backup_manifest"
    (cd "$dest" && sha256sum base.tar.gz pg_wal.tar.gz backup_manifest > SHA256SUMS)
  else
    mkdir -p "$(dirname "$dest")"
    printf 'audit-sample\n' | gzip -c > "$dest"
  fi
  exit 0
fi

if [[ ${#args[@]} -ge 3 && "${args[0]}" == "s3" && "${args[1]}" == "sync" ]]; then
  dest="${args[${#args[@]}-1]}"
  mkdir -p "$dest"
  printf 'wal\n' > "$dest/000000010000000000000001"
  exit 0
fi

echo "stub aws: unhandled arguments: $*" >&2
exit 1
STUB

# Stub Docker: report a healthy, fully restored Postgres.
cat > "$STUB_BIN/docker" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
args="$*"

if [[ "$args" == *"psql"* ]]; then
  case "$args" in
    *pg_is_in_recovery*) echo "t" ;;
    *to_regclass*) echo "t" ;;
    *pg_last_committed_xact_timestamp*) date +%s ;;
    *bt_index_check*) echo "0" ;;
    *"SELECT count(*) FROM"*) echo "0" ;;
    *) echo "" ;;
  esac
  exit 0
fi

if [[ "$args" == *"ps -q"* ]]; then
  echo "stubcontainer"
  exit 0
fi

exit 0
STUB

chmod +x "$STUB_BIN/aws" "$STUB_BIN/docker"

# TCP server that accepts connections and never replies, simulating a hung
# Pushgateway. Prints the chosen port on stdout once it is listening.
cat > "$WORK_DIR/hang_server.py" <<'PY'
import socket
import sys

sock = socket.socket()
sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
sock.bind(("127.0.0.1", 0))
sock.listen(5)
print(sock.getsockname()[1], flush=True)
held = []
while True:
    conn, _ = sock.accept()
    held.append(conn)
PY

# closed_port: a localhost port with nothing listening on it.
closed_port() {
  python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()'
}

start_hang_server() {
  local out="$WORK_DIR/hang-server.out"
  : > "$out"
  python3 "$WORK_DIR/hang_server.py" > "$out" 2>&1 &
  SERVER_PID=$!
  local _
  for _ in $(seq 1 50); do
    if [[ -s "$out" ]]; then
      HANG_PORT="$(cat "$out")"
      return 0
    fi
    sleep 0.1
  done
  return 1
}

stop_hang_server() {
  if [[ -n "$SERVER_PID" ]]; then
    kill "$SERVER_PID" 2>/dev/null || true
    wait "$SERVER_PID" 2>/dev/null || true
    SERVER_PID=""
  fi
}

# run_verify KEY=VALUE...: runs backup-verify.sh with the stubs on PATH.
# Sets OUTPUT, STATUS, and REPORT (the JSON report path).
run_verify() {
  local run_dir="$WORK_DIR/run-$RANDOM-$RANDOM"
  mkdir -p "$run_dir"
  # The script is expected to exit non-zero in the stale-backup case; capture
  # the status instead of aborting under `set -e`.
  if OUTPUT="$(
    cd "$run_dir" && \
    env \
      PATH="$STUB_BIN:$PATH" \
      BACKUP_BUCKET="s3://test-bucket/backups" \
      REPORT_OUT="$run_dir/report.json" \
      "$@" \
      timeout 20 bash "$VERIFY_SCRIPT" 2>&1
  )"; then
    STATUS=0
  else
    STATUS=$?
  fi
  REPORT="$run_dir/report.json"
}

check() {
  local name="$1"; shift
  # Test functions return non-zero on failure by design.
  # shellcheck disable=SC2310
  if "$@"; then
    echo "PASS  $name"
  else
    echo "FAIL  $name"
    failures=$((failures + 1))
  fi
}

test_both_curl_pushes_have_timeouts() {
  local curls
  curls=$(grep -c 'curl -fsS' "$VERIFY_SCRIPT" || true)
  [[ "$curls" -eq 2 ]] || return 1
  while IFS= read -r line; do
    [[ "$line" == *"--connect-timeout"* && "$line" == *"--max-time"* ]] || return 1
  done < <(grep 'curl -fsS' "$VERIFY_SCRIPT")
}

test_unreachable_pushgateway_warns_not_fails() {
  local port
  port="$(closed_port)"
  run_verify \
    PUSHGATEWAY_URL="http://127.0.0.1:${port}" \
    PUSH_CONNECT_TIMEOUT_SECONDS=1 \
    PUSH_MAX_TIME_SECONDS=2
  [[ "$STATUS" -eq 0 ]] || return 1
  grep -q "PASS:" <<< "$OUTPUT" || return 1
  grep -qi "WARNING:.*pushgateway" <<< "$OUTPUT" || return 1
  if grep -q "FAIL:" <<< "$OUTPUT"; then return 1; fi
  jq -e '.success == true and (.failures | length) == 0' "$REPORT" >/dev/null
}

test_hung_pushgateway_times_out_and_still_succeeds() {
  start_hang_server || return 1
  local start end elapsed
  start=$(date +%s)
  run_verify \
    PUSHGATEWAY_URL="http://127.0.0.1:${HANG_PORT}" \
    PUSH_CONNECT_TIMEOUT_SECONDS=1 \
    PUSH_MAX_TIME_SECONDS=1
  end=$(date +%s)
  elapsed=$((end - start))
  stop_hang_server
  [[ "$STATUS" -eq 0 ]] || return 1
  [[ "$elapsed" -lt 12 ]] || return 1
  grep -qi "WARNING:.*pushgateway" <<< "$OUTPUT" || return 1
  jq -e '.success == true' "$REPORT" >/dev/null
}

test_unreachable_alertmanager_warns_not_fails() {
  local port
  port="$(closed_port)"
  run_verify \
    STUB_STALE_BASE=1 \
    ALERTMANAGER_URL="http://127.0.0.1:${port}" \
    PUSH_CONNECT_TIMEOUT_SECONDS=1 \
    PUSH_MAX_TIME_SECONDS=2
  # The stale base backup makes the verification itself fail (exit 1), but the
  # unreachable Alertmanager only adds a warning and is not a failure entry.
  [[ "$STATUS" -eq 1 ]] || return 1
  grep -qi "WARNING:.*alertmanager" <<< "$OUTPUT" || return 1
  jq -e '.success == false and (.failures | length) == 1 and (.failures[0] | test("postgres_base"))' "$REPORT" >/dev/null
}

check "both curl push calls have connect and total timeouts" test_both_curl_pushes_have_timeouts
check "unreachable Pushgateway is a warning, not a failure" test_unreachable_pushgateway_warns_not_fails
check "hung Pushgateway is bounded by PUSH_MAX_TIME_SECONDS" test_hung_pushgateway_times_out_and_still_succeeds
check "unreachable Alertmanager is a warning, not an extra failure" test_unreachable_alertmanager_warns_not_fails

if [[ "$failures" -gt 0 ]]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "All backup-verify push timeout checks passed"
