# 集群管理 HTTP API

> 本文档介绍集群配置和管理相关的 HTTP API 接口。通用信息请参考 [COMMON.md](COMMON.md)。

## 通用响应格式

所有接口均返回统一的 JSON 响应结构：

**成功响应**:
```json
{
  "code": 0,
  "data": "...",
  "error": null
}
```

**失败响应**:
```json
{
  "code": 100,
  "data": "",
  "error": "错误信息"
}
```

---

## 集群配置管理

### 1. 获取集群配置

- **接口**: `GET /api/cluster/config/get`
- **描述**: 获取指定 Broker 节点的完整 `BrokerConfig` 配置信息。通过 `broker_id` 参数路由到对应节点，不传则返回当前节点的配置。

**请求参数**（Query 参数）:

| 字段 | 类型 | 必填 | 说明 |
|------|------|------|------|
| `broker_id` | uint64 | 否 | 目标 Broker 节点 ID。不传则返回当前节点配置 |

**行为说明**:
- 不传 `broker_id`：直接返回当前节点的本地配置
- 传入 `broker_id`：从 Broker 节点缓存中查找该节点的 `http_addr`，然后转发请求到对应节点，返回其配置
- 若 `broker_id` 不存在或节点未注册 `http_addr`，返回错误

**请求示例**:
```http
# 获取当前节点配置
GET /api/cluster/config/get

# 获取 broker_id=2 的节点配置
GET /api/cluster/config/get?broker_id=2
```

**响应示例**:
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

### 2. 设置集群配置

- **接口**: `POST /api/cluster/config/set`
- **描述**: 将集群配置持久化到 Meta 存储，并应用到当前 Broker 的内存配置。实际生效和传播行为取决于 `config_type` 及其使用组件。当前 Broker 启动加载流程会恢复 `MqttProtocol`、`MqttSlowSubscribeConfig`、`MqttFlappingDetect`、`MqttOfflineMessage`、`MqttSchema`、`MqttSystemMonitor` 和 `KafkaDynamic`；不会将 `MqttLimit`、`ClusterLimit` 或 `MetaRuntime` 恢复到 `NodeCacheManager`。
- **请求参数**:

| 字段 | 类型 | 必填 | 说明 |
|------|------|------|------|
| `config_type` | string | 是 | 配置类型，见下方可选值 |
| `config` | string | 是 | 对应类型的配置 JSON 字符串 |

`config_type` 可选值及对应 `config` 字段结构：

---

#### `MqttSlowSubscribeConfig` — 慢订阅检测

| 字段 | 类型 | 默认值 | 说明 |
|------|------|--------|------|
| `enable` | bool | `false` | 是否启用 |
| `record_time` | u64 | `1000` | 慢订阅阈值（ms），超过该时间的订阅推送将被记录 |
| `delay_type` | string | `"CreateTime"` | 延迟统计方式：`"CreateTime"` 或 `"PublishTime"` |

```json
{
  "config_type": "MqttSlowSubscribeConfig",
  "config": "{\"enable\":true,\"record_time\":500,\"delay_type\":\"CreateTime\"}"
}
```

---

#### `MqttFlappingDetect` — 连接抖动检测

| 字段 | 类型 | 默认值 | 说明 |
|------|------|--------|------|
| `enable` | bool | `false` | 是否启用 |
| `window_time` | u32 | `60` | 检测窗口时间（秒） |
| `max_client_connections` | u64 | `5` | 窗口内最大允许连接次数，超过则触发封禁 |
| `ban_time` | u32 | `300` | 封禁时长（秒） |

```json
{
  "config_type": "MqttFlappingDetect",
  "config": "{\"enable\":true,\"window_time\":60,\"max_client_connections\":5,\"ban_time\":300}"
}
```

---

#### `MqttProtocol` — MQTT 协议参数

| 字段 | 类型 | 默认值 | 说明 |
|------|------|--------|------|
| `max_session_expiry_interval` | u32 | `2592000` | 最大 Session 过期时间（秒） |
| `default_session_expiry_interval` | u32 | `3600` | 默认 Session 过期时间（秒） |
| `topic_alias_max` | u16 | `65535` | 最大 Topic Alias 数量 |
| `max_packet_size` | u32 | `10485760` | 最大报文大小（字节，默认 10MB） |
| `receive_max` | u16 | `65535` | 接收窗口大小 |
| `max_message_expiry_interval` | u64 | `86400` | 消息最大过期时间（秒） |
| `client_pkid_persistent` | bool | `false` | 是否持久化客户端 Packet ID |

```json
{
  "config_type": "MqttProtocol",
  "config": "{\"max_session_expiry_interval\":2592000,\"default_session_expiry_interval\":3600,\"topic_alias_max\":65535,\"max_packet_size\":10485760,\"receive_max\":65535,\"max_message_expiry_interval\":86400,\"client_pkid_persistent\":false}"
}
```

---

#### `MqttOfflineMessage` — 离线消息

| 字段 | 类型 | 默认值 | 说明 |
|------|------|--------|------|
| `enable` | bool | `false` | 是否启用 |
| `expire_ms` | u32 | `86400000` | 离线消息过期时间（ms） |
| `max_messages_num` | u32 | `1000` | 每个客户端最多保存的离线消息数 |

```json
{
  "config_type": "MqttOfflineMessage",
  "config": "{\"enable\":true,\"expire_ms\":86400000,\"max_messages_num\":1000}"
}
```

---

#### `MqttSystemMonitor` — 系统监控

