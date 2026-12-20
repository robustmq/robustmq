# MQTT Soak Test

This page explains how to run a long-running MQTT publish/subscribe/connection stability test with `scripts/mqtt-soak.sh` and record memory, connection count and latency curves.

## 1. What the Script Does

The script runs three sustained loads and periodically samples broker metrics:

| Load | Bench subcommand | Default size |
|------|------------------|--------------|
| Publish | `cli-bench mqtt pub` (`soak/%i`, 100ms interval) | 10 clients |
| Subscribe | `cli-bench mqtt sub` (`soak/#`) | 5 clients |
| Held connections | `cli-bench mqtt conn --mode hold` | 100 connections |

Each sample writes one CSV row (`<out>/sample.csv`):

```text
ts,elapsed_s,broker_rss_kb,mqtt_connections,bench_procs
```

- `broker_rss_kb`: sum of RSS over all `broker-server` processes (KiB)
- `mqtt_connections`: current connection count reported by `/api/mqtt/monitor/data?data_type=connection_num`
- `bench_procs`: number of still-running bench processes (catches unexpected client exits)

The script also keeps `pub.json` / `sub.json` / `conn.json`, containing per-second throughput, success rate and latency percentiles (p50 / p95 / p99 / p999 / max).

## 2. Preparation

Build the bench binary (the script prefers `./target/release/cli-bench`, then `./target/debug/cli-bench`):

```bash
cargo build --release --package cmd --bin cli-bench
```

Start the broker (standalone or cluster) and verify it accepts connections, for example:

```bash
./target/release/broker-server --conf config/server.toml
```

## 3. Running

Default duration is 24 hours (`DURATION_SECS=86400`):

```bash
# 3-day soak
DURATION_SECS=259200 SAMPLE_INTERVAL_SECS=60 ./scripts/mqtt-soak.sh

# Quick smoke (60 seconds)
DURATION_SECS=60 SAMPLE_INTERVAL_SECS=10 ./scripts/mqtt-soak.sh 60
```

Common environment variables:

| Variable | Default | Description |
|----------|---------|-------------|
| `DURATION_SECS` / first argument | `86400` | Duration in seconds |
| `SAMPLE_INTERVAL_SECS` | `30` | Sampling period in seconds |
| `HOST` / `PORT` | `127.0.0.1` / `1883` | Broker address |
| `ADMIN_URL` | `http://127.0.0.1:58080` | Admin API base URL |
| `MQTT_USERNAME` / `MQTT_PASSWORD` | `admin` / `robustmq` | Connection credentials |
| `PUB_CLIENTS` / `SUB_CLIENTS` / `CONN_CLIENTS` | `10` / `5` / `100` | Clients per load type |
| `MESSAGE_INTERVAL_MS` | `100` | Per-publisher send interval |
| `QOS` / `MQTT_VERSION` | `0` / `4` | QoS and protocol version (4=3.1.1, 5=5.0) |
| `OUT_DIR` | `./data/soak` | Output directory |
| `ROBUST_BENCH` | auto-detect | Path to `cli-bench` |

## 4. Reading Results

```bash
# RSS and connection curves
column -s, -t < data/soak/sample.csv | less

# Latest publish / subscribe latency line
tail -5 data/soak/pub.json
tail -5 data/soak/sub.json
```

What to check:

- Broker RSS is stable over the run (excluding short-term jitter, no steady linear growth);
- `mqtt_connections` matches the expected client count and does not leak slowly;
- `bench_procs` stays at 3 (no bench process exited unexpectedly);
- publish / subscribe `failed` stays at 0 and p99 latency remains stable.

> Run the load generator on a separate machine from the broker and scrape Prometheus metrics at the same time for cross-checking.
