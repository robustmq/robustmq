#!/bin/bash
# Copyright 2023 RobustMQ Team
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     http://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.
#
# Long-running MQTT stability (soak) test.
#
# Drives publish / subscribe / held-connection load with `cli-bench` for the
# configured duration and records a periodic sample of:
#   - elapsed seconds
#   - broker RSS (sum over broker-server processes, KiB)
#   - MQTT connection count reported by the admin API
#   - number of running bench processes
#
# Usage:
#   scripts/mqtt-soak.sh [duration_secs]
#
# Environment overrides:
#   DURATION_SECS=86400          # run time in seconds (default 24h)
#   SAMPLE_INTERVAL_SECS=30      # sample period
#   HOST=127.0.0.1 PORT=1883
#   ADMIN_URL=http://127.0.0.1:58080
#   PUB_CLIENTS=10 SUB_CLIENTS=5 CONN_CLIENTS=100
#   MESSAGE_INTERVAL_MS=100 QOS=0 MQTT_VERSION=4
#   ROBUST_BENCH=./target/release/cli-bench
#   OUT_DIR=./data/soak
#
# Results are written to "$OUT_DIR/sample.csv" plus the bench JSON reports
# (pub.json, sub.json, conn.json).

set -u

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$ROOT_DIR" || exit 1

DURATION_SECS="${1:-${DURATION_SECS:-86400}}"
SAMPLE_INTERVAL_SECS="${SAMPLE_INTERVAL_SECS:-30}"
HOST="${HOST:-127.0.0.1}"
PORT="${PORT:-1883}"
ADMIN_URL="${ADMIN_URL:-http://127.0.0.1:58080}"
PUB_CLIENTS="${PUB_CLIENTS:-10}"
SUB_CLIENTS="${SUB_CLIENTS:-5}"
CONN_CLIENTS="${CONN_CLIENTS:-100}"
MESSAGE_INTERVAL_MS="${MESSAGE_INTERVAL_MS:-100}"
QOS="${QOS:-0}"
MQTT_VERSION="${MQTT_VERSION:-4}"
OUT_DIR="${OUT_DIR:-./data/soak}"

if [ -n "${ROBUST_BENCH:-}" ]; then
    BENCH="$ROBUST_BENCH"
elif [ -x ./target/release/cli-bench ]; then
    BENCH=./target/release/cli-bench
elif [ -x ./target/debug/cli-bench ]; then
    BENCH=./target/debug/cli-bench
else
    echo "cli-bench binary not found; build it first:"
    echo "  cargo build --release --package cmd --bin cli-bench"
    exit 1
fi

mkdir -p "$OUT_DIR"
CSV_FILE="$OUT_DIR/sample.csv"
echo "ts,elapsed_s,broker_rss_kb,mqtt_connections,bench_procs" > "$CSV_FILE"

MQTT_USERNAME="${MQTT_USERNAME:-admin}"
MQTT_PASSWORD="${MQTT_PASSWORD:-robustmq}"

PIDS=()
cleanup() {
    echo
    echo "Stopping soak test..."
    for pid in "${PIDS[@]:-}"; do
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    done
    echo "Done. Samples: $CSV_FILE"
}
trap cleanup EXIT INT TERM

echo "Starting MQTT soak test for ${DURATION_SECS}s"
echo "  target:     $HOST:$PORT"
echo "  bench:      $BENCH"
echo "  clients:    pub=$PUB_CLIENTS sub=$SUB_CLIENTS conn=$CONN_CLIENTS qos=$QOS"
echo "  output:     $OUT_DIR"

"$BENCH" mqtt pub \
    --host "$HOST" --port "$PORT" \
    --count "$PUB_CLIENTS" \
    --topic "soak/%i" \
    --message-interval-ms "$MESSAGE_INTERVAL_MS" \
    --qos "$QOS" \
    --mqtt-version "$MQTT_VERSION" \
    --duration-secs "$DURATION_SECS" \
    --output json --username "$MQTT_USERNAME" --password "$MQTT_PASSWORD" > "$OUT_DIR/pub.json" 2>&1 &
PIDS+=($!)

"$BENCH" mqtt sub \
    --host "$HOST" --port "$PORT" \
    --count "$SUB_CLIENTS" \
    --topic "soak/#" \
    --qos "$QOS" \
    --mqtt-version "$MQTT_VERSION" \
    --duration-secs "$DURATION_SECS" \
    --output json --username "$MQTT_USERNAME" --password "$MQTT_PASSWORD" > "$OUT_DIR/sub.json" 2>&1 &
PIDS+=($!)

"$BENCH" mqtt conn \
    --host "$HOST" --port "$PORT" \
    --count "$CONN_CLIENTS" \
    --concurrency 100 \
    --mode hold \
    --hold-secs "$DURATION_SECS" \
    --mqtt-version "$MQTT_VERSION" \
    --output json --username "$MQTT_USERNAME" --password "$MQTT_PASSWORD" > "$OUT_DIR/conn.json" 2>&1 &
PIDS+=($!)

broker_rss_kb() {
    ps -axo rss=,command= 2>/dev/null \
        | grep '[b]roker-server' \
        | awk '{sum += $1} END {print sum + 0}'
}

mqtt_connections() {
    local body
    body=$(curl -s -m 5 "$ADMIN_URL/api/mqtt/monitor/data?data_type=connection_num" 2>/dev/null) || {
        echo "-"
        return
    }
    if command -v python3 >/dev/null 2>&1; then
        echo "$body" | python3 -c '
import json, sys
try:
    data = json.load(sys.stdin).get("data") or []
    values = [int(x.get("value", 0)) for x in data if isinstance(x, dict)]
    print(max(values) if values else "-")
except Exception:
    print("-")
' 2>/dev/null || echo "-"
    else
        echo "$body" | grep -o '"value":[0-9]*' | tail -1 | cut -d: -f2
    fi
}

START_TS=$(date +%s)
while true; do
    now=$(date +%s)
    elapsed=$((now - START_TS))
    if [ "$elapsed" -ge "$DURATION_SECS" ]; then
        break
    fi

    rss=$(broker_rss_kb)
    conns=$(mqtt_connections)
    alive=0
    for pid in "${PIDS[@]}"; do
        if kill -0 "$pid" 2>/dev/null; then
            alive=$((alive + 1))
        fi
    done
    echo "$(date -u +%Y-%m-%dT%H:%M:%SZ),$elapsed,$rss,$conns,$alive" >> "$CSV_FILE"
    echo "[soak] elapsed=${elapsed}s rss=${rss}KB connections=${conns} bench_procs=${alive}"

    if [ "$alive" -eq 0 ]; then
        echo "[soak] all bench processes exited early"
        break
    fi
    sleep "$SAMPLE_INTERVAL_SECS"
done

wait
echo "Soak test finished. Results in $OUT_DIR"