| 字段 | 类型 | 默认值 | 说明 |
|------|------|--------|------|
| `enable` | bool | `false` | 是否启用系统监控 |
| `os_cpu_high_watermark` | f32 | `70.0` | CPU 使用率高水位（百分比，0~100） |
| `os_memory_high_watermark` | f32 | `80.0` | 内存使用率高水位（百分比，0~100） |
| `system_topic_interval_ms` | u64 | `60000` | 系统 Topic 上报间隔（ms） |

```json
{
  "config_type": "MqttSystemMonitor",
  "config": "{\"enable\":true,\"os_cpu_high_watermark\":70.0,\"os_memory_high_watermark\":80.0,\"system_topic_interval_ms\":60000}"
}
```

---

#### `MqttSchema` — Schema 校验

| 字段 | 类型 | 默认值 | 说明 |
|------|------|--------|------|
| `enable` | bool | `false` | 是否启用 Schema 校验 |
| `strategy` | string | `"Forward"` | 校验策略：`"Forward"`（透传）或 `"Strict"` |
| `failed_operation` | string | `"Disconnect"` | 校验失败操作：`"Disconnect"` 或 `"Ignore"` |
| `echo_log` | bool | `false` | 是否打印 Schema 校验日志 |
| `log_level` | string | `"info"` | 日志级别 |

```json
{
  "config_type": "MqttSchema",
  "config": "{\"enable\":true,\"strategy\":\"Strict\",\"failed_operation\":\"Disconnect\",\"echo_log\":false,\"log_level\":\"info\"}"
}
```

---

#### `MqttLimit` — MQTT 流量限制

| 字段 | 类型 | 说明 |
|------|------|------|
| `cluster` | object | 集群级别限制，见 `LimitQuota` |
| `tenant` | object | 租户默认限制，见 `LimitQuota` |

**`LimitQuota` 字段**：

| 字段 | 类型 | 说明 |
|------|------|------|
| `max_connections_per_node` | u64 | 每节点最大连接数 |
| `max_connection_rate` | u32 | 最大连接速率（连接/秒） |
| `max_topics` | u64 | 最大 Topic 数 |
| `max_sessions` | u64 | 最大 Session 数 |
| `max_publish_rate` | u32 | 最大发布速率（消息/秒） |

```json
{
  "config_type": "MqttLimit",
  "config": "{\"cluster\":{\"max_connections_per_node\":10000000,\"max_connection_rate\":100000,\"max_topics\":5000000,\"max_sessions\":50000000,\"max_publish_rate\":10000},\"tenant\":{\"max_connections_per_node\":1000000,\"max_connection_rate\":10000,\"max_topics\":500000,\"max_sessions\":5000000,\"max_publish_rate\":10000}}"
}
```

---

#### `ClusterLimit` — 集群接入限制

| 字段 | 类型 | 默认值 | 说明 |
|------|------|--------|------|
| `max_network_connection` | u64 | `100000000` | 最大网络连接总数 |
| `max_network_connection_rate` | u32 | `10000` | 最大网络连接速率（连接/秒） |
| `max_connection_per_ip` | u64 | `5000` | 单个 IP 地址允许的最大并发连接数 |
| `max_admin_http_uri_rate` | u32 | `50` | Admin HTTP 接口最大请求速率（次/秒） |

```json
{
  "config_type": "ClusterLimit",
  "config": "{\"max_network_connection\":100000000,\"max_network_connection_rate\":10000,\"max_connection_per_ip\":5000,\"max_admin_http_uri_rate\":50}"
}
```

---

#### `MetaRuntime` — Meta Service 运行参数

| 字段 | 类型 | 默认值 | 说明 |
|------|------|--------|------|
| `heartbeat_timeout_ms` | u64 | `30000` | Broker 心跳超时时间（ms） |
| `heartbeat_check_time_ms` | u64 | `1000` | Meta 心跳检查间隔（ms） |
| `raft_write_timeout_sec` | u64 | `30` | Raft 写入超时时间（秒） |
| `offset_raft_group_num` | u32 | `1` | Offset Raft Group 数量 |
| `data_raft_group_num` | u32 | `1` | Data Raft Group 数量 |
| `group_offset_expire_sec` | u64 | `604800` | 消费组 Offset 保留时间（秒） |
| `segment_leader_rebalance_interval_ms` | u64 | `60000` | Segment Leader 重平衡间隔（ms） |
| `segment_leader_rebalance_max_moves` | u32 | `50` | 每次重平衡最多迁移的 Leader 数量 |
| `meta_worker_threads` | usize | `0`（自动） | Meta runtime 工作线程数 |

```json
{
  "config_type": "MetaRuntime",
  "config": "{\"heartbeat_timeout_ms\":30000,\"heartbeat_check_time_ms\":1000,\"raft_write_timeout_sec\":30,\"offset_raft_group_num\":1,\"data_raft_group_num\":1,\"group_offset_expire_sec\":604800,\"segment_leader_rebalance_interval_ms\":60000,\"segment_leader_rebalance_max_moves\":50,\"meta_worker_threads\":0}"
}
```

`KafkaDynamic` 也受支持，其字段结构和行为见[动态配置说明](../RobustMQ-Kafka/Configuration/DynamicConfig.md)。

---

- **响应示例**:
```json
{
  "code": 0,
  "data": "success",
  "error": null
}
```

---

## 集群信息

### 3. 获取集群状态

- **接口**: `GET /api/info` 或 `GET /`
- **描述**: 获取集群运行状态，包括版本、节点列表、各 Raft Group 的 Meta 状态等

