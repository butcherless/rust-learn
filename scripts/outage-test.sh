#!/usr/bin/env bash
# escrutinio-servicio through PostgreSQL outages: the whole load in one minute, with PostgreSQL
# stopped for 20 s and then frozen for 15 s. It passes if the API answers 503 during each outage and
# 200 afterwards, the service retries instead of ending, and the totals are exact.
#
# Needs Docker, curl, jq and the simulator data (apps/escrutinio-simulador/datos). It starts the
# containers of compose/escrutinio.yaml and removes them, with their data, at the end, so it refuses
# to run if they already exist.
#
# Run it from anywhere: ./scripts/outage-test.sh (about 3 minutes)
set -euo pipefail

cd "$(dirname "$0")/.."

readonly PORT=18080
readonly DATA=apps/escrutinio-simulador/datos
# The official totals without the 4 rejected stations of León.
readonly EXPECTED='{"stations":60310,"possible":60310,"complete":true,"rejected":4,"voters":24742466,"census":35140508,"complete_provinces":52}'

dc() { docker compose -f compose/escrutinio.yaml "$@"; }

refuse() {
  echo "outage-test: $1" >&2
  exit 2
}

[ -d "$DATA" ] || refuse "there is no simulator data in $DATA"
existing=$(dc ps -a -q)
[ -z "$existing" ] || refuse "the compose containers exist, and this test would remove their data"
if curl -s -o /dev/null -m 2 "localhost:$PORT"; then
  refuse "port $PORT is in use"
fi

for app in escrutinio-servicio escrutinio-simulador; do
  cargo build --release --locked --manifest-path "apps/$app/Cargo.toml"
done

log=$(mktemp -t outage-test.XXXXXX)
service=""
simulator=""

cleanup() {
  [ -z "$simulator" ] || kill "$simulator" 2>/dev/null || true
  [ -z "$service" ] || kill "$service" 2>/dev/null || true
  dc down -v >/dev/null 2>&1 || true
}
trap cleanup EXIT

fail() {
  echo "FAILED: $1" >&2
  echo "The end of the service log ($log):" >&2
  tail -n 20 "$log" >&2
  exit 1
}

snapshots() { curl -s -m 20 "localhost:$PORT/snapshots"; }

expect_status() {
  local status
  status=$(curl -s -o /dev/null -m 20 -w '%{http_code}' "localhost:$PORT/snapshots" || true)
  [ "$status" = "$1" ] || fail "expected status $1 $2, got $status"
  echo "  GET /snapshots $2: $status"
}

stations() { snapshots | jq '.total.stations' || echo '?'; }

summary() {
  snapshots | jq -c '{stations: .total.stations, possible: .total.possible,
    complete: .total.complete, rejected: .total.rejected, voters: .total.voters,
    census: ([.provinces[].census] | add),
    complete_provinces: ([.provinces[] | select(.complete)] | length)}' || true
}

dc up -d --wait
apps/escrutinio-servicio/target/release/escrutinio-servicio --puerto "$PORT" >"$log" 2>&1 &
service=$!
curl -s -o /dev/null --retry 10 --retry-connrefused --retry-delay 1 "localhost:$PORT/snapshots"
apps/escrutinio-simulador/target/release/escrutinio-simulador --datos "$DATA" --duracion 1m >/dev/null &
simulator=$!

sleep 10
echo "Stations so far: $(stations). Stopping PostgreSQL for 20 s."
dc stop postgres
expect_status 503 "with PostgreSQL stopped"
sleep 20
dc up -d --wait postgres
expect_status 200 "after starting it again"
sleep 8

echo "Stations so far: $(stations). Freezing PostgreSQL for 15 s."
dc pause postgres
expect_status 503 "with PostgreSQL frozen"
sleep 10
dc unpause postgres
expect_status 200 "after unfreezing it"

wait "$simulator" || fail "the simulator failed"
simulator=""
echo "The simulator has finished; waiting for the service to catch up."
result=""
for _ in $(seq 60); do
  kill -0 "$service" 2>/dev/null || fail "the service ended"
  result=$(summary)
  [ "$result" = "$EXPECTED" ] && break
  sleep 2
done

[ "$result" = "$EXPECTED" ] || fail "wrong totals: $result"
grep -q 'reintento en' "$log" || fail "the outages did not reach the writer: nothing was retried"
echo "PASSED: $result"
rm -f "$log"
