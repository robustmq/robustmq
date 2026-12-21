# Cluster Management HTTP API

> This document describes HTTP API interfaces related to cluster configuration and management. For general information, please refer to [COMMON.md](COMMON.md).

## Common Response Format

All interfaces return a unified JSON response structure:

**Success Response**:
```json
{
  "code": 0,
  "data": "...",
  "error": null
}
```

**Error Response**:
```json
{
  "code": 100,
  "data": "",
  "error": "error message"
}
```

---

## Cluster Configuration Management

### 1. Get Cluster Configuration

- **Endpoint**: `GET /api/cluster/config/get`
- **Description**: Get the complete `BrokerConfig` of a specific Broker node. Requests are routed to the target node via `broker_id`. If omitted, the local node's configuration is returned.

**Request Parameters** (Query):

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `broker_id` | uint64 | No | Target Broker node ID. If not provided, returns the local node's config |

**Behavior**:
- Without `broker_id`: returns the local node's configuration directly
- With `broker_id`: looks up the node's `http_addr` from the broker cache, forwards the request to that node, and returns its configuration
- Returns an error if `broker_id` does not exist or the node has no registered `http_addr`

**Request Examples**:
```http
# Get local node config
GET /api/cluster/config/get

# Get config for broker_id=2
GET /api/cluster/config/get?broker_id=2
```

**Response Example**:
```json
{
  "code": 0,
  "data": {
    "cluster_name": "robust_mq_cluster_default",
    "broker_id": 1,
    "broker_ip": "192.168.1.100",
    "roles": ["broker", "meta"],
    "grpc_port": 1228,
    "http_port": 58080,
    "meta_addrs": {
      "1": "127.0.0.1:1228"
    },
    "log": {
      "log_path": "./logs",
      "log_config": "./config/broker-tracing.toml"
    },
    "runtime": {
      "server_worker_threads": 0,
      "channels_per_address": 10,
      "pprof_enable": false,
      "default_topic_partition_num": 3,
      "default_topic_replica_num": 2
    },
    "broker_network": {
      "accept_thread_num": 8,
      "handler_thread_num": 32,
      "queue_size": 1000,
      "tls_cert": "./config/certs/cert.pem",
      "tls_key": "./config/certs/key.pem"
    },
    "rocksdb": {
      "data_path": "./data",
      "max_open_files": 10000
    },
    "llm_client": null,
    "cluster_limit": {
      "max_network_connection": 100000000,
      "max_network_connection_rate": 10000,
      "max_admin_http_uri_rate": 50
    },
    "meta_runtime": {
      "heartbeat_timeout_ms": 30000,
      "heartbeat_check_time_ms": 1000,
      "raft_write_timeout_sec": 30,
      "offset_raft_group_num": 1,
      "data_raft_group_num": 1,
      "meta_worker_threads": 0
    },
    "storage_runtime": {
      "tcp_port": 1779,
      "max_segment_size": 1073741824,
      "io_thread_num": 8,
      "data_path": [],
      "offset_enable_cache": true
    },
    "mqtt_runtime": {
      "broker_worker_threads": 0,
      "server": {
        "tcp_port": 1883,
        "tls_port": 1885,
        "websocket_port": 8083,
        "websockets_port": 8085,
        "quic_port": 9083
      },
      "keep_alive": {
        "enable": true,
        "default_time": 180,
        "max_time": 3600,
        "default_timeout": 2
      },
      "auth": {
        "default_user": "admin",
        "default_password": "robustmq",
        "durable_sessions_enable": false,
        "secret_free_login": false,
        "is_self_protection_status": false
      },
      "offline_message": {
        "enable": true,
        "expire_ms": 0,
        "max_messages_num": 0
      },
      "slow_subscribe": {
        "enable": false,
        "record_time": 1000,
        "delay_type": "Whole"
      },
      "flapping_detect": {
        "enable": false,
        "window_time": 1,
        "max_client_connections": 15,
        "ban_time": 5
      },
      "protocol": {
        "max_session_expiry_interval": 1800,
        "default_session_expiry_interval": 30,
        "topic_alias_max": 65535,
        "max_packet_size": 10485760,
        "receive_max": 65535,
        "max_message_expiry_interval": 3600,
        "client_pkid_persistent": false
      },
      "schema": {
        "enable": true,
        "strategy": "ALL",
        "failed_operation": "Discard",
        "echo_log": true,
        "log_level": "info"
      },
      "system_monitor": {
        "enable": false,
        "os_cpu_high_watermark": 70.0,
        "os_memory_high_watermark": 80.0,
        "system_topic_interval_ms": 60000
      },
      "limit": {
        "cluster": {
          "max_connections_per_node": 10000000,
          "max_connection_rate": 100000,
          "max_topics": 5000000,
          "max_sessions": 50000000,
          "max_publish_rate": 10000
        },
        "tenant": {
          "max_connections_per_node": 1000000,
          "max_connection_rate": 10000,
          "max_topics": 500000,
          "max_sessions": 5000000,
          "max_publish_rate": 10000
        }
      }
    },
    "admin": {
      "username": "admin",
      "password": "admin",
      "jwt_secret": "robustmq-change-me-in-production",
      "token_ttl_hours": 8
    }
  },
  "error": null
}
```

---

### 2. Set Cluster Configuration

- **Endpoint**: `POST /api/cluster/config/set`
- **Description**: Persist a cluster configuration value in Meta storage and apply it to the current Broker's in-memory configuration. The runtime effect and propagation behavior depend on the `config_type` and the components that consume it. The Broker startup loader currently restores `MqttProtocol`, `MqttSlowSubscribeConfig`, `MqttFlappingDetect`, `MqttOfflineMessage`, `MqttSchema`, `MqttSystemMonitor`, and `KafkaDynamic`; it does not restore `MqttLimit`, `ClusterLimit`, or `MetaRuntime` into `NodeCacheManager`.
- **Request Parameters**:

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `config_type` | string | Yes | Configuration type, see options below |
| `config` | string | Yes | JSON string of the corresponding configuration type |

