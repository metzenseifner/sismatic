#!/usr/bin/env bash
# End-to-end check of the HTTP clients against the real server and a simulated
# fleet. Run by the flake's `clients-e2e` check, and by hand:
#
#   SISCTL=target/debug/sisctl SERVER=target/debug/sismatic-server \
#   FLEET=target/debug/simulated-fleet crates/sisctl/tests/e2e.sh
#
# With PYTHON set to an interpreter that can import sismatic.client, the Python
# SDK's live tests run against the same server afterwards.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
fixtures="$here/fixtures/e2e"
work=$(mktemp -d "${TMPDIR:-/tmp}/sis-e2e.XXXXXX")
# Socket paths have a short length limit; keep this one short.
sock=$(mktemp -u "${TMPDIR:-/tmp}/sis.XXXXXX").sock
cp "$fixtures"/inventory.yaml "$fixtures"/server.yaml "$work"/

free_port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])'; }
http_port=$(free_port)
# Two consecutive device ports from a random base well above the ephemeral
# range's usual start, retried by the simulator's own bind error if taken.
dev_base=$(( 20000 + RANDOM % 20000 ))

pids=()
cleanup() {
  for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
  wait 2>/dev/null || true
  rm -rf "$work" "$sock"
}
trap cleanup EXIT

"$FLEET" "$work/inventory.yaml" --host 127.0.0.1 --port-base "$dev_base" >"$work/fleet.log" 2>&1 &
pids+=($!)
# The server dials the fleet as soon as it starts, and a device it cannot reach
# goes cold for a while; so the fleet must be listening first.
python3 - "$dev_base" <<'PY' || { echo "FAIL: the simulated fleet never listened" >&2; cat "$work/fleet.log" >&2; exit 1; }
import socket, sys, time
base = int(sys.argv[1])
deadline = time.time() + 30
for port in (base, base + 1):
    while True:
        try:
            socket.create_connection(("127.0.0.1", port), timeout=0.5).close()
            break
        except OSError:
            if time.time() > deadline:
                sys.exit(1)
            time.sleep(0.1)
PY
"$SERVER" -c "$work/server.yaml" -H 127.0.0.1 -p "$http_port" --socket "$sock" \
  --device-host 127.0.0.1 --device-port-base "$dev_base" >"$work/server.log" 2>&1 &
pids+=($!)

tcp="http://127.0.0.1:$http_port"
unix="unix://$sock"
for _ in $(seq 1 100); do
  if "$SISCTL" --host "$tcp" health >/dev/null 2>&1 && [ -S "$sock" ]; then break; fi
  sleep 0.1
done

fail() { echo "FAIL: $*" >&2; echo "--- server log" >&2; tail -50 "$work/server.log" >&2; exit 1; }
pass() { echo "ok - $*"; }

# expect CODE CMD... : run sisctl, require that exit status.
expect() {
  local want=$1; shift
  set +e; out=$("$SISCTL" "$@" 2>"$work/err"); got=$?; set -e
  [ "$got" = "$want" ] || fail "sisctl $* exited $got, wanted $want: $(cat "$work/err")"
}

expect 0 --host "$tcp" health
pass "health over TCP"
expect 0 --host "$unix" health
pass "health over the Unix socket"
SISMATIC_HOST="$unix" expect 0 -o json version
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["client"]==d["server"], d' \
  || fail "client and server versions differ: $out"
pass "version agrees ($out)"

export SISMATIC_HOST="$unix"
expect 0 -q device ls
[ "$out" = $'Hall A\nHall B' ] || fail "device ls -q: $out"
pass "device ls lists both halls"

# Wait for the first poll of RUNNING_STATE, so recording starts from a known state.
for _ in $(seq 1 300); do
  if "$SISCTL" -o json read get "Hall A" RUNNING_STATE >/dev/null 2>&1; then break; fi
  sleep 0.1
done
expect 0 -o json read get "Hall A" running_state
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["device"]=="Hall A" and d["at"], d' \
  || fail "read get: $out"
pass "read get, alias spelling, id with a space"

expect 0 -o json meta set Halls title "Week 4"
echo "$out" | python3 -c '
import json,sys
d=json.load(sys.stdin)["writes"]
assert sorted(w["device"] for w in d)==["Hall A","Hall B"], d
assert all(w["status"]["state"]=="succeeded" for w in d), d' || fail "meta set on the group: $out"
pass "meta set on a group waits for both members"

expect 0 -o json record start Halls
echo "$out" | python3 -c '
import json,sys
d=json.load(sys.stdin)["writes"]
assert len(d)==2 and len({w["batch"] for w in d})==1 and d[0]["batch"], d
assert all(w["status"]["state"]=="succeeded" for w in d), d' || fail "record start: $out"
pass "record start on a group runs as one batch"