- **响应示例**:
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
        "..."  : "..."
      },
      "meta": {
        "state": "Leader",
        "current_leader": 1,
        "last_log_index": 42853,
        "..." : "..."
      }
    }
  },
  "error": null
}
```

**`data` 字段说明**：

| 字段 | 类型 | 说明 |
|------|------|------|
| `version` | string | 当前 Broker 版本号 |
| `cluster_name` | string | 集群名称 |
| `start_time` | u64 | 进程启动时间戳（Unix 秒） |
| `broker_node_list` | array | 集群中所有 Broker 节点信息列表 |
| `nodes` | string[] | 集群节点 IP 列表（去重后） |
| `meta` | object | 各 Raft Group 的运行状态，key 为 group 名称 |

**`meta` 的 key 说明**：

| key | 说明 |
|-----|------|
| `mqtt` | MQTT 数据 Raft Group 状态 |
| `offset` | Offset 数据 Raft Group 状态 |
| `meta` | 元数据 Raft Group 状态 |

**每个 Raft Group 状态（`MetaStatus`）字段说明**：

| 字段 | 类型 | 说明 |
|------|------|------|
| `running_state` | object | 运行状态，`{"Ok": null}` 表示正常 |
| `id` | u64 | 当前节点 ID |
| `current_term` | u64 | 当前 Raft term |
| `vote` | object | 当前投票信息 |
| `last_log_index` | u64 | 最新日志索引 |
| `last_applied` | object | 已应用到状态机的最新日志位置 |
| `snapshot` | object/null | 最新快照位置 |
| `purged` | object/null | 已清理的最旧日志位置 |
| `state` | string | 节点角色：`Leader`、`Follower`、`Candidate` |
| `current_leader` | u64 | 当前 Leader 节点 ID |
| `millis_since_quorum_ack` | u64 | 距上次 quorum 确认的毫秒数 |
| `membership_config` | object | 集群成员配置信息 |
| `replication` | object | 各节点的复制进度，key 为节点 ID |

---

## 集群节点管理

### 4. 永久移除节点（缩容）

- **接口**: `POST /api/cluster/node/leave`
- **描述**: 将一个节点从所有 Raft Group 的成员配置（membership）中永久移除，用于**主动缩容/退役**。这与节点临时下线（重启、崩溃）不同——临时下线**不应**调用本接口，节点重启后会自动恢复，无需重新加入。

- **重要前提与约束**:
  1. **先停进程，再调用**：必须先停止目标节点的进程，再调用本接口。默认情况下，若目标节点仍在线（仍在 broker 节点列表中），接口会拒绝执行，以免把一个还在运行的节点变成"孤儿"。如确需强制移除，传 `force: true`。
  2. **Quorum 保护**：为保证多数派可用，当某个 Raft Group 的投票成员（voter）数 ≤ 2 时拒绝移除（即至少 3 个成员才允许移除一个；3→2 允许，2→1、1→0 拒绝）。该保护在 Meta 服务端强制执行。
  3. **移除后必须清理数据**：被移除的节点若要再次加入，必须先删除其数据目录（`rm -rf <data_path>`），否则它会带着过时的成员配置尝试恢复，导致冲突。
  4. **幂等**：若该节点本就不在任何 Group 的成员配置中，接口直接返回成功（无操作）。

- **请求参数**:

| 参数 | 类型 | 必填 | 说明 |
|------|------|------|------|
| `node_id` | u64 | 是 | 要移除的节点 ID（≥1） |
| `force` | bool | 否 | 即使节点仍在线也强制移除，默认 `false`（拒绝移除在线节点） |

- **请求示例**:
```bash
# 先停止节点 3 的进程，再移除
POST /api/cluster/node/leave
Content-Type: application/json

{ "node_id": 3 }