`config_type` options and their `config` field structure:

---

#### `MqttSlowSubscribeConfig` — Slow Subscribe Detection

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `enable` | bool | `false` | Whether to enable |
| `record_time` | u64 | `1000` | Slow subscribe threshold (ms); subscriptions exceeding this time are recorded |
| `delay_type` | string | `"CreateTime"` | Delay measurement method: `"CreateTime"` or `"PublishTime"` |

```json
{
  "config_type": "MqttSlowSubscribeConfig",
  "config": "{\"enable\":true,\"record_time\":500,\"delay_type\":\"CreateTime\"}"
}
```

---

#### `MqttFlappingDetect` — Connection Flapping Detection

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `enable` | bool | `false` | Whether to enable |
| `window_time` | u32 | `60` | Detection window duration (seconds) |
| `max_client_connections` | u64 | `5` | Maximum allowed connections in the window; exceeding this triggers a ban |
| `ban_time` | u32 | `300` | Ban duration (seconds) |

```json
{
  "config_type": "MqttFlappingDetect",
  "config": "{\"enable\":true,\"window_time\":60,\"max_client_connections\":5,\"ban_time\":300}"
}
```

---

#### `MqttProtocol` — MQTT Protocol Parameters

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `max_session_expiry_interval` | u32 | `2592000` | Maximum session expiry interval (seconds) |
| `default_session_expiry_interval` | u32 | `3600` | Default session expiry interval (seconds) |
| `topic_alias_max` | u16 | `65535` | Maximum number of topic aliases |
| `max_packet_size` | u32 | `10485760` | Maximum packet size (bytes, default 10 MB) |
| `receive_max` | u16 | `65535` | Receive window size |
| `max_message_expiry_interval` | u64 | `86400` | Maximum message expiry interval (seconds) |
| `client_pkid_persistent` | bool | `false` | Whether to persist client Packet IDs |

```json
{
  "config_type": "MqttProtocol",
  "config": "{\"max_session_expiry_interval\":2592000,\"default_session_expiry_interval\":3600,\"topic_alias_max\":65535,\"max_packet_size\":10485760,\"receive_max\":65535,\"max_message_expiry_interval\":86400,\"client_pkid_persistent\":false}"
}
```

---

#### `MqttOfflineMessage` — Offline Messages

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `enable` | bool | `false` | Whether to enable |
| `expire_ms` | u32 | `86400000` | Offline message expiry time (ms) |
| `max_messages_num` | u32 | `1000` | Maximum offline messages stored per client |

```json
{
  "config_type": "MqttOfflineMessage",
  "config": "{\"enable\":true,\"expire_ms\":86400000,\"max_messages_num\":1000}"
}
```

---

#### `MqttSystemMonitor` — System Monitor

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `enable` | bool | `false` | Whether to enable system monitoring |
| `os_cpu_high_watermark` | f32 | `70.0` | CPU usage high watermark (percentage, 0~100) |
| `os_memory_high_watermark` | f32 | `80.0` | Memory usage high watermark (percentage, 0~100) |
| `system_topic_interval_ms` | u64 | `60000` | System topic publish interval (ms) |

```json
{
  "config_type": "MqttSystemMonitor",
  "config": "{\"enable\":true,\"os_cpu_high_watermark\":70.0,\"os_memory_high_watermark\":80.0,\"system_topic_interval_ms\":60000}"
}
```

---

#### `MqttSchema` — Schema Validation

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `enable` | bool | `false` | Whether to enable schema validation |
| `strategy` | string | `"Forward"` | Validation strategy: `"Forward"` (pass-through) or `"Strict"` |
| `failed_operation` | string | `"Disconnect"` | Action on validation failure: `"Disconnect"` or `"Ignore"` |
| `echo_log` | bool | `false` | Whether to log schema validation results |
| `log_level` | string | `"info"` | Log level |

```json
{
  "config_type": "MqttSchema",
  "config": "{\"enable\":true,\"strategy\":\"Strict\",\"failed_operation\":\"Disconnect\",\"echo_log\":false,\"log_level\":\"info\"}"
}
```

---

#### `MqttLimit` — MQTT Rate Limits

| Field | Type | Description |
|-------|------|-------------|
| `cluster` | object | Cluster-level limits, see `LimitQuota` |
| `tenant` | object | Tenant default limits, see `LimitQuota` |

**`LimitQuota` fields**:

| Field | Type | Description |
|-------|------|-------------|
| `max_connections_per_node` | u64 | Maximum connections per node |
| `max_connection_rate` | u32 | Maximum connection rate (connections/second) |
| `max_topics` | u64 | Maximum number of topics |
| `max_sessions` | u64 | Maximum number of sessions |
| `max_publish_rate` | u32 | Maximum publish rate (messages/second) |

```json
{
  "config_type": "MqttLimit",
  "config": "{\"cluster\":{\"max_connections_per_node\":10000000,\"max_connection_rate\":100000,\"max_topics\":5000000,\"max_sessions\":50000000,\"max_publish_rate\":10000},\"tenant\":{\"max_connections_per_node\":1000000,\"max_connection_rate\":10000,\"max_topics\":500000,\"max_sessions\":5000000,\"max_publish_rate\":10000}}"
}
```

---

#### `ClusterLimit` — Cluster Access Limits

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `max_network_connection` | u64 | `100000000` | Maximum total network connections |
| `max_network_connection_rate` | u32 | `10000` | Maximum network connection rate (connections/second) |
| `max_connection_per_ip` | u64 | `5000` | Maximum concurrent connections from one IP address |
| `max_admin_http_uri_rate` | u32 | `50` | Maximum Admin HTTP request rate (requests/second) |