expect 4 record start "Hall A"
grep -q already_recording "$work/err" || grep -qi "already recording" "$work/err" || fail "wrong refusal: $(cat "$work/err")"
pass "a second start is refused with exit 4"

expect 4 meta set "Hall B" title "too late"
pass "metadata is frozen while recording (exit 4)"

expect 0 -o json record stop Halls -d
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["idempotency_key"] and len(d["writes"])==2, d' \
  || fail "record stop -d: $out"
ids=$(echo "$out" | python3 -c 'import json,sys; print(" ".join(w["id"] for w in json.load(sys.stdin)["writes"]))')
# shellcheck disable=SC2086
expect 0 -o json write wait $ids --timeout 20s
pass "detach, then write wait"

expect 3 read get "Nowhere" RUNNING_STATE
pass "unknown id is exit 3"

before=$("$SISCTL" -o json write ls "Hall A" | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["writes"]))')
expect 2 meta set "Hall A" titel "typo"
after=$("$SISCTL" -o json write ls "Hall A" | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["writes"]))')
[ "$before" = "$after" ] || fail "an unknown metadata name was queued ($before -> $after)"
pass "an unknown metadata name is exit 2 and queues nothing"

expect 2 reboot "Hall A" </dev/null
pass "reboot without --yes is refused off a terminal"

expect 9 --host "unix://$work/nobody.sock" health
pass "nothing listening is exit 9"

expect 0 -o json catalog ops
echo "$out" > "$work/ops.json"

# MCP: initialize, list, call, over stdio.
mcp_out=$(python3 - "$SISCTL" <<'PY'
import json, subprocess, sys
p = subprocess.Popen([sys.argv[1], "mcp", "--read-only"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
def send(msg):
    p.stdin.write(json.dumps(msg) + "\n"); p.stdin.flush()
def recv():
    while True:
        line = p.stdout.readline()
        if not line:
            raise SystemExit("mcp server closed stdout")
        msg = json.loads(line)
        if "id" in msg:
            return msg
send({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"e2e","version":"0"}}})
init = recv()
send({"jsonrpc":"2.0","method":"notifications/initialized"})
send({"jsonrpc":"2.0","id":2,"method":"tools/list"})
tools = recv()["result"]["tools"]
names = sorted(t["name"] for t in tools)
assert "record_start" not in names and "reboot" not in names, names
assert all(t["annotations"]["readOnlyHint"] for t in tools), "read-only exposes a write"
send({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"read_field","arguments":{"target":"Hall A","field":"RUNNING_STATE"}}})
res = recv()["result"]
assert not res.get("isError"), res
assert res["structuredContent"]["device"] == "Hall A", res
send({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"read_field","arguments":{"target":"Nowhere","field":"RUNNING_STATE"}}})
res = recv()["result"]
assert res.get("isError") and res["structuredContent"]["exit_code"] == 3, res
p.stdin.close(); p.wait(timeout=10)
print(len(names))
PY
) || fail "mcp session"
pass "mcp --read-only: $mcp_out tools, a call, and a tool error"

# `sisctl direct` hands its arguments to sisctl-direct, found beside sisctl,
# which dials the simulated recorders itself, over SSH and with no server.
# The inventory names addresses the server is redirected from, so the direct
# run gets a copy pointing at the simulator's ports.
python3 - "$work/inventory.yaml" "$work/direct.yaml" "$dev_base" <<'PY'
import sys
src, dst, base = sys.argv[1], sys.argv[2], int(sys.argv[3])
text = open(src).read()
for i, host in enumerate(["10.0.150.1", "10.0.150.2"]):
    text = text.replace(f"host: {host}", f"host: 127.0.0.1\n      port: {base + i}")
open(dst, "w").write(text)
PY
expect 0 direct --config "$work/direct.yaml" query "Hall B" firmware
[ -n "$out" ] || fail "sisctl direct printed nothing"
pass "sisctl direct reads a recorder over SSH ($out)"
expect 0 --host "$unix" -q direct --config "$work/direct.yaml" ids
[ "$out" = "$(printf 'Hall A\nHall B')" ] || fail "sisctl direct ids: $out"
pass "sisctl options before direct are not passed on"

if [ -n "${PYTHON:-}" ]; then
  SISMATIC_E2E_HOST="$unix" SISMATIC_E2E_OPS="$work/ops.json" \
    "$PYTHON" -m pytest -q "${SDK_TESTS:?SDK_TESTS must name the SDK tests directory}" -m live \
    || fail "python sdk live tests"
  pass "python sdk live tests"
fi
echo "all end-to-end checks passed"