# 强制移除（节点仍在线时）
{ "node_id": 3, "force": true }
```

- **响应示例（成功）**:
```json
{
  "code": 0,
  "data": "Node 3 removed from the cluster. Wipe its data directory before rejoining as a new node.",
  "error": null
}
```

- **响应示例（被 quorum 保护拒绝）**:
```json
{
  "code": 1,
  "data": null,
  "error": "[metadata_0] refuse to remove node 2: only 2 voters, removing one would break quorum (need >= 3 voters to safely remove one)"
}
```

---

## 返回值字段说明

### BrokerConfig 各部分说明

#### 基础配置

| 字段 | 类型 | 说明 |
|------|------|------|
| `cluster_name` | string | 集群名称 |
| `broker_id` | u64 | Broker 节点 ID |
| `broker_ip` | string/null | Broker IP 地址 |
| `roles` | string[] | 节点角色，可选 `meta`、`broker`、`engine` |
| `grpc_port` | u32 | gRPC 服务端口 |
| `http_port` | u32 | HTTP API 服务端口 |
| `meta_addrs` | object | Meta 节点地址映射（节点ID → 地址） |

> 说明：`[prometheus]` 和 `[pprof]` 并不是独立的配置 section —— Prometheus 指标始终通过与 `http_port` 共用的 `GET /metrics` 暴露，pprof 采集由 `runtime.pprof_enable` 控制（见下），两者都没有独立端口。详见 [Broker 配置说明](../Configuration/BROKER.md#10-监控与性能分析)。

#### log

| 字段 | 类型 | 说明 |
|------|------|------|
| `log_path` | string | 日志输出目录 |
| `log_config` | string | 日志 tracing 配置文件路径 |

#### runtime

| 字段 | 类型 | 说明 |
|------|------|------|
| `server_worker_threads` | usize | Server 运行时线程数（0 = 自动，等于 CPU 核心数） |
| `channels_per_address` | usize | 每个地址的 gRPC 连接通道数 |
| `pprof_enable` | bool | 是否启用内置 pprof 性能分析采集 |
| `default_topic_partition_num` | u32 | 新建 Topic 的默认分区数 |
| `default_topic_replica_num` | u32 | 新建 Topic 的默认副本数 |

#### broker_network

| 字段 | 类型 | 说明 |
|------|------|------|
| `accept_thread_num` | usize | 连接接受线程数 |
| `handler_thread_num` | usize | 消息处理线程数 |
| `queue_size` | usize | 内部队列大小 |
| `tls_cert` | string | TLS 证书文件路径（所有协议共用） |
| `tls_key` | string | TLS 私钥文件路径（所有协议共用） |

#### meta_runtime

| 字段 | 类型 | 说明 |
|------|------|------|
| `heartbeat_timeout_ms` | u64 | 心跳超时时间（毫秒） |
| `heartbeat_check_time_ms` | u64 | 心跳检查间隔（毫秒） |
| `raft_write_timeout_sec` | u64 | Raft 写入超时（秒） |
| `offset_raft_group_num` | u32 | Offset Raft 分片组数量（默认 1） |
| `data_raft_group_num` | u32 | 数据 Raft 分片组数量（默认 1） |
| `meta_worker_threads` | usize | Meta 运行时线程数（0 = 自动） |

#### rocksdb

| 字段 | 类型 | 说明 |
|------|------|------|
| `data_path` | string | RocksDB 数据目录 |
| `max_open_files` | i32 | 最大打开文件数 |

#### storage_runtime

| 字段 | 类型 | 说明 |
|------|------|------|
| `tcp_port` | u32 | 存储引擎 TCP 端口 |
| `max_segment_size` | u32 | 最大段文件大小（字节） |
| `io_thread_num` | u32 | IO 线程数 |
| `data_path` | string[] | 数据存储路径列表 |
| `offset_enable_cache` | bool | 是否启用 Offset 缓存 |

#### mqtt_runtime

所有 MQTT 相关配置汇总在这一个字段下（对应 Rust 侧的 `MqttRuntime` struct，类似 `kafka_runtime`），各子字段对应下面的小节。注意：这只是 `BrokerConfig` 内部的字段嵌套路径；第 2 节"设置集群配置"里 `config_type` 的取值（`MqttSlowSubscribeConfig`、`MqttFlappingDetect`、`MqttProtocol` 等）是独立的动态配置标识，不受这层嵌套影响，字符串本身不变。

`mqtt_runtime` 表本身还直接挂着一个顶层字段：

| 字段 | 类型 | 说明 |
|------|------|------|
| `broker_worker_threads` | usize | Broker 运行时线程数（0 = 自动），即 MQTT 热路径运行时 |

##### mqtt_runtime.server

| 字段 | 类型 | 说明 |
|------|------|------|
| `tcp_port` | u32 | MQTT TCP 端口 |
| `tls_port` | u32 | MQTT TLS 端口 |
| `websocket_port` | u32 | MQTT WebSocket 端口 |
| `websockets_port` | u32 | MQTT WebSocket Secure 端口 |
| `quic_port` | u32 | MQTT QUIC 端口 |

##### mqtt_runtime.keep_alive

| 字段 | 类型 | 说明 |
|------|------|------|
| `enable` | bool | 是否启用 Keep Alive 检测 |
| `default_time` | u16 | 默认 Keep Alive 时间（秒） |
| `max_time` | u16 | 最大 Keep Alive 时间（秒） |
| `default_timeout` | u16 | 超时倍数 |

##### mqtt_runtime.auth

| 字段 | 类型 | 说明 |
|------|------|------|
| `default_user` | string | 默认用户名 |
| `default_password` | string | 默认密码 |
| `durable_sessions_enable` | bool | 存储在 MQTT 连接事件元数据中的会话持久化标记。不会覆盖 Clean Session/Clean Start 或 Session Expiry；离线消息由独立配置控制。 |
| `secret_free_login` | bool | 是否允许免密登录 |
| `is_self_protection_status` | bool | 是否处于自我保护状态 |

##### mqtt_runtime.offline_message

| 字段 | 类型 | 说明 |
|------|------|------|
| `enable` | bool | 是否启用离线消息 |
| `expire_ms` | u32 | 过期时间（毫秒），0 表示不过期 |
| `max_messages_num` | u32 | 最大离线消息数量，0 表示不限制 |

##### mqtt_runtime.slow_subscribe

| 字段 | 类型 | 说明 |
|------|------|------|
| `enable` | bool | 是否启用慢订阅检测 |
| `record_time` | u64 | 记录阈值时间（毫秒） |
| `delay_type` | string | 延迟类型：`Whole`、`Internal`、`Response` |

##### mqtt_runtime.flapping_detect

| 字段 | 类型 | 说明 |
|------|------|------|
| `enable` | bool | 是否启用连接抖动检测 |
| `window_time` | u32 | 时间窗口（分钟） |
| `max_client_connections` | u64 | 窗口内最大连接次数 |
| `ban_time` | u32 | 封禁时间（分钟） |

##### mqtt_runtime.protocol

| 字段 | 类型 | 说明 |
|------|------|------|
| `max_session_expiry_interval` | u32 | 最大会话过期间隔（秒） |
| `default_session_expiry_interval` | u32 | 默认会话过期间隔（秒） |
| `topic_alias_max` | u16 | Topic Alias 最大值 |
| `max_packet_size` | u32 | 最大报文大小（字节） |
| `receive_max` | u16 | Receive Maximum |
| `max_message_expiry_interval` | u64 | 最大消息过期间隔（秒） |
| `client_pkid_persistent` | bool | 客户端 Packet ID 是否持久化 |

##### mqtt_runtime.schema

| 字段 | 类型 | 说明 |
|------|------|------|
| `enable` | bool | 是否启用 Schema 校验 |
| `strategy` | string | 校验策略：`ALL`、`Any` |
| `failed_operation` | string | 校验失败处理：`Discard`、`DisconnectAndDiscard`、`Ignore` |
| `echo_log` | bool | 是否输出校验日志 |
| `log_level` | string | 日志级别 |

##### mqtt_runtime.system_monitor

| 字段 | 类型 | 说明 |
|------|------|------|
| `enable` | bool | 是否启用系统监控 |
| `os_cpu_high_watermark` | f32 | CPU 高水位线（百分比） |
| `os_memory_high_watermark` | f32 | 内存高水位线（百分比） |
| `system_topic_interval_ms` | u64 | 系统 Topic 指标发布间隔（毫秒） |

#### cluster_limit

| 字段 | 类型 | 说明 |
|------|------|------|
| `max_network_connection` | u64 | 集群最大网络连接数 |
| `max_network_connection_rate` | u32 | 集群每秒最大新建连接速率 |
| `max_admin_http_uri_rate` | u32 | Admin HTTP 接口每秒最大请求速率 |

##### mqtt_runtime.limit

`cluster` 和 `tenant` 均为 `LimitQuota` 结构：

| 字段 | 类型 | 说明 |
|------|------|------|
| `max_connections_per_node` | u64 | 每节点最大连接数 |
| `max_connection_rate` | u32 | 每秒最大新建连接速率 |
| `max_topics` | u64 | 最大主题数 |
| `max_sessions` | u64 | 最大会话数 |
| `max_publish_rate` | u32 | 每秒最大发布速率 |

#### llm_client

可选配置，不填时为 `null`。

| 字段 | 类型 | 说明 |
|------|------|------|
| `platform` | string | LLM 平台，如 `open_ai`、`anthropic`、`ollama` 等 |
| `model` | string | 模型名称 |
| `token` | string/null | API Token（Ollama 不需要） |
| `base_url` | string/null | 自定义 API 地址（需以 `http://` 或 `https://` 开头） |