```json
{
  "config_type": "ClusterLimit",
  "config": "{\"max_network_connection\":100000000,\"max_network_connection_rate\":10000,\"max_connection_per_ip\":5000,\"max_admin_http_uri_rate\":50}"
}
```

---

#### `MetaRuntime` — Meta Service Runtime Settings

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `heartbeat_timeout_ms` | u64 | `30000` | Broker heartbeat timeout (ms) |
| `heartbeat_check_time_ms` | u64 | `1000` | Meta heartbeat check interval (ms) |
| `raft_write_timeout_sec` | u64 | `30` | Raft write timeout (seconds) |
| `offset_raft_group_num` | u32 | `1` | Number of offset Raft groups |
| `data_raft_group_num` | u32 | `1` | Number of data Raft groups |
| `group_offset_expire_sec` | u64 | `604800` | Consumer group offset retention (seconds) |
| `segment_leader_rebalance_interval_ms` | u64 | `60000` | Segment leader rebalance interval (ms) |
| `segment_leader_rebalance_max_moves` | u32 | `50` | Maximum leader moves per rebalance |
| `meta_worker_threads` | usize | `0` (automatic) | Meta runtime worker thread count |

```json
{
  "config_type": "MetaRuntime",
  "config": "{\"heartbeat_timeout_ms\":30000,\"heartbeat_check_time_ms\":1000,\"raft_write_timeout_sec\":30,\"offset_raft_group_num\":1,\"data_raft_group_num\":1,\"group_offset_expire_sec\":604800,\"segment_leader_rebalance_interval_ms\":60000,\"segment_leader_rebalance_max_moves\":50,\"meta_worker_threads\":0}"
}
```

`KafkaDynamic` is also accepted; see [Dynamic Configuration](../RobustMQ-Kafka/Configuration/DynamicConfig.md) for its schema and behavior.

---

- **Response Example**:
```json
{
  "code": 0,
  "data": "success",
  "error": null
}
```

---

## Cluster Information

### 3. Get Cluster Status

- **Endpoint**: `GET /api/info` or `GET /`
- **Description**: Returns cluster runtime status, including version, node list, and Raft group status for each internal group (`mqtt`, `offset`, `meta`).

- **Response Example**:
```json
{
  "code": 0,
  "data": {
    "version": "0.3.0",
    "cluster_name": "robust_mq_cluster_default",
    "start_time": 1738800000,
    "broker_node_list": [],
    "nodes": ["127.0.0.1"],
    "meta": {
      "mqtt": {
        "running_state": { "Ok": null },
        "id": 1,
        "current_term": 1,
        "vote": { "leader_id": { "term": 1, "node_id": 1 }, "committed": true },
        "last_log_index": 30001,
        "last_applied": { "leader_id": { "term": 1, "node_id": 1 }, "index": 30001 },
        "snapshot": { "leader_id": { "term": 1, "node_id": 1 }, "index": 30001 },
        "purged": { "leader_id": { "term": 1, "node_id": 1 }, "index": 30001 },
        "state": "Leader",
        "current_leader": 1,
        "millis_since_quorum_ack": 0,
        "membership_config": {
          "log_id": { "leader_id": { "term": 0, "node_id": 0 }, "index": 0 },
          "membership": {
            "configs": [[1]],
            "nodes": { "1": { "node_id": 1, "rpc_addr": "127.0.0.1:1228" } }
          }
        },
        "replication": { "1": { "leader_id": { "term": 1, "node_id": 1 }, "index": 30001 } }
      },
      "offset": {
        "state": "Leader",
        "current_leader": 1,
        "last_log_index": 1,
        "...": "..."
      },
      "meta": {
        "state": "Leader",
        "current_leader": 1,
        "last_log_index": 42853,
        "...": "..."
      }
    }
  },
  "error": null
}
```

**`data` fields**:

| Field | Type | Description |
|-------|------|-------------|
| `version` | string | Current Broker version |
| `cluster_name` | string | Cluster name |
| `start_time` | u64 | Process start time (Unix seconds) |
| `broker_node_list` | array | List of all Broker nodes in the cluster |
| `nodes` | string[] | Deduplicated list of cluster node IPs |
| `meta` | object | Raft group status map, keyed by group name |

**`meta` keys**:

| Key | Description |
|-----|-------------|
| `mqtt` | MQTT data Raft group status |
| `offset` | Offset data Raft group status |
| `meta` | Metadata Raft group status |

**Per-group status (`MetaStatus`) fields**:

| Field | Type | Description |
|-------|------|-------------|
| `running_state` | object | Runtime health; `{"Ok": null}` means healthy |
| `id` | u64 | Current node ID |
| `current_term` | u64 | Current Raft term |
| `vote` | object | Current vote information |
| `last_log_index` | u64 | Latest log index |
| `last_applied` | object | Log position last applied to the state machine |
| `snapshot` | object/null | Latest snapshot position |
| `purged` | object/null | Oldest log position that has been purged |
| `state` | string | Node role: `Leader`, `Follower`, or `Candidate` |
| `current_leader` | u64 | Current Leader node ID |
| `millis_since_quorum_ack` | u64 | Milliseconds since last quorum acknowledgement |
| `membership_config` | object | Cluster membership configuration |
| `replication` | object | Per-node replication progress (key = node ID) |

---

## Cluster Node Management

### 4. Permanently Remove a Node (Scale-In)

- **Endpoint**: `POST /api/cluster/node/leave`
- **Description**: Permanently removes a node from every Raft group's membership, for **deliberate scale-in / decommissioning**. This is different from a node going temporarily offline (restart, crash) — a temporary outage must **not** call this endpoint; a restarting node recovers on its own and needs no re-join.

