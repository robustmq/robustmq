# 跨协议（MQTT → Kafka）全链路可观测性

本文说明如何通过 Prometheus 指标与 Grafana 大盘观察「MQTT 写入 → 共享存储 → Kafka 消费」这条链路。

## 指标

### Kafka（新增）

| 指标 | 类型 | 标签 | 说明 |
|------|------|------|------|
| `kafka_requests_total` | counter | `api`（`produce` / `fetch`） | Kafka 请求总数 |
| `kafka_request_errors_total` | counter | `api` | 返回错误（任一分区 error_code != 0）的请求数 |
| `kafka_request_bytes_total` | counter | `api` | 请求载荷字节数（Produce 请求体 / Fetch 响应体） |
| `kafka_request_duration_ms` | histogram | `api` | 请求处理耗时（毫秒） |

### MQTT / 存储（已有）

- `mqtt_messages_received`、`mqtt_messages_sent`、`mqtt_message_bytes_received`、`mqtt_message_bytes_sent`
- `storage_engine_ops{operation="write"}`、`storage_engine_ops_fail`、`storage_engine_ops_duration_ms`

## Grafana 大盘

导入 [`grafana/robustmq-cross-protocol.json`](../../../grafana/robustmq-cross-protocol.json)，数据源变量 `DS_PROMETHEUS` 选择 Prometheus 即可。面板包含：

- MQTT 写入速率与 Kafka Fetch 速率对照
- 共享存储写入 ops 与 P99 延迟
- Kafka Produce/Fetch 速率、错误率、P99 耗时
- Kafka 处理字节速率（`Bps`）

## 排查思路

1. MQTT 写入速率正常、Kafka Fetch 速率为 0：检查 Kafka 消费端与 topic 分区分配；
2. Kafka Fetch 错误率升高：查看 broker 日志中 `Kafka Fetch ...` 告警，确认 topic/分区是否存在；
3. 存储写入 P99 升高：结合 `storage_engine_ops_fail` 与节点 IO 判断是否存储瓶颈；
4. 写入速率与 Fetch 速率长期不匹配：检查 Kafka consumer lag 与 `max_fetch_bytes` 配置。