---

## 使用示例

### 获取集群配置
```bash
curl -X GET http://localhost:58080/api/cluster/config/get
```

### 获取集群状态
```bash
curl -X GET http://localhost:58080/
```

### 设置连接抖动检测配置
```bash
curl -X POST http://localhost:58080/api/cluster/config/set \
  -H "Content-Type: application/json" \
  -d '{
    "config_type": "FlappingDetect",
    "config": "{\"enable\":true,\"window_time\":2,\"max_client_connections\":20,\"ban_time\":10}"
  }'
```

---

---

## 租户管理

租户（Tenant）是 RobustMQ 多租户架构的核心概念，用于对集群资源进行逻辑隔离。适用于同一集群服务多个业务、多个环境（开发/测试/生产）等场景。

### 4. 获取租户列表

- **接口**: `GET /api/cluster/tenant/list`
- **描述**: 获取集群中所有租户，支持分页、排序、过滤
- **请求参数**（Query String）:

| 字段 | 类型 | 必填 | 说明 |
|------|------|------|------|
| `tenant_name` | string | 否 | 按租户名称模糊查询（包含匹配） |
| `page` | u32 | 否 | 页码，从 1 开始，默认 1 |
| `limit` | u32 | 否 | 每页条数，默认 100 |
| `sort_field` | string | 否 | 排序字段，支持 `tenant_name` |
| `sort_by` | string | 否 | 排序方向：`asc` / `desc` |
| `filter_field` | string | 否 | 过滤字段名 |
| `filter_values` | string[] | 否 | 过滤值列表 |
| `exact_match` | string | 否 | 是否精确匹配：`exact` |

- **响应示例**:
```json
{
  "code": 0,
  "data": {
    "data": [
      {
        "tenant_name": "business-a",
        "desc": "业务 A 租户",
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

- **curl 示例**:
```bash
# 查询所有租户
curl -X GET "http://localhost:58080/api/cluster/tenant/list"

# 模糊查询租户名包含 "business" 的租户
curl -X GET "http://localhost:58080/api/cluster/tenant/list?tenant_name=business"
```

---

### 5. 创建租户

- **接口**: `POST /api/cluster/tenant/create`
- **描述**: 创建一个新租户
- **请求体**:

| 字段 | 类型 | 必填 | 校验 | 说明 |
|------|------|------|------|------|
| `tenant_name` | string | 是 | 长度 1-128 | 租户名称，全局唯一 |
| `desc` | string | 否 | 长度 ≤ 500 | 租户描述 |
| `config` | object | 否 | - | 租户资源配额配置，不填则使用默认值 |
| `config.max_connections_per_node` | u64 | 否 | - | 每节点最大连接数（默认 10000000） |
| `config.max_create_connection_rate_per_second` | u32 | 否 | - | 每秒最大新建连接速率（默认 10000） |
| `config.max_topics` | u64 | 否 | - | 最大主题数（默认 5000000） |
| `config.max_sessions` | u64 | 否 | - | 最大会话数（默认 50000000） |
| `config.max_publish_rate` | u32 | 否 | - | 每秒最大发布消息速率（默认 10000） |

- **请求示例**:
```json
{
  "tenant_name": "business-a",
  "desc": "业务 A 租户",
  "config": {
    "max_connections_per_node": 50000,
    "max_topics": 100000,
    "max_sessions": 200000,
    "max_publish_rate": 5000
  }
}
```

- **响应示例**:
```json
{
  "code": 0,
  "data": "success",
  "error": null
}
```

- **curl 示例**:
```bash
curl -X POST http://localhost:58080/api/cluster/tenant/create \
  -H "Content-Type: application/json" \
  -d '{"tenant_name": "business-a", "desc": "业务 A 租户"}'