- **Important prerequisites & constraints**:
  1. **Stop the process first, then call**: Stop the target node's process before calling. By default, if the target is still alive (still in the broker node list) the request is refused, to avoid orphaning a running node. Pass `force: true` to override.
  2. **Quorum guard**: To keep a majority available, removal is refused when a Raft group has ≤ 2 voters (i.e. at least 3 members are required to remove one; 3→2 is allowed, 2→1 and 1→0 are refused). Enforced on the Meta side.
  3. **Wipe data after removal**: A removed node must have its data directory deleted (`rm -rf <data_path>`) before it can rejoin; otherwise it tries to recover with stale membership and conflicts.
  4. **Idempotent**: If the node is in no group's membership, the call succeeds as a no-op.

- **Request parameters**:

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `node_id` | u64 | Yes | ID of the node to remove (≥ 1) |
| `force` | bool | No | Remove even if the node is still alive, default `false` (a live node is refused) |

- **Request example**:
```bash
# Stop node 3's process first, then remove it
POST /api/cluster/node/leave
Content-Type: application/json

{ "node_id": 3 }

# Force-remove (while the node is still alive)
{ "node_id": 3, "force": true }
```

- **Response example (success)**:
```json
{
  "code": 0,
  "data": "Node 3 removed from the cluster. Wipe its data directory before rejoining as a new node.",
  "error": null
}
```

- **Response example (refused by quorum guard)**:
```json
{
  "code": 1,
  "data": null,
  "error": "[metadata_0] refuse to remove node 2: only 2 voters, removing one would break quorum (need >= 3 voters to safely remove one)"
}
```

---

## BrokerConfig Field Reference

### Base Configuration

| Field | Type | Description |
|-------|------|-------------|
| `cluster_name` | string | Cluster name |
| `broker_id` | u64 | Broker node ID |
| `broker_ip` | string/null | Broker IP address |
| `roles` | string[] | Node roles: `meta`, `broker`, `engine` |
| `grpc_port` | u32 | gRPC service port |
| `http_port` | u32 | HTTP API service port |
| `meta_addrs` | object | Meta node address map (node ID → address) |

