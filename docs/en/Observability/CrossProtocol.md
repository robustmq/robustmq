# Cross-Protocol (MQTT -> Kafka) End-to-End Observability

This page explains how to observe the "MQTT write -> shared storage -> Kafka consume" path with Prometheus metrics and Grafana.

## Metrics

### Kafka (new)

| Metric | Type | Labels | Description |
|--------|------|--------|-------------|
| `kafka_requests_total` | counter | `api` (`produce` / `fetch`) | Total Kafka requests handled |
| `kafka_request_errors_total` | counter | `api` | Requests where any partition returned an error code |
| `kafka_request_bytes_total` | counter | `api` | Request payload bytes (Produce request / Fetch response) |
| `kafka_request_duration_ms` | histogram | `api` | Request handling duration in milliseconds |

### MQTT / Storage (existing)

- `mqtt_messages_received`, `mqtt_messages_sent`, `mqtt_message_bytes_received`, `mqtt_message_bytes_sent`
- `storage_engine_ops{operation="write"}`, `storage_engine_ops_fail`, `storage_engine_ops_duration_ms`

## Grafana Dashboard

Import [`grafana/robustmq-cross-protocol.json`](../../../grafana/robustmq-cross-protocol.json) and select the Prometheus data source for the `DS_PROMETHEUS` variable. Panels cover:

- MQTT write rate vs Kafka Fetch rate
- Shared storage write ops and P99 latency
- Kafka Produce/Fetch rate, error rate and P99 duration
- Kafka payload bytes rate (`Bps`)

## Troubleshooting

1. MQTT write rate normal but Kafka Fetch rate is 0: check the consumer and topic partition assignment;
2. Rising Kafka Fetch errors: inspect `Kafka Fetch ...` warnings in broker logs and confirm the topic/partition exists;
3. Rising storage write P99: correlate with `storage_engine_ops_fail` and node IO;
4. Sustained gap between write and Fetch rates: inspect Kafka consumer lag and `max_fetch_bytes`.