```

---

### 6. 删除租户

- **接口**: `POST /api/cluster/tenant/delete`
- **描述**: 删除指定租户。删除后，归属该租户的元数据将不再受该租户管控。
- **请求体**:

| 字段 | 类型 | 必填 | 校验 | 说明 |
|------|------|------|------|------|
| `tenant_name` | string | 是 | 长度 1-128 | 要删除的租户名称 |

- **请求示例**:
```json
{
  "tenant_name": "business-a"
}
```

- **响应示例**:
```json
{
  "code": 0,
  "data": "success",
  "error": null
}
```

- **curl 示例**:
```bash
curl -X POST http://localhost:58080/api/cluster/tenant/delete \
  -H "Content-Type: application/json" \
  -d '{"tenant_name": "business-a"}'
```

---

### 7. 更新租户

- **接口**: `POST /api/cluster/tenant/update`
- **描述**: 更新租户的描述和资源配额。租户必须已存在。`config` 不传时保持原有配置不变。
- **请求体**:

| 字段 | 类型 | 必填 | 校验 | 说明 |
|------|------|------|------|------|
| `tenant_name` | string | 是 | 长度 1-128 | 要更新的租户名称 |
| `desc` | string | 否 | 长度 ≤ 500 | 新的租户描述 |
| `config` | object | 否 | - | 租户资源配额配置，不填则保持原有配置不变 |
| `config.max_connections_per_node` | u64 | 否 | - | 每节点最大连接数 |
| `config.max_create_connection_rate_per_second` | u32 | 否 | - | 每秒最大新建连接速率 |
| `config.max_topics` | u64 | 否 | - | 最大主题数 |
| `config.max_sessions` | u64 | 否 | - | 最大会话数 |
| `config.max_publish_rate` | u32 | 否 | - | 每秒最大发布消息速率 |

- **请求示例**:
```json
{
  "tenant_name": "business-a",
  "desc": "业务 A 租户（已更新）",
  "config": {
    "max_connections_per_node": 100000,
    "max_publish_rate": 20000
  }
}
```

- **响应示例**:
```json
{
  "code": 0,
  "data": "success",
  "error": null
}
```

- **错误响应**（租户不存在时）:
```json
{
  "code": 1,
  "message": "Tenant business-a not found",
  "data": null
}
```

- **curl 示例**:
```bash
curl -X POST http://localhost:58080/api/cluster/tenant/update \
  -H "Content-Type: application/json" \
  -d '{"tenant_name": "business-a", "desc": "业务 A 租户（已更新）", "config": {"max_connections_per_node": 100000}}'