> Note: `[prometheus]` and `[pprof]` sections do not exist as separate config — Prometheus metrics are always exposed via `GET /metrics` on the same `http_port`, and pprof profiling is controlled by `runtime.pprof_enable` (see below), with no dedicated port for either. See [Broker Configuration](../Configuration/BROKER.md#10-monitoring-profiling) for details.

### log

| Field | Type | Description |
|-------|------|-------------|
| `log_path` | string | Log output directory |
| `log_config` | string | Log tracing config file path |

### runtime

| Field | Type | Description |
|-------|------|-------------|
| `server_worker_threads` | usize | Server runtime threads (0 = auto, equals CPU core count) |
| `channels_per_address` | usize | Number of gRPC connection channels per address |
| `pprof_enable` | bool | Whether to enable built-in pprof profiling collection |
| `default_topic_partition_num` | u32 | Default number of partitions for new topics |
| `default_topic_replica_num` | u32 | Default number of replicas for new topics |

### broker_network

| Field | Type | Description |
|-------|------|-------------|
| `accept_thread_num` | usize | Number of connection accept threads |
| `handler_thread_num` | usize | Number of message handler threads |
| `queue_size` | usize | Internal queue size |
| `tls_cert` | string | TLS certificate file path (shared by all protocols) |
| `tls_key` | string | TLS private key file path (shared by all protocols) |

### meta_runtime

| Field | Type | Description |
|-------|------|-------------|
| `heartbeat_timeout_ms` | u64 | Heartbeat timeout (ms) |
| `heartbeat_check_time_ms` | u64 | Heartbeat check interval (ms) |
| `raft_write_timeout_sec` | u64 | Raft write timeout (seconds) |
| `offset_raft_group_num` | u32 | Number of Offset Raft shard groups (default 1) |
| `data_raft_group_num` | u32 | Number of data Raft shard groups (default 1) |
| `meta_worker_threads` | usize | Meta runtime worker threads (0 = auto) |

### rocksdb

| Field | Type | Description |
|-------|------|-------------|
| `data_path` | string | RocksDB data directory |
| `max_open_files` | i32 | Maximum open files |

### storage_runtime

| Field | Type | Description |
|-------|------|-------------|
| `tcp_port` | u32 | Storage engine TCP port |
| `max_segment_size` | u32 | Maximum segment file size (bytes) |
| `io_thread_num` | u32 | Number of IO threads |
| `data_path` | string[] | List of data storage paths |
| `offset_enable_cache` | bool | Whether to enable offset cache |

### mqtt_runtime

All MQTT configuration is grouped under `mqtt_runtime`; see [MQTT Configuration](../Configuration/MQTTConfig.md) for the full breakdown. Top-level field:

| Field | Type | Description |
|-------|------|-------------|
| `broker_worker_threads` | usize | Broker runtime worker threads (0 = auto), the MQTT hot-path runtime |

#### mqtt_runtime.server

| Field | Type | Description |
|-------|------|-------------|
| `tcp_port` | u32 | MQTT TCP port |
| `tls_port` | u32 | MQTT TLS port |
| `websocket_port` | u32 | MQTT WebSocket port |
| `websockets_port` | u32 | MQTT WebSocket Secure port |
| `quic_port` | u32 | MQTT QUIC port |

#### mqtt_runtime.keep_alive

| Field | Type | Description |
|-------|------|-------------|
| `enable` | bool | Whether to enable keep-alive detection |
| `default_time` | u16 | Default keep-alive time (seconds) |
| `max_time` | u16 | Maximum keep-alive time (seconds) |
| `default_timeout` | u16 | Timeout multiplier |

#### mqtt_runtime.auth

| Field | Type | Description |
|-------|------|-------------|
| `default_user` | string | Default username |
| `default_password` | string | Default password |
| `durable_sessions_enable` | bool | Session durability marker stored in MQTT connection-event metadata. It does not override Clean Session/Clean Start or Session Expiry; offline-message storage is configured separately. |
| `secret_free_login` | bool | Whether to allow password-free login |
| `is_self_protection_status` | bool | Whether the node is in self-protection mode |

#### mqtt_runtime.offline_message

| Field | Type | Description |
|-------|------|-------------|
| `enable` | bool | Whether to enable offline messages |
| `expire_ms` | u32 | Expiry time (ms), 0 means no expiry |
| `max_messages_num` | u32 | Maximum offline messages per client, 0 means unlimited |

#### mqtt_runtime.slow_subscribe

| Field | Type | Description |
|-------|------|-------------|
| `enable` | bool | Whether to enable slow subscribe detection |
| `record_time` | u64 | Recording threshold (ms) |
| `delay_type` | string | Delay type: `Whole`, `Internal`, `Response` |

#### mqtt_runtime.flapping_detect

| Field | Type | Description |
|-------|------|-------------|
| `enable` | bool | Whether to enable connection flapping detection |
| `window_time` | u32 | Detection window (minutes) |
| `max_client_connections` | u64 | Maximum connections in the window |
| `ban_time` | u32 | Ban duration (minutes) |

#### mqtt_runtime.protocol

| Field | Type | Description |
|-------|------|-------------|
| `max_session_expiry_interval` | u32 | Maximum session expiry interval (seconds) |
| `default_session_expiry_interval` | u32 | Default session expiry interval (seconds) |
| `topic_alias_max` | u16 | Maximum Topic Alias value |
| `max_packet_size` | u32 | Maximum packet size (bytes) |
| `receive_max` | u16 | Receive maximum |
| `max_message_expiry_interval` | u64 | Maximum message expiry interval (seconds) |
| `client_pkid_persistent` | bool | Whether to persist client Packet IDs |

#### mqtt_runtime.schema

| Field | Type | Description |
|-------|------|-------------|
| `enable` | bool | Whether to enable schema validation |
| `strategy` | string | Validation strategy: `ALL`, `Any` |
| `failed_operation` | string | Action on failure: `Discard`, `DisconnectAndDiscard`, `Ignore` |
| `echo_log` | bool | Whether to output validation logs |
| `log_level` | string | Log level |

#### mqtt_runtime.system_monitor

| Field | Type | Description |
|-------|------|-------------|
| `enable` | bool | Whether to enable system monitoring |
| `os_cpu_high_watermark` | f32 | CPU high watermark (percentage) |
| `os_memory_high_watermark` | f32 | Memory high watermark (percentage) |
| `system_topic_interval_ms` | u64 | System topic metrics publish interval (ms) |

### cluster_limit

| Field | Type | Description |
|-------|------|-------------|
| `max_network_connection` | u64 | Maximum total network connections in the cluster |
| `max_network_connection_rate` | u32 | Maximum new connection rate per second in the cluster |
| `max_admin_http_uri_rate` | u32 | Maximum Admin HTTP request rate per second |

### mqtt_runtime.limit

Both `cluster` and `tenant` use the `LimitQuota` structure:

| Field | Type | Description |
|-------|------|-------------|
| `max_connections_per_node` | u64 | Maximum connections per node |
| `max_connection_rate` | u32 | Maximum new connection rate per second |
| `max_topics` | u64 | Maximum number of topics |
| `max_sessions` | u64 | Maximum number of sessions |
| `max_publish_rate` | u32 | Maximum publish rate per second |

### llm_client

Optional configuration; `null` when not set.

| Field | Type | Description |
|-------|------|-------------|
| `platform` | string | LLM platform, e.g. `open_ai`, `anthropic`, `ollama` |
| `model` | string | Model name |
| `token` | string/null | API token (not required for Ollama) |
| `base_url` | string/null | Custom API base URL (must start with `http://` or `https://`) |

---

## Usage Examples

### Get Cluster Configuration
```bash
curl -X GET http://localhost:58080/api/cluster/config/get
```

### Get Cluster Status
```bash
curl -X GET http://localhost:58080/
```

### Set Flapping Detection Configuration
```bash
curl -X POST http://localhost:58080/api/cluster/config/set \
  -H "Content-Type: application/json" \
  -d '{
    "config_type": "MqttFlappingDetect",
    "config": "{\"enable\":true,\"window_time\":2,\"max_client_connections\":20,\"ban_time\":10}"
  }'
```

---

## Tenant Management

A **Tenant** is the core multi-tenancy concept in RobustMQ, providing logical isolation of cluster resources. Use tenants when a single cluster serves multiple business units, multiple environments (dev / staging / prod), or multiple teams.

### 4. List Tenants

- **Endpoint**: `GET /api/cluster/tenant/list`
- **Description**: List all tenants. Supports pagination, sorting, and filtering.
- **Query Parameters**:

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `tenant_name` | string | No | Fuzzy search by tenant name (contains match) |
| `page` | u32 | No | Page number, starting from 1 (default: 1) |
| `limit` | u32 | No | Items per page (default: 100) |
| `sort_field` | string | No | Sort field; supports `tenant_name` |
| `sort_by` | string | No | Sort direction: `asc` or `desc` |

- **Response Example**:
```json
{
  "code": 0,
  "data": {
    "data": [
      {
        "tenant_name": "business-a",
        "desc": "Business A tenant",
        "config": {
          "max_connections_per_node": 10000000,
          "max_create_connection_rate_per_second": 10000,
          "max_topics": 5000000,
          "max_sessions": 50000000,
          "max_publish_rate": 10000
        },
        "create_time": 1738800000
      }
    ],
    "total_count": 1
  },
  "error": null
}
```

- **curl Example**:
```bash
# List all tenants
curl -X GET "http://localhost:58080/api/cluster/tenant/list"

# Fuzzy search tenants with "business" in the name
curl -X GET "http://localhost:58080/api/cluster/tenant/list?tenant_name=business"
```

---

### 5. Create Tenant

- **Endpoint**: `POST /api/cluster/tenant/create`
- **Description**: Create a new tenant.
- **Request Body**:

| Field | Type | Required | Validation | Description |
|-------|------|----------|------------|-------------|
| `tenant_name` | string | Yes | Length 1–128 | Tenant name, must be globally unique |
| `desc` | string | No | Length ≤ 500 | Human-readable description |
| `config` | object | No | - | Tenant resource quota; defaults are used if not set |
| `config.max_connections_per_node` | u64 | No | - | Max connections per node (default: 10000000) |
| `config.max_create_connection_rate_per_second` | u32 | No | - | Max new connection rate per second (default: 10000) |
| `config.max_topics` | u64 | No | - | Max topics (default: 5000000) |
| `config.max_sessions` | u64 | No | - | Max sessions (default: 50000000) |
| `config.max_publish_rate` | u32 | No | - | Max publish rate per second (default: 10000) |

- **Request Example**:
```json
{
  "tenant_name": "business-a",
  "desc": "Business A tenant",
  "config": {
    "max_connections_per_node": 50000,
    "max_topics": 100000,
    "max_sessions": 200000,
    "max_publish_rate": 5000
  }
}
```

- **Response Example**:
```json
{
  "code": 0,
  "data": "success",
  "error": null
}
```

- **curl Example**:
```bash
curl -X POST http://localhost:58080/api/cluster/tenant/create \
  -H "Content-Type: application/json" \
  -d '{"tenant_name": "business-a", "desc": "Business A tenant"}'
```

---

### 6. Delete Tenant

- **Endpoint**: `POST /api/cluster/tenant/delete`
- **Description**: Delete a tenant by name. After deletion, metadata belonging to the tenant is no longer managed by it.
- **Request Body**:

| Field | Type | Required | Validation | Description |
|-------|------|----------|------------|-------------|
| `tenant_name` | string | Yes | Length 1–128 | Name of the tenant to delete |

- **Request Example**:
```json
{
  "tenant_name": "business-a"
}
```

- **Response Example**:
```json
{
  "code": 0,
  "data": "success",
  "error": null
}
```

- **curl Example**:
```bash
curl -X POST http://localhost:58080/api/cluster/tenant/delete \
  -H "Content-Type: application/json" \
  -d '{"tenant_name": "business-a"}'
```

---

### 7. Update Tenant

- **Endpoint**: `POST /api/cluster/tenant/update`
- **Description**: Update a tenant's description and resource quota. The tenant must already exist. If `config` is omitted, the existing configuration is preserved.
- **Request Body**:

| Field | Type | Required | Validation | Description |
|-------|------|----------|------------|-------------|
| `tenant_name` | string | Yes | Length 1–128 | Name of the tenant to update |
| `desc` | string | No | Length ≤ 500 | New description |
| `config` | object | No | - | Resource quota; existing config is kept if omitted |
| `config.max_connections_per_node` | u64 | No | - | Max connections per node |
| `config.max_create_connection_rate_per_second` | u32 | No | - | Max new connection rate per second |
| `config.max_topics` | u64 | No | - | Max topics |
| `config.max_sessions` | u64 | No | - | Max sessions |
| `config.max_publish_rate` | u32 | No | - | Max publish rate per second |

- **Request Example**:
```json
{
  "tenant_name": "business-a",
  "desc": "Business A tenant (updated)",
  "config": {
    "max_connections_per_node": 100000,
    "max_publish_rate": 20000
  }
}
```

- **Response Example**:
```json
{
  "code": 0,
  "data": "success",
  "error": null
}
```

- **Error Response** (when tenant does not exist):
```json
{
  "code": 1,
  "message": "Tenant business-a not found",
  "data": null
}
```

- **curl Example**:
```bash
curl -X POST http://localhost:58080/api/cluster/tenant/update \
  -H "Content-Type: application/json" \
  -d '{"tenant_name": "business-a", "desc": "Business A tenant (updated)", "config": {"max_connections_per_node": 100000}}'
```

---

## Health Check

### 8. Node Health Check

- **Endpoint**: `GET /health/node`
- **Description**: Check if the current node is alive. Suitable for K8s liveness probe. This endpoint is **not** under the `/api` prefix.
- **Request Parameters**: None
- **Response Example**:
```json
{
  "code": 0,
  "data": {
    "status": "ok",
    "check_type": "node",
    "message": "node is alive"
  },
  "error": null
}
```

---

### 9. Readiness Check

- **Endpoint**: `GET /health/ready`
- **Description**: Check whether all configured ports are ready. Intended for use as a Kubernetes readiness probe.
- **Request Parameters**: None
- **Response**:
  - **200 OK** — All ports ready:
```json
{
  "code": 0,
  "message": "success",
  "data": {
    "status": "ok",
    "check_type": "ready",
    "message": "all configured ports are ready"
  }
}
```
- **503 Service Unavailable** — Ports not ready:
```json
{
  "code": 0,
  "message": "success",
  "data": {
    "status": "not_ready",
    "check_type": "ready",
    "message": "one or more configured ports are not ready"
  }
}
```

---

### 10. Node Health Check

- **Endpoint**: `GET /health/node`
- **Description**: Node-level health check (placeholder implementation, always returns ok).
- **Request Parameters**: None
- **Response Example**:
```json
{
  "code": 0,
  "message": "success",
  "data": {
    "status": "ok",
    "check_type": "node",
    "message": "health check placeholder"
  }
}
```

---

### 11. Cluster Health Check

- **Endpoint**: `GET /health/cluster`
- **Description**: Cluster-level health check (placeholder implementation, always returns ok).
- **Request Parameters**: None
- **Response Example**:
```json
{
  "code": 0,
  "message": "success",
  "data": {
    "status": "ok",
    "check_type": "cluster",
    "message": "health check placeholder"
  }
}
```

---

## Cluster Resource APIs

> Topic, User, ACL, Blacklist, Connector, Schema, and Tenant are all cluster-wide shared resources. Their APIs are unified under the `/cluster` prefix.

### 12. Topic Management

#### 12.1 Topic List Query
- **Endpoint**: `GET /api/cluster/topic/list`
- **Description**: Query the topic list with optional tenant filter, fuzzy topic name search, and topic type filter.
- **Request Parameters**:

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `tenant` | string | No | Filter by tenant (exact match) |
| `topic_name` | string | No | Fuzzy search by topic name |
| `topic_type` | string | No | `all` (default), `normal`, `system` (contains `$`) |
| `limit` | u32 | No | Page size |
| `page` | u32 | No | Page number, starting from 1 |
| `sort_field` | string | No | Sort field: `topic_name`, `tenant` |
| `sort_by` | string | No | `asc` / `desc` |

- **Response Example**:
```json
{ "code": 0, "data": { "data": [ { "topic_id": "...", "topic_name": "sensor/temperature", "tenant": "default" } ], "total_count": 25 } }
```

#### 12.2 Topic Detail Query
- **Endpoint**: `GET /api/cluster/topic/detail`
- **Description**: Query detailed information for a specific topic, including retain messages, subscriber list, and storage shards.
- **Request Parameters**: `tenant` (required), `topic_name` (required)

#### 12.3 Delete Topic
- **Endpoint**: `POST /api/cluster/topic/delete`
- **Description**: Delete a topic (soft delete; shard data is cleaned up asynchronously in the background).
- **Request Body**: `{ "tenant": "default", "topic_name": "sensor/temperature" }`
- **Response**: Returns `"success"` on success.

#### 12.4 Topic Rewrite Rules List
- **Endpoint**: `GET /api/cluster/topic-rewrite/list`
- **Request Parameters**: `tenant`, `name`, `limit`, `page`, `sort_field`, `sort_by`

#### 12.5 Create Topic Rewrite Rule
- **Endpoint**: `POST /api/cluster/topic-rewrite/create`
- **Request Body**: `{ "name", "tenant", "action", "source_topic", "dest_topic", "regex", "desc" }`
- `action`: `All` | `Publish` | `Subscribe`

#### 12.6 Delete Topic Rewrite Rule
- **Endpoint**: `POST /api/cluster/topic-rewrite/delete`
- **Request Body**: `{ "tenant": "default", "name": "my-rule" }`

---

### 13. User Management

#### 13.1 User List Query
- **Endpoint**: `GET /api/cluster/user/list`
- **Request Parameters**: `tenant`, `username`, `limit`, `page`, `sort_field`, `sort_by`

#### 13.2 Create User
- **Endpoint**: `POST /api/cluster/user/create`
- **Request Body**:
```json
{
  "username": "alice",
  "password": "secret",
  "is_superuser": false
}
```

#### 13.3 Delete User
- **Endpoint**: `POST /api/cluster/user/delete`
- **Request Body**: `{ "username": "alice" }`

---

### 14. ACL Management

#### 14.1 ACL List Query
- **Endpoint**: `GET /api/cluster/acl/list`
- **Description**: Query ACL rules with optional fuzzy filtering on `tenant`, `name`, and `resource_name`.
- **Request Parameters**: `tenant`, `name`, `resource_name`, `limit`, `page`, `sort_field`, `sort_by`

#### 14.2 Create ACL Rule
- **Endpoint**: `POST /api/cluster/acl/create`
- **Request Body**:
```json
{
  "tenant": "default",
  "name": "rule-name",
  "resource_type": "ClientId",
  "resource_name": "client001",
  "action": "Publish",
  "permission": "Allow",
  "topic": "sensor/+",
  "ip": "",
  "desc": ""
}
```
- `resource_type`: `ClientId` | `User` | `Ip`
- `action`: `Publish` | `Subscribe` | `All`
- `permission`: `Allow` | `Deny`

#### 14.3 Delete ACL Rule
- **Endpoint**: `POST /api/cluster/acl/delete`
- **Request Body**: `{ "tenant": "default", "name": "rule-name" }`

---

### 15. Blacklist Management

#### 15.1 Blacklist List Query
- **Endpoint**: `GET /api/cluster/blacklist/list`
- **Request Parameters**: `tenant`, `name`, `resource_name`, `limit`, `page`, `sort_field`, `sort_by`

#### 15.2 Create Blacklist Entry
- **Endpoint**: `POST /api/cluster/blacklist/create`
- **Request Body**:
```json
{
  "name": "bl-bad-client",
  "tenant": "default",
  "blacklist_type": "ClientId",
  "resource_name": "bad_client",
  "end_time": 1735689599,
  "desc": ""
}
```
- `blacklist_type`: `ClientId` | `User` | `Ip` | `ClientIdMatch` | `UserMatch` | `IPCIDR`

#### 15.3 Delete Blacklist Entry
- **Endpoint**: `POST /api/cluster/blacklist/delete`
- **Request Body**: `{ "tenant": "default", "name": "bl-bad-client" }`

---

### 16. Connector Management

#### 16.1 Connector List Query
- **Endpoint**: `GET /api/cluster/connector/list`
- **Request Parameters**: `tenant`, `connector_name`, `limit`, `page`, `sort_field`, `sort_by`

#### 16.2 Connector Detail
- **Endpoint**: `GET /api/cluster/connector/detail`
- **Request Parameters**: `tenant`, `connector_name`

#### 16.3 Create Connector
- **Endpoint**: `POST /api/cluster/connector/create`
- **Request Body**:
```json
{
  "connector_name": "kafka-sink",
  "connector_type": "kafka",
  "tenant": "default",
  "topic_name": "sensor/temperature",
  "config": "{ ... }",
  "failure_strategy": { "strategy": "discard" }
}
```
- `connector_type`: `kafka` | `pulsar` | `rabbitmq` | `postgres` | `mysql` | `mongodb` | `elasticsearch` | `redis` | `webhook` | `opentsdb` | `mqtt` | `clickhouse` | `influxdb` | `cassandra` | `s3` | `file` | `greptime`
- `failure_strategy.strategy`: `discard` | `discard_after_retry` | `dead_message_queue`

#### 16.4 Delete Connector
- **Endpoint**: `POST /api/cluster/connector/delete`
- **Request Body**: `{ "tenant": "default", "connector_name": "kafka-sink" }`

---

### 17. Schema Management

#### 17.1 Schema List Query
- **Endpoint**: `GET /api/cluster/schema/list`
- **Request Parameters**: `tenant`, `name`, `limit`, `page`, `sort_field`, `sort_by`

#### 17.2 Create Schema
- **Endpoint**: `POST /api/cluster/schema/create`
- **Request Body**:
```json
{
  "tenant": "default",
  "schema_name": "sensor-schema",
  "schema_type": "json",
  "schema": "{ \"type\": \"object\" }",
  "desc": ""
}
```
- `schema_type`: `json` | `avro` | `protobuf`

#### 17.3 Delete Schema
- **Endpoint**: `POST /api/cluster/schema/delete`
- **Request Body**: `{ "tenant": "default", "schema_name": "sensor-schema" }`

#### 17.4 Schema Binding List
- **Endpoint**: `GET /api/cluster/schema-bind/list`
- **Request Parameters**: `tenant`, `resource_name`, `schema_name`, `limit`, `page`

#### 17.5 Create Schema Binding
- **Endpoint**: `POST /api/cluster/schema-bind/create`
- **Request Body**: `{ "tenant": "default", "schema_name": "sensor-schema", "resource_name": "sensor/+" }`

#### 17.6 Delete Schema Binding
- **Endpoint**: `POST /api/cluster/schema-bind/delete`
- **Request Body**: `{ "tenant": "default", "schema_name": "sensor-schema", "resource_name": "sensor/+" }`

---

### 18. Tenant Management (Cluster-Wide)

> These endpoints replace the former `/mqtt/tenant/*` endpoints. Full CRUD including update is supported.

#### 18.1 List Tenants
- **Endpoint**: `GET /api/cluster/tenant/list`
- **Request Parameters**: `tenant_name`, `limit`, `page`, `sort_field`, `sort_by`

#### 18.2 Create Tenant
- **Endpoint**: `POST /api/cluster/tenant/create`
- **Request Body**:
```json
{
  "tenant_name": "my-tenant",
  "desc": "",
  "config": {
    "max_connections_per_node": 10000,
    "max_create_connection_rate_per_second": 100,
    "max_topics": 10000,
    "max_sessions": 10000,
    "max_publish_rate": 10000
  }
}
```

#### 18.3 Update Tenant
- **Endpoint**: `POST /api/cluster/tenant/update`
- **Request Body**: `{ "tenant_name": "my-tenant", "desc": "updated", "config": { ... } }`

#### 18.4 Delete Tenant
- **Endpoint**: `POST /api/cluster/tenant/delete`
- **Request Body**: `{ "tenant_name": "my-tenant" }`

---

### 19. Delayed Messages

> Messages waiting to be delivered later, on every node, whatever set them up: MQTT `$delayed/<seconds>/<topic>`, the mq9 `mq9-delay` header, and the `delay` header of NATS, Kafka and AMQP (a whole number of seconds; for AMQP, in the message properties' header table). A delivered or cancelled message leaves the list.

#### 19.1 Delayed Message List
- **Endpoint**: `GET /api/cluster/delay-message/list`
- **Request Parameters**: `limit`, `page`, `sort_field`, `sort_by`, `filter_field`, `filter_values`, `exact_match`
- `sort_field` and `filter_field`: `id` | `tenant` | `protocol` | `target` | `partition` | `due_time`
- **Response Example**:
```json
{ "code": 0, "data": { "data": [ { "id": "4f0c2b1e9a6d4c0b8e2f", "tenant": "default", "protocol": "kafka", "target": "orders", "partition": 0, "due_time": 1765443600 } ], "total_count": 1 } }
```
- `protocol`: `mqtt` | `mq9` | `nats` | `kafka` | `amqp` (`unknown` for a message saved by an older version)
- `target`: the topic, subject or queue the message will be delivered to; `partition` is given for Kafka only
- `due_time`: the second (Unix time) the message falls due

#### 19.2 Cancel a Delayed Message
- **Endpoint**: `POST /api/cluster/delay-message/cancel`
- **Description**: Cancel a waiting message on whichever node holds it; it is never delivered. A message that is not waiting (never delayed, already delivered or already cancelled) returns an error.
- **Request Body**: `{ "id": "4f0c2b1e9a6d4c0b8e2f" }`
- **Response**: Returns `"success"` on success.

---

## Notes

1. **Response Format**: On success, `code` is `0` and `error` is `null`; on failure, `code` is `100` and `error` contains the error message.
2. **Configuration Format**: The `config` field in `config/set` must be a valid JSON string.
3. **Hot Update**: Most configurations support hot updates without restarting the service.
4. **Backup Recommendation**: It is recommended to fetch the current configuration via `config/get` before making changes.
5. **Tenant Isolation**: Tenants provide logical isolation, suitable for private deployments. For SaaS multi-tenancy requiring stronger isolation boundaries, consider physical separation.
