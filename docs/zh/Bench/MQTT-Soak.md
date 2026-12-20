# MQTT 长稳测试

本文说明如何用 `scripts/mqtt-soak.sh` 对 RobustMQ 做长时间的发布 / 订阅 / 连接稳定性验证，并记录内存、连接数和延迟曲线。

## 1. 脚本做了什么

脚本启动三类持续负载并周期采样 Broker 指标：

| 负载 | 工具子命令 | 默认规模 |
|------|------------|----------|
| 发布 | `cli-bench mqtt pub`（`soak/%i`，间隔 100ms） | 10 客户端 |
| 订阅 | `cli-bench mqtt sub`（`soak/#`） | 5 客户端 |
| 保持连接 | `cli-bench mqtt conn --mode hold` | 100 连接 |

每个采样周期写入一行 CSV（`<out>/sample.csv`）：

```text
ts,elapsed_s,broker_rss_kb,mqtt_connections,bench_procs
```

- `broker_rss_kb`：所有 `broker-server` 进程 RSS 之和（KiB）
- `mqtt_connections`：管理接口 `/api/mqtt/monitor/data?data_type=connection_num` 上报的当前连接数
- `bench_procs`：仍在运行的压测进程数（用于发现压测客户端异常退出）

同时会保留 `pub.json` / `sub.json` / `conn.json`，其中包含逐秒吞吐、成功率与延迟分位（p50 / p95 / p99 / p999 / max）。

## 2. 准备

构建压测二进制（脚本会优先使用 `./target/release/cli-bench`，其次 `./target/debug/cli-bench`）：

```bash
cargo build --release --package cmd --bin cli-bench
```

启动 Broker（单机或集群）后确认能正常连接，例如：

```bash
./target/release/broker-server --conf config/server.toml
```

## 3. 运行

最长运行 24 小时（默认 `DURATION_SECS=86400`）：

```bash
# 3 天长稳
DURATION_SECS=259200 SAMPLE_INTERVAL_SECS=60 ./scripts/mqtt-soak.sh

# 快速冒烟（60 秒）
DURATION_SECS=60 SAMPLE_INTERVAL_SECS=10 ./scripts/mqtt-soak.sh 60
```

常用环境变量：

| 变量 | 默认值 | 说明 |
|------|--------|------|
| `DURATION_SECS` / 第一个参数 | `86400` | 持续运行时长（秒） |
| `SAMPLE_INTERVAL_SECS` | `30` | 采样周期（秒） |
| `HOST` / `PORT` | `127.0.0.1` / `1883` | Broker 地址 |
| `ADMIN_URL` | `http://127.0.0.1:58080` | 管理接口地址 |
| `MQTT_USERNAME` / `MQTT_PASSWORD` | `admin` / `robustmq` | 连接凭据 |
| `PUB_CLIENTS` / `SUB_CLIENTS` / `CONN_CLIENTS` | `10` / `5` / `100` | 各类负载的连接数 |
| `MESSAGE_INTERVAL_MS` | `100` | 单发布客户端发包间隔 |
| `QOS` / `MQTT_VERSION` | `0` / `4` | QoS 等级与协议版本（4=3.1.1，5=5.0） |
| `OUT_DIR` | `./data/soak` | 结果输出目录 |
| `ROBUST_BENCH` | 自动探测 | 指定 `cli-bench` 路径 |

## 4. 结果观察

```bash
# 查看 RSS 与连接数曲线
column -s, -t < data/soak/sample.csv | less

# 查看发布 / 订阅延迟分位的最新一行
tail -5 data/soak/pub.json
tail -5 data/soak/sub.json
```

验收时关注：

- Brokers RSS 在长时间运行后是否稳定（排除短时波动后无持续线性增长）；
- `mqtt_connections` 是否与预期客户端数一致、无缓慢泄漏；
- `bench_procs` 是否始终为 3（压测进程未异常退出）；
- 发布 / 订阅 `failed` 是否保持为 0，p99 延迟是否稳定。

> 建议在压测机与 Broker 分离的环境运行，并同时采集 Broker 的 Prometheus 指标，用于交叉核对。