```

---

## 健康检查

### 8. 节点健康检查

- **接口**: `GET /health/node`
- **描述**: 检查当前节点是否存活，可用于 K8s liveness probe。该接口不在 `/api` 前缀下。
- **请求参数**: 无
- **响应示例**:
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

### 9. 就绪检查

- **接口**: `GET /health/ready`
- **描述**: 检查所有配置的端口是否就绪，用于 K8s readiness probe
- **请求参数**: 无
- **响应**:
  - **200 OK** — 所有端口就绪:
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
- **503 Service Unavailable** — 端口未就绪:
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

### 10. 节点健康检查

- **接口**: `GET /health/node`
- **描述**: 节点级健康检查（占位实现，始终返回 ok）
- **请求参数**: 无
- **响应示例**:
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

### 11. 集群健康检查

- **接口**: `GET /health/cluster`
- **描述**: 集群级健康检查（占位实现，始终返回 ok）
- **请求参数**: 无
- **响应示例**:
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

### 12. 主题管理

> 主题、ACL、黑名单、连接器、Schema、租户均为集群级公共资源，接口统一使用 `/cluster` 前缀。

#### 12.1 主题列表查询
- **接口**: `GET /api/cluster/topic/list`
- **描述**: 查询主题列表，支持按租户过滤、主题名模糊搜索和主题类型过滤
- **请求参数**:

| 字段 | 类型 | 必填 | 说明 |
|------|------|------|------|
| `tenant` | string | 否 | 按租户精确过滤 |
| `topic_name` | string | 否 | 按主题名模糊搜索 |
| `topic_type` | string | 否 | `all`（默认）、`normal`、`system`（含 `$`） |
| `limit` | u32 | 否 | 每页大小 |
| `page` | u32 | 否 | 页码，从 1 开始 |
| `sort_field` | string | 否 | 排序字段：`topic_name`、`tenant` |
| `sort_by` | string | 否 | `asc` / `desc` |

- **响应示例**:
```json
{ "code": 0, "data": { "data": [ { "topic_id": "...", "topic_name": "sensor/temperature", "tenant": "default" } ], "total_count": 25 } }
```

#### 12.2 主题详情查询
- **接口**: `GET /api/cluster/topic/detail`
- **描述**: 查询指定主题的详细信息（保留消息、订阅列表、存储分片）
- **请求参数**: `tenant`（必填）、`topic_name`（必填）

#### 12.3 删除主题
- **接口**: `POST /api/cluster/topic/delete`
- **描述**: 删除指定主题（软删除，后台异步清理分片数据）
- **请求参数**: `{ "tenant": "default", "topic_name": "sensor/temperature" }`
- **响应**: 成功返回 "success"

#### 12.4 主题重写规则列表
- **接口**: `GET /api/cluster/topic-rewrite/list`
- **请求参数**: `tenant`、`name`、`limit`、`page`、`sort_field`、`sort_by`

#### 12.5 创建主题重写规则
- **接口**: `POST /api/cluster/topic-rewrite/create`
- **请求参数**: `{ "name", "tenant", "action", "source_topic", "dest_topic", "regex", "desc" }`

#### 12.6 删除主题重写规则
- **接口**: `POST /api/cluster/topic-rewrite/delete`
- **请求参数**: `{ "tenant": "default", "name": "my-rule" }`

---

### 13. ACL 管理

#### 13.1 ACL 列表查询
- **接口**: `GET /api/cluster/acl/list`
- **描述**: 查询 ACL 规则列表，支持 `tenant`、`name`、`resource_name` 模糊搜索
- **请求参数**: `tenant`、`name`、`resource_name`、`limit`、`page`、`sort_field`、`sort_by`

#### 13.2 创建 ACL 规则
- **接口**: `POST /api/cluster/acl/create`
- **请求参数**:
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

#### 13.3 删除 ACL 规则
- **接口**: `POST /api/cluster/acl/delete`
- **请求参数**: `{ "tenant": "default", "name": "rule-name" }`

---

### 14. 黑名单管理

#### 14.1 黑名单列表查询
- **接口**: `GET /api/cluster/blacklist/list`
- **请求参数**: `tenant`、`name`、`resource_name`、`limit`、`page`、`sort_field`、`sort_by`

#### 14.2 创建黑名单
- **接口**: `POST /api/cluster/blacklist/create`
- **请求参数**:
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

#### 14.3 删除黑名单
- **接口**: `POST /api/cluster/blacklist/delete`
- **请求参数**: `{ "tenant": "default", "name": "bl-bad-client" }`

---

### 15. 连接器管理

#### 15.1 连接器列表查询
- **接口**: `GET /api/cluster/connector/list`
- **请求参数**: `tenant`、`connector_name`、`limit`、`page`、`sort_field`、`sort_by`

#### 15.2 连接器详情
- **接口**: `GET /api/cluster/connector/detail`
- **请求参数**: `tenant`、`connector_name`

#### 15.3 创建连接器
- **接口**: `POST /api/cluster/connector/create`
- **请求参数**:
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

#### 15.4 删除连接器
- **接口**: `POST /api/cluster/connector/delete`
- **请求参数**: `{ "tenant": "default", "connector_name": "kafka-sink" }`

---

### 16. Schema 管理

#### 16.1 Schema 列表查询
- **接口**: `GET /api/cluster/schema/list`
- **请求参数**: `tenant`、`name`、`limit`、`page`、`sort_field`、`sort_by`

#### 16.2 创建 Schema
- **接口**: `POST /api/cluster/schema/create`
- **请求参数**:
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

#### 16.3 删除 Schema
- **接口**: `POST /api/cluster/schema/delete`
- **请求参数**: `{ "tenant": "default", "schema_name": "sensor-schema" }`

#### 16.4 Schema 绑定列表
- **接口**: `GET /api/cluster/schema-bind/list`
- **请求参数**: `tenant`、`resource_name`、`schema_name`、`limit`、`page`

#### 16.5 创建 Schema 绑定
- **接口**: `POST /api/cluster/schema-bind/create`
- **请求参数**: `{ "tenant": "default", "schema_name": "sensor-schema", "resource_name": "sensor/+" }`

#### 16.6 删除 Schema 绑定
- **接口**: `POST /api/cluster/schema-bind/delete`
- **请求参数**: `{ "tenant": "default", "schema_name": "sensor-schema", "resource_name": "sensor/+" }`

---

### 17. 租户管理（集群级）

> 以下接口为集群级租户管理，替代原 `/mqtt/tenant/*` 接口。

#### 17.1 租户列表查询
- **接口**: `GET /api/cluster/tenant/list`
- **请求参数**: `tenant_name`、`limit`、`page`、`sort_field`、`sort_by`

#### 17.2 创建租户
- **接口**: `POST /api/cluster/tenant/create`
- **请求参数**:
```json
{
  "tenant_name": "my-tenant",
  "desc": "",
  "max_connections_per_node": 10000,
  "max_create_connection_rate_per_second": 100,
  "max_topics": 10000,
  "max_sessions": 10000,
  "max_publish_rate": 10000
}
```

#### 17.3 删除租户
- **接口**: `POST /api/cluster/tenant/delete`
- **请求参数**: `{ "tenant_name": "my-tenant" }`

---

### 18. 消息管理

#### 18.1 发送消息
- **接口**: `POST /api/cluster/message/send`
- **描述**: 向指定 Topic 发送一条消息。Topic 不存在时自动初始化。
- **请求参数**:
```json
{
  "tenant": "default",
  "topic": "sensor/temperature",
  "payload": "hello world"
}
```
- `tenant`: 租户名，1–256 字符
- `topic`: Topic 名，1–256 字符
- `payload`: 消息内容，最大 1MB（1048576 字节）

- **响应示例**:
```json
{
  "code": 0,
  "data": {
    "offsets": [42]
  },
  "error": null
}
```
- `offsets`: 写入成功的 Offset 列表

---

#### 18.2 读取消息
- **接口**: `POST /api/cluster/message/read`
- **描述**: 从指定 Topic 按 Offset 读取消息，最多返回 100 条。Offset 自动对齐到有效范围（`start_offset`–`end_offset`）。
- **请求参数**:
```json
{
  "tenant": "default",
  "topic": "sensor/temperature",
  "offset": 0
}
```

- **响应示例**:
```json
{
  "code": 0,
  "data": {
    "messages": [
      {
        "offset": 0,
        "content": "hello world",
        "timestamp": 1716451200000
      }
    ]
  },
  "error": null
}
```
- `offset`: 消息的 Offset
- `content`: 消息内容（UTF-8 字符串）
- `timestamp`: 写入时间戳（毫秒）

---

### 19. 共享订阅组

#### 19.1 共享订阅组列表
- **接口**: `GET /api/cluster/share-group/list`
- **描述**: 查询集群内的共享订阅组列表，支持按租户、组名过滤和分页。
- **请求参数**（Query String）:

| 参数 | 类型 | 必填 | 说明 |
|------|------|------|------|
| `tenant` | string | 否 | 按租户名过滤 |
| `group_name` | string | 否 | 按组名模糊匹配 |
| `limit` | u32 | 否 | 每页数量，默认 20 |
| `page` | u32 | 否 | 页码，从 1 开始 |
| `sort_field` | string | 否 | 排序字段：`tenant`、`group_name` |
| `sort_by` | string | 否 | 排序方向：`asc` \| `desc` |

- **响应示例**:
```json
{
  "code": 0,
  "data": {
    "data": [
      {
        "tenant": "default",
        "group_name": "my-group",
        "subject": "sensor/+"
      }
    ],
    "total_count": 1
  },
  "error": null
}
```

---

#### 19.2 共享订阅组详情
- **接口**: `GET /api/cluster/share-group/detail`
- **描述**: 获取指定共享订阅组的详细信息，包括成员列表、当前推送订阅者和推送线程运行状态。
- **请求参数**（Query String）:

| 参数 | 类型 | 必填 | 说明 |
|------|------|------|------|
| `tenant` | string | 是 | 租户名 |
| `group_name` | string | 是 | 共享订阅组名 |

- **响应示例**:
```json
{
  "code": 0,
  "data": {
    "group": {
      "tenant": "default",
      "group_name": "my-group",
      "subject": "sensor/+"
    },
    "members": [
      { "client_id": "client-1", "sub_path": "sensor/+" }
    ],
    "push_subscribers": [],
    "push_thread_info": {
      "total_pushed": 1024,
      "last_pull_time": 1716451200000
    }
  },
  "error": null
}
```
- `push_thread_info`: 仅 NATS 队列组场景下有值，MQTT 共享订阅场景为 `null`

---

### 20. 延迟消息

> 等待稍后投递的消息，覆盖所有节点和所有来源：MQTT 的 `$delayed/<秒数>/<主题>`、mq9 的 `mq9-delay` 头，以及 NATS、Kafka、AMQP 的 `delay` 头（整数秒；AMQP 写在消息属性的 headers 表中）。消息投递或取消后即从列表中移除。

#### 20.1 延迟消息列表
- **接口**: `GET /api/cluster/delay-message/list`
- **请求参数**: `limit`、`page`、`sort_field`、`sort_by`、`filter_field`、`filter_values`、`exact_match`
- `sort_field` 与 `filter_field`: `id` | `tenant` | `protocol` | `target` | `partition` | `due_time`
- **响应示例**:
```json
{ "code": 0, "data": { "data": [ { "id": "4f0c2b1e9a6d4c0b8e2f", "tenant": "default", "protocol": "kafka", "target": "orders", "partition": 0, "due_time": 1765443600 } ], "total_count": 1 } }
```
- `protocol`: `mqtt` | `mq9` | `nats` | `kafka` | `amqp`（旧版本保存的消息为 `unknown`）
- `target`: 消息将投递到的主题、subject 或队列；`partition` 仅 Kafka 消息返回
- `due_time`: 消息到期的时间（Unix 秒）

#### 20.2 取消延迟消息
- **接口**: `POST /api/cluster/delay-message/cancel`
- **描述**: 取消一条正在等待的延迟消息，无论它在哪个节点等待，取消后不再投递。消息不在等待中（从未延迟、已投递或已取消）时返回错误。
- **请求体**: `{ "id": "4f0c2b1e9a6d4c0b8e2f" }`
- **响应**: 成功返回 `"success"`。

---

## 注意事项

1. **响应格式**: 成功时 `code` 为 `0`，`error` 为 `null`；失败时 `code` 为 `100`，`error` 包含错误信息
2. **配置格式**: `config_set` 接口的 `config` 字段必须是有效的 JSON 字符串
3. **热更新**: 部分配置支持热更新，无需重启服务
4. **备份建议**: 修改配置前建议先通过 `config/get` 接口获取当前配置进行备份
5. **租户隔离**: 租户为逻辑隔离，适用于私有化部署场景；SaaS 多租户场景建议使用物理隔离方案
