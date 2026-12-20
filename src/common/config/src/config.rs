// Copyright 2023 RobustMQ Team
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use super::default::{
    default_accept_thread_num, default_broker_id, default_broker_ip, default_channels_per_address,
    default_cluster_name, default_data_path, default_delay_message,
    default_delay_message_initial_retry_delay_sec, default_delay_message_max_retries,
    default_delay_task, default_delay_task_handler_concurrency, default_delay_task_queue_num,
    default_engine_runtime, default_flapping_ban_time, default_flapping_max_connections,
    default_flapping_window_time, default_grpc_port, default_handler_thread_num,
    default_heartbeat_check_time_ms, default_heartbeat_timeout_ms, default_http_port,
    default_keep_alive_default_time, default_keep_alive_default_timeout, default_keep_alive_enable,
    default_keep_alive_max_time, default_limit_max_connection_rate,
    default_limit_max_connections_per_node, default_limit_max_publish_rate,
    default_limit_max_sessions, default_limit_max_topics, default_max_admin_http_uri_rate,
    default_max_connection_per_ip, default_max_message_expiry_interval,
    default_max_network_connection, default_max_network_connection_rate, default_max_packet_size,
    default_max_session_expiry_interval, default_meta_addrs, default_meta_runtime,
    default_mqtt_flapping_detect, default_mqtt_keep_alive, default_mqtt_limit_cluster,
    default_mqtt_limit_tenant, default_mqtt_offline_message, default_mqtt_protocol,
    default_mqtt_quic_port, default_mqtt_runtime, default_mqtt_runtime_password,
    default_mqtt_runtime_user, default_mqtt_schema, default_mqtt_server,
    default_mqtt_slow_subscribe, default_mqtt_system_monitor, default_mqtt_tcp_port,
    default_mqtt_tls_port, default_mqtt_websocket_port, default_mqtt_websockets_port,
    default_network, default_offline_message_enable, default_offline_message_expire_ms,
    default_offline_message_max_num, default_queue_size, default_raft_write_timeout_sec,
    default_receive_max, default_roles, default_runtime, default_schema_echo_log,
    default_schema_enable, default_schema_failed_operation, default_schema_log_level,
    default_schema_strategy, default_session_expiry_interval, default_slow_subscribe_delay_type,
    default_slow_subscribe_record_time, default_storage_expire_scan_task_num,
    default_storage_io_thread_num, default_storage_isr_maintain_interval_ms,
    default_storage_max_segment_size, default_storage_metadata_reconcile_interval_ms,
    default_storage_num_replica_fetchers, default_storage_offset_enable_cache,
    default_storage_replica_fetch_backoff_ms, default_storage_replica_fetch_max_wait_ms,
    default_storage_replica_fetch_min_bytes, default_storage_replica_lag_time_max_ms,
    default_storage_tcp_port, default_system_monitor_cpu_watermark,
    default_system_monitor_memory_watermark, default_system_monitor_topic_interval_ms,
    default_tls_cert, default_tls_key, default_topic_alias_max, default_topic_partition_num,
    default_topic_replica_num,
};
use crate::common::default_log;
use crate::common::Log;
use common_base::enum_type::delay_type::DelayType;
use serde::{Deserialize, Serialize};
use toml::Table;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LLMPlatform {
    OpenAI,
    OpenAIResp,
    Gemini,
    Anthropic,
    Fireworks,
    Together,
    Groq,
    Mimo,
    Nebius,
    Xai,
    DeepSeek,
    Zai,
    BigModel,
    Cohere,
    Ollama,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct LLMConfig {
    pub embedding: Option<String>,
    pub embedding_model_path: Option<String>,

    pub platform: Option<LLMPlatform>,
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
}

impl LLMConfig {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(model) = &self.model {
            if model.trim().is_empty() {
                return Err("model cannot be empty".to_string());
            }
        }

        if let Some(base_url) = &self.base_url {
            if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
                return Err("base_url must start with http:// or https://".to_string());
            }
        }

        if !matches!(self.platform, Some(LLMPlatform::Ollama)) {
            let token = self.token.as_deref().unwrap_or_default().trim();
            if token.is_empty() {
                return Err("token is required for non-ollama platforms".to_string());
            }
        }

        Ok(())
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct BrokerConfig {
    #[serde(default = "default_cluster_name")]
    pub cluster_name: String,

    #[serde(default = "default_broker_id")]
    pub broker_id: u64,

    #[serde(default = "default_broker_ip")]
    pub broker_ip: Option<String>,

    #[serde(default = "default_roles")]
    pub roles: Vec<String>,

    #[serde(default = "default_grpc_port")]
    pub grpc_port: u32,

    #[serde(default = "default_http_port")]
    pub http_port: u32,

    #[serde(default = "default_network")]
    pub broker_network: Network,

    #[serde(default = "default_meta_addrs")]
    pub meta_addrs: Table,

    #[serde(default = "default_log")]
    pub log: Log,

    #[serde(default = "default_runtime")]
    pub runtime: Runtime,

    #[serde(default = "default_data_path")]
    pub data_path: String,

    #[serde(default)]
    pub llm_client: LLMConfig,

    #[serde(default)]
    pub cluster_limit: ClusterLimit,

    #[serde(default)]
    pub admin: AdminConfig,

    #[serde(default = "default_delay_task")]
    pub delay_task: DelayTask,

    #[serde(default = "default_delay_message")]
    pub delay_message: DelayMessageConfig,

    #[serde(default = "default_meta_runtime")]
    pub meta_runtime: MetaRuntime,

    #[serde(default = "default_engine_runtime")]
    pub storage_runtime: StorageRuntime,

    #[serde(default)]
    pub mqtt_runtime: MqttRuntime,

    #[serde(default)]
    pub kafka_runtime: KafkaRuntime,

    #[serde(default)]
    pub amqp_runtime: AmqpRuntime,

    #[serde(default)]
    pub nats_runtime: NatsRuntime,
}

impl Default for BrokerConfig {
    fn default() -> Self {
        Self {
            cluster_name: default_cluster_name(),
            broker_id: default_broker_id(),
            broker_ip: default_broker_ip(),
            roles: default_roles(),
            grpc_port: default_grpc_port(),
            http_port: default_http_port(),
            meta_addrs: default_meta_addrs(),
            log: default_log(),
            runtime: default_runtime(),
            data_path: default_data_path(),
            llm_client: LLMConfig::default(),
            cluster_limit: ClusterLimit::default(),
            delay_task: default_delay_task(),
            delay_message: default_delay_message(),

            meta_runtime: default_meta_runtime(),

            storage_runtime: default_engine_runtime(),

            mqtt_runtime: MqttRuntime::default(),

            kafka_runtime: KafkaRuntime::default(),

            amqp_runtime: AmqpRuntime::default(),

            nats_runtime: NatsRuntime::default(),

            broker_network: default_network(),
            admin: AdminConfig::default(),
        }
    }
}

impl BrokerConfig {
    pub fn get_meta_service_addr(&self) -> Vec<String> {
        self.meta_addrs
            .values()
            .filter_map(|v| v.as_str().map(String::from))
            .collect()
    }

    pub fn is_enable_slow_subscribe_record(&self) -> bool {
        self.mqtt_runtime.slow_subscribe.enable
    }

    pub fn get_slow_subscribe_delay_type(&self) -> DelayType {
        self.mqtt_runtime.slow_subscribe.delay_type
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Runtime {
    #[serde(default)]
    pub server_worker_threads: usize,

    #[serde(default = "default_channels_per_address")]
    pub channels_per_address: usize,

    #[serde(default)]
    pub pprof_enable: bool,

    #[serde(default = "default_topic_partition_num")]
    pub default_topic_partition_num: u32,

    #[serde(default = "default_topic_replica_num")]
    pub default_topic_replica_num: u32,
}

impl Default for Runtime {
    fn default() -> Self {
        default_runtime()
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Network {
    #[serde(default = "default_accept_thread_num")]
    pub accept_thread_num: usize,

    #[serde(default = "default_handler_thread_num")]
    pub handler_thread_num: usize,

    #[serde(default = "default_queue_size")]
    pub queue_size: usize,

    #[serde(default = "default_tls_cert")]
    pub tls_cert: String,

    #[serde(default = "default_tls_key")]
    pub tls_key: String,
}

impl Default for Network {
    fn default() -> Self {
        default_network()
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ClusterLimit {
    #[serde(default = "default_max_network_connection")]
    pub max_network_connection: u64,
    #[serde(default = "default_max_network_connection_rate")]
    pub max_network_connection_rate: u32,
    #[serde(default = "default_max_connection_per_ip")]
    pub max_connection_per_ip: u64,
    #[serde(default = "default_max_admin_http_uri_rate")]
    pub max_admin_http_uri_rate: u32,
}

impl Default for ClusterLimit {
    fn default() -> Self {
        ClusterLimit {
            max_network_connection: 100000000,
            max_network_connection_rate: 10000,
            max_connection_per_ip: 5000,
            max_admin_http_uri_rate: 50,
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct LimitQuota {
    #[serde(default = "default_limit_max_connections_per_node")]
    pub max_connections_per_node: u64,
    #[serde(default = "default_limit_max_connection_rate")]
    pub max_connection_rate: u32,
    #[serde(default = "default_limit_max_topics")]
    pub max_topics: u64,
    #[serde(default = "default_limit_max_sessions")]
    pub max_sessions: u64,
    #[serde(default = "default_limit_max_publish_rate")]
    pub max_publish_rate: u32,
}

impl Default for LimitQuota {
    fn default() -> Self {
        LimitQuota {
            max_connections_per_node: 1000000,
            max_connection_rate: 10000,
            max_topics: 500000,
            max_sessions: 5000000,
            max_publish_rate: 10000,
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct MQTTLimit {
    #[serde(default = "default_mqtt_limit_cluster")]
    pub cluster: LimitQuota,
    #[serde(default = "default_mqtt_limit_tenant")]
    pub tenant: LimitQuota,
}

impl Default for MQTTLimit {
    fn default() -> Self {
        MQTTLimit {
            cluster: LimitQuota {
                max_connections_per_node: 10000000,
                max_connection_rate: 100000,
                max_topics: 5000000,
                max_sessions: 50000000,
                max_publish_rate: 10000,
            },
            tenant: LimitQuota {
                max_connections_per_node: 1000000,
                max_connection_rate: 10000,
                max_topics: 500000,
                max_sessions: 5000000,
                max_publish_rate: 10000,
            },
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct MetaRuntime {
    #[serde(default = "default_heartbeat_timeout_ms")]
    pub heartbeat_timeout_ms: u64,
    #[serde(default = "default_heartbeat_check_time_ms")]
    pub heartbeat_check_time_ms: u64,
    #[serde(default = "default_raft_write_timeout_sec")]
    pub raft_write_timeout_sec: u64,
    #[serde(default = "default_raft_sharded_group_num")]
    pub offset_raft_group_num: u32,
    #[serde(default = "default_raft_sharded_group_num")]
    pub data_raft_group_num: u32,
    #[serde(default = "default_group_offset_expire_sec")]
    pub group_offset_expire_sec: u64,
    #[serde(default = "default_segment_leader_rebalance_interval_ms")]
    pub segment_leader_rebalance_interval_ms: u64,
    #[serde(default = "default_segment_leader_rebalance_max_moves")]
    pub segment_leader_rebalance_max_moves: u32,

    #[serde(default)]
    pub meta_worker_threads: usize,
}

fn default_raft_sharded_group_num() -> u32 {
    1
}

fn default_group_offset_expire_sec() -> u64 {
    7 * 24 * 3600
}

fn default_segment_leader_rebalance_interval_ms() -> u64 {
    60_000
}

fn default_segment_leader_rebalance_max_moves() -> u32 {
    50
}

impl Default for MetaRuntime {
    fn default() -> Self {
        default_meta_runtime()
    }
}

/// A dedicated MQTT listener bound to a single tenant.
///
/// Clients that connect on one of the configured ports are identified as
/// `tenant` without needing a tenant prefix in the client id / username or an
/// MQTT v5 `tenant` user-property. Port `0` means the listener is disabled.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Eq)]
pub struct MqttAdvertiser {
    #[serde(default)]
    pub tenant: String,
    #[serde(default)]
    pub tcp_port: u32,
    #[serde(default)]
    pub tls_port: u32,
}

impl MqttAdvertiser {
    pub fn matches_port(&self, port: u32) -> bool {
        port != 0 && (self.tcp_port == port || self.tls_port == port)
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct MqttServer {
    #[serde(default = "default_mqtt_tcp_port")]
    pub tcp_port: u32,
    #[serde(default = "default_mqtt_tls_port")]
    pub tls_port: u32,
    #[serde(default = "default_mqtt_websocket_port")]
    pub websocket_port: u32,
    #[serde(default = "default_mqtt_websockets_port")]
    pub websockets_port: u32,
    #[serde(default = "default_mqtt_quic_port")]
    pub quic_port: u32,
    #[serde(default)]
    pub advertiser: Vec<MqttAdvertiser>,
}

impl Default for MqttServer {
    fn default() -> Self {
        default_mqtt_server()
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct MqttKeepAlive {
    #[serde(default = "default_keep_alive_enable")]
    pub enable: bool,
    #[serde(default = "default_keep_alive_default_time")]
    pub default_time: u16,
    #[serde(default = "default_keep_alive_max_time")]
    pub max_time: u16,
    #[serde(default = "default_keep_alive_default_timeout")]
    pub default_timeout: u16,
}

impl Default for MqttKeepAlive {
    fn default() -> Self {
        default_mqtt_keep_alive()
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct MqttAuthConfig {
    #[serde(default = "default_mqtt_runtime_user")]
    pub default_user: String,

    #[serde(default = "default_mqtt_runtime_password")]
    pub default_password: String,

    #[serde(default)]
    pub durable_sessions_enable: bool,

    #[serde(default)]
    pub secret_free_login: bool,

    #[serde(default)]
    pub is_self_protection_status: bool,
}

impl Default for MqttAuthConfig {
    fn default() -> Self {
        default_mqtt_runtime()
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct MqttSystemMonitor {
    #[serde(default)]
    pub enable: bool,

    #[serde(default = "default_system_monitor_cpu_watermark")]
    pub os_cpu_high_watermark: f32,

    #[serde(default = "default_system_monitor_memory_watermark")]
    pub os_memory_high_watermark: f32,

    #[serde(default = "default_system_monitor_topic_interval_ms")]
    pub system_topic_interval_ms: u64,
}

impl Default for MqttSystemMonitor {
    fn default() -> Self {
        default_mqtt_system_monitor()
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct MqttOfflineMessage {
    #[serde(default = "default_offline_message_enable")]
    pub enable: bool,

    #[serde(default = "default_offline_message_expire_ms")]
    pub expire_ms: u32,

    #[serde(default = "default_offline_message_max_num")]
    pub max_messages_num: u32,
}

impl Default for MqttOfflineMessage {
    fn default() -> Self {
        default_mqtt_offline_message()
    }
}

impl MqttOfflineMessage {
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(&self).expect("Failed to serialize MqttOfflineMessage")
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct DelayTask {
    #[serde(default = "default_delay_task_queue_num")]
    pub delay_task_queue_num: usize,

    #[serde(default = "default_delay_task_handler_concurrency")]
    pub delay_task_handler_concurrency: usize,
}

impl Default for DelayTask {
    fn default() -> Self {
        default_delay_task()
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct DelayMessageConfig {
    #[serde(default = "default_delay_message_max_retries")]
    pub max_retries: u32,

    #[serde(default = "default_delay_message_initial_retry_delay_sec")]
    pub initial_retry_delay_sec: u64,
}

impl Default for DelayMessageConfig {
    fn default() -> Self {
        default_delay_message()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MqttSchema {
    #[serde(default = "default_schema_enable")]
    pub enable: bool,
    #[serde(default = "default_schema_strategy")]
    pub strategy: SchemaStrategy,
    #[serde(default = "default_schema_failed_operation")]
    pub failed_operation: SchemaFailedOperation,
    #[serde(default = "default_schema_echo_log")]
    pub echo_log: bool,
    #[serde(default = "default_schema_log_level")]
    pub log_level: String,
}

impl Default for MqttSchema {
    fn default() -> Self {
        default_mqtt_schema()
    }
}

impl MqttSchema {
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(&self).expect("Failed to serialize MqttSchema")
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct MqttProtocolConfig {
    #[serde(default = "default_max_session_expiry_interval")]
    pub max_session_expiry_interval: u32,
    #[serde(default = "default_session_expiry_interval")]
    pub default_session_expiry_interval: u32,
    #[serde(default = "default_topic_alias_max")]
    pub topic_alias_max: u16,
    #[serde(default = "default_max_packet_size")]
    pub max_packet_size: u32,
    #[serde(default = "default_receive_max")]
    pub receive_max: u16,
    #[serde(default = "default_max_message_expiry_interval")]
    pub max_message_expiry_interval: u64,
    #[serde(default)]
    pub client_pkid_persistent: bool,
}

impl Default for MqttProtocolConfig {
    fn default() -> Self {
        default_mqtt_protocol()
    }
}

impl MqttProtocolConfig {
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(&self).expect("Failed to serialize MqttProtocolConfig")
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct MqttFlappingDetect {
    #[serde(default)]
    pub enable: bool,
    #[serde(default = "default_flapping_window_time")]
    pub window_time: u32,
    #[serde(default = "default_flapping_max_connections")]
    pub max_client_connections: u64,
    #[serde(default = "default_flapping_ban_time")]
    pub ban_time: u32,
}

impl Default for MqttFlappingDetect {
    fn default() -> Self {
        default_mqtt_flapping_detect()
    }
}

impl MqttFlappingDetect {
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(&self).expect("Failed to serialize MqttFlappingDetect")
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct MqttSlowSubscribeConfig {
    #[serde(default)]
    pub enable: bool,
    #[serde(default = "default_slow_subscribe_record_time")]
    pub record_time: u64,
    #[serde(default = "default_slow_subscribe_delay_type")]
    pub delay_type: DelayType,
}

impl Default for MqttSlowSubscribeConfig {
    fn default() -> Self {
        default_mqtt_slow_subscribe()
    }
}

impl MqttSlowSubscribeConfig {
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(&self).expect("Failed to serialize MqttSlowSubscribeConfig")
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub enum SchemaStrategy {
    #[default]
    ALL,
    Any,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub enum SchemaFailedOperation {
    #[default]
    Discard,
    DisconnectAndDiscard,
    Ignore,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct StorageRuntime {
    #[serde(default = "default_storage_tcp_port")]
    pub tcp_port: u32,
    #[serde(default = "default_storage_max_segment_size")]
    pub max_segment_size: u32,
    #[serde(default = "default_storage_io_thread_num")]
    pub io_thread_num: u32,
    #[serde(default)]
    pub data_path: Vec<String>,
    #[serde(default = "default_storage_offset_enable_cache")]
    pub offset_enable_cache: bool,
    #[serde(default = "default_storage_expire_scan_task_num")]
    pub expire_scan_task_num: usize,
    #[serde(default = "default_storage_num_replica_fetchers")]
    pub num_replica_fetchers: u32,
    #[serde(default = "default_storage_replica_fetch_min_bytes")]
    pub replica_fetch_min_bytes: u64,
    #[serde(default = "default_storage_replica_fetch_max_wait_ms")]
    pub replica_fetch_max_wait_ms: u64,
    #[serde(default = "default_storage_replica_fetch_backoff_ms")]
    pub replica_fetch_backoff_ms: u64,
    #[serde(default = "default_storage_replica_lag_time_max_ms")]
    pub replica_lag_time_max_ms: u64,
    #[serde(default = "default_storage_metadata_reconcile_interval_ms")]
    pub metadata_reconcile_interval_ms: u64,
    #[serde(default = "default_storage_isr_maintain_interval_ms")]
    pub isr_maintain_interval_ms: u64,
}

impl Default for StorageRuntime {
    fn default() -> Self {
        default_engine_runtime()
    }
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct MqttRuntime {
    #[serde(default)]
    pub server: MqttServer,

    #[serde(default)]
    pub keep_alive: MqttKeepAlive,

    #[serde(default)]
    pub auth: MqttAuthConfig,

    #[serde(default)]
    pub offline_message: MqttOfflineMessage,

    #[serde(default)]
    pub slow_subscribe: MqttSlowSubscribeConfig,

    #[serde(default)]
    pub flapping_detect: MqttFlappingDetect,

    #[serde(default)]
    pub protocol: MqttProtocolConfig,

    #[serde(default)]
    pub schema: MqttSchema,

    #[serde(default)]
    pub system_monitor: MqttSystemMonitor,

    #[serde(default)]
    pub limit: MQTTLimit,

    #[serde(default)]
    pub broker_worker_threads: usize,
}

fn default_kafka_tcp_port() -> u32 {
    9092
}

fn default_kafka_max_fetch_bytes() -> u32 {
    4 * 1024 * 1024
}

fn default_kafka_max_message_bytes() -> u32 {
    1_048_588
}

/// A dedicated Kafka listener bound to a single tenant.
///
/// Clients that connect on `tcp_port` are served under `tenant` instead of the
/// default tenant. Port `0` disables the listener.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Eq)]
pub struct KafkaAdvertiser {
    #[serde(default)]
    pub tenant: String,
    #[serde(default)]
    pub tcp_port: u32,
}

impl KafkaAdvertiser {
    pub fn matches_port(&self, port: u32) -> bool {
        port != 0 && self.tcp_port == port
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct KafkaRuntime {
    #[serde(default = "default_kafka_tcp_port")]
    pub tcp_port: u32,
    #[serde(default = "default_kafka_max_fetch_bytes")]
    pub max_fetch_bytes: u32,
    #[serde(default = "default_kafka_max_message_bytes")]
    pub max_message_bytes: u32,
    #[serde(default = "default_kafka_max_describe_topic_partitions")]
    pub max_describe_topic_partitions: u32,
    #[serde(default)]
    pub sasl: KafkaSasl,
    #[serde(default = "default_auto_create_topics_enable")]
    pub auto_create_topics_enable: bool,
    #[serde(default)]
    pub advertiser: Vec<KafkaAdvertiser>,
}

impl Default for KafkaRuntime {
    fn default() -> Self {
        KafkaRuntime {
            tcp_port: default_kafka_tcp_port(),
            max_fetch_bytes: default_kafka_max_fetch_bytes(),
            max_message_bytes: default_kafka_max_message_bytes(),
            max_describe_topic_partitions: default_kafka_max_describe_topic_partitions(),
            sasl: KafkaSasl::default(),
            auto_create_topics_enable: default_auto_create_topics_enable(),
            advertiser: Vec::new(),
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct KafkaSasl {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_kafka_sasl_mechanisms")]
    pub mechanisms: Vec<String>,
}

impl Default for KafkaSasl {
    fn default() -> Self {
        KafkaSasl {
            enabled: false,
            mechanisms: default_kafka_sasl_mechanisms(),
        }
    }
}

fn default_kafka_sasl_mechanisms() -> Vec<String> {
    vec!["SCRAM-SHA-256".to_string(), "SCRAM-SHA-512".to_string()]
}

fn default_auto_create_topics_enable() -> bool {
    true
}

fn default_kafka_max_describe_topic_partitions() -> u32 {
    2000
}

fn default_amqp_tcp_port() -> u32 {
    5672
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct AmqpRuntime {
    #[serde(default = "default_amqp_tcp_port")]
    pub tcp_port: u32,
}

impl Default for AmqpRuntime {
    fn default() -> Self {
        AmqpRuntime {
            tcp_port: default_amqp_tcp_port(),
        }
    }
}

fn default_nats_tcp_port() -> u32 {
    4222
}

fn default_nats_tls_port() -> u32 {
    4223
}

fn default_nats_ws_port() -> u32 {
    4080
}

fn default_nats_wss_port() -> u32 {
    4443
}

fn default_nats_max_payload() -> u64 {
    1024 * 1024
}

fn default_nats_auth_required() -> bool {
    false
}

fn default_nats_ping_interval() -> u64 {
    60
}

fn default_nats_ping_max() -> u64 {
    3
}

fn default_nats_ping_send_chunk() -> usize {
    10000
}

fn default_nats_core_shard_num() -> usize {
    10
}

fn default_nats_push_thread_num() -> usize {
    1
}

fn default_nats_push_queue_thread_num() -> usize {
    10
}

fn default_nats_mq9_mailbox_ttl() -> u64 {
    86400
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct NatsRuntime {
    #[serde(default = "default_nats_tcp_port")]
    pub tcp_port: u32,
    #[serde(default = "default_nats_tls_port")]
    pub tls_port: u32,
    #[serde(default = "default_nats_ws_port")]
    pub ws_port: u32,
    #[serde(default = "default_nats_wss_port")]
    pub wss_port: u32,
    #[serde(default = "default_nats_max_payload")]
    pub max_payload: u64,
    #[serde(default = "default_nats_auth_required")]
    pub auth_required: bool,
    #[serde(default = "default_nats_ping_interval")]
    pub ping_interval: u64,
    #[serde(default = "default_nats_ping_max")]
    pub ping_max: u64,
    #[serde(default = "default_nats_ping_send_chunk")]
    pub ping_send_chunk: usize,
    #[serde(default = "default_nats_core_shard_num")]
    pub core_shard_num: usize,
    #[serde(default = "default_nats_push_thread_num")]
    pub push_thread_num: usize,
    #[serde(default = "default_nats_push_queue_thread_num")]
    pub push_queue_thread_num: usize,
    #[serde(default = "default_nats_mq9_mailbox_ttl")]
    pub mq9_mailbox_default_ttl: u64,
    /// Max publish messages per second per connection for NATS core / mq9.
    /// 0 disables rate limiting.
    #[serde(default)]
    pub publish_rate_limit: u32,
    /// Persist mq9 / NATS security audit records (broker-local).
    #[serde(default = "default_true_value")]
    pub mq9_audit_enable: bool,
}

fn default_true_value() -> bool {
    true
}

impl Default for NatsRuntime {
    fn default() -> Self {
        Self {
            tcp_port: default_nats_tcp_port(),
            tls_port: default_nats_tls_port(),
            ws_port: default_nats_ws_port(),
            wss_port: default_nats_wss_port(),
            max_payload: default_nats_max_payload(),
            auth_required: default_nats_auth_required(),
            ping_interval: default_nats_ping_interval(),
            ping_max: default_nats_ping_max(),
            ping_send_chunk: default_nats_ping_send_chunk(),
            core_shard_num: default_nats_core_shard_num(),
            push_thread_num: default_nats_push_thread_num(),
            push_queue_thread_num: default_nats_push_queue_thread_num(),
            mq9_mailbox_default_ttl: default_nats_mq9_mailbox_ttl(),
            publish_rate_limit: 0,
            mq9_audit_enable: true,
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct AdminConfig {
    #[serde(default = "default_admin_username")]
    pub username: String,

    #[serde(default = "default_admin_password")]
    pub password: String,

    #[serde(default = "default_admin_jwt_secret")]
    pub jwt_secret: String,

    #[serde(default = "default_admin_token_ttl_hours")]
    pub token_ttl_hours: u64,
}

fn default_admin_username() -> String {
    "admin".to_string()
}

fn default_admin_password() -> String {
    "admin".to_string()
}

fn default_admin_jwt_secret() -> String {
    "robustmq-change-me-in-production".to_string()
}

fn default_admin_token_ttl_hours() -> u64 {
    8
}

impl Default for AdminConfig {
    fn default() -> Self {
        Self {
            username: default_admin_username(),
            password: default_admin_password(),
            jwt_secret: default_admin_jwt_secret(),
            token_ttl_hours: default_admin_token_ttl_hours(),
        }
    }
}

#[cfg(test)]
mod tests {
    use common_base::enum_type::delay_type::DelayType;

    use super::*;

    #[test]
    fn mqtt_advertiser_listeners_parse_and_match_ports() {
        let config: BrokerConfig = toml::from_str(
            r#"
            cluster_name = "test"
            broker_id = 1

            [[mqtt_runtime.server.advertiser]]
            tenant = "tenant_a"
            tcp_port = 1884
            tls_port = 1886

            [[mqtt_runtime.server.advertiser]]
            tenant = "tenant_b"
            tcp_port = 1887
            "#,
        )
        .unwrap();

        let advertisers = &config.mqtt_runtime.server.advertiser;
        assert_eq!(advertisers.len(), 2);
        assert_eq!(advertisers[0].tenant, "tenant_a");
        assert!(advertisers[0].matches_port(1884));
        assert!(advertisers[0].matches_port(1886));
        assert!(!advertisers[0].matches_port(1883));
        assert!(!advertisers[0].matches_port(0));
        assert_eq!(advertisers[1].tls_port, 0);
        assert!(advertisers[1].matches_port(1887));
    }

    #[test]
    fn kafka_advertiser_listeners_parse_and_match_ports() {
        let config: BrokerConfig = toml::from_str(
            r#"
            cluster_name = "test"
            broker_id = 1

            [[kafka_runtime.advertiser]]
            tenant = "tenant_a"
            tcp_port = 9094

            [[kafka_runtime.advertiser]]
            tenant = "tenant_b"
            "#,
        )
        .unwrap();

        let advertisers = &config.kafka_runtime.advertiser;
        assert_eq!(advertisers.len(), 2);
        assert_eq!(advertisers[0].tenant, "tenant_a");
        assert!(advertisers[0].matches_port(9094));
        assert!(!advertisers[0].matches_port(9092));
        assert!(!advertisers[0].matches_port(0));
        assert_eq!(advertisers[1].tcp_port, 0);
        assert!(!advertisers[1].matches_port(0));
    }

    #[test]
    fn cluster_limit_default_has_max_connection_per_ip() {
        let limit = ClusterLimit::default();
        assert_eq!(limit.max_connection_per_ip, 5000);
    }

    #[test]
    fn cluster_limit_default_max_network_connection() {
        let limit = ClusterLimit::default();
        assert_eq!(limit.max_network_connection, 100000000);
        assert_eq!(limit.max_network_connection_rate, 10000);
        assert_eq!(limit.max_admin_http_uri_rate, 50);
    }

    #[test]
    fn default_max_connection_per_ip_matches_struct_default() {
        assert_eq!(
            default_max_connection_per_ip(),
            ClusterLimit::default().max_connection_per_ip
        );
    }

    #[test]
    fn llm_config_validation_covers_platform_rules() {
        let ollama = LLMConfig {
            platform: Some(LLMPlatform::Ollama),
            model: Some("llama3".to_string()),
            base_url: Some("http://localhost:11434".to_string()),
            ..Default::default()
        };
        assert_eq!(ollama.validate(), Ok(()));

        let hosted = LLMConfig {
            platform: Some(LLMPlatform::OpenAI),
            model: Some("gpt-4o".to_string()),
            token: Some("test-token".to_string()),
            base_url: Some("https://api.example.com".to_string()),
            ..Default::default()
        };
        assert_eq!(hosted.validate(), Ok(()));
    }

    #[test]
    fn llm_config_validation_rejects_invalid_values() {
        let empty_model = LLMConfig {
            model: Some("   ".to_string()),
            token: Some("test-token".to_string()),
            ..Default::default()
        };
        assert_eq!(
            empty_model.validate(),
            Err("model cannot be empty".to_string())
        );

        let invalid_url = LLMConfig {
            base_url: Some("localhost:11434".to_string()),
            token: Some("test-token".to_string()),
            ..Default::default()
        };
        assert_eq!(
            invalid_url.validate(),
            Err("base_url must start with http:// or https://".to_string())
        );

        let missing_token = LLMConfig {
            platform: Some(LLMPlatform::OpenAI),
            model: Some("gpt-4o".to_string()),
            ..Default::default()
        };
        assert_eq!(
            missing_token.validate(),
            Err("token is required for non-ollama platforms".to_string())
        );
    }

    #[test]
    fn broker_config_accessors_reflect_meta_and_slow_subscribe_settings() {
        let mut config = BrokerConfig::default();
        config.meta_addrs.insert(
            "1".to_string(),
            toml::Value::String("127.0.0.1:1228".to_string()),
        );
        config
            .meta_addrs
            .insert("invalid".to_string(), toml::Value::Integer(1));

        assert_eq!(
            config.get_meta_service_addr(),
            vec!["127.0.0.1:1228".to_string()]
        );
        assert!(!config.is_enable_slow_subscribe_record());
        assert_eq!(config.get_slow_subscribe_delay_type(), DelayType::Whole);

        config.mqtt_runtime.slow_subscribe.enable = true;
        config.mqtt_runtime.slow_subscribe.delay_type = DelayType::Internal;
        assert!(config.is_enable_slow_subscribe_record());
        assert_eq!(config.get_slow_subscribe_delay_type(), DelayType::Internal);
    }

    #[test]
    fn mqtt_configuration_encoders_emit_expected_json() {
        let offline = MqttOfflineMessage::default();
        let offline_json: serde_json::Value = serde_json::from_slice(&offline.encode()).unwrap();
        assert_eq!(offline_json["enable"], true);
        assert_eq!(offline_json["expire_ms"], 0);
        assert_eq!(offline_json["max_messages_num"], 0);

        let schema = MqttSchema::default();
        let schema_json: serde_json::Value = serde_json::from_slice(&schema.encode()).unwrap();
        assert_eq!(schema_json["enable"], true);
        assert_eq!(schema_json["strategy"], "ALL");

        let protocol = MqttProtocolConfig::default();
        let protocol_json: serde_json::Value = serde_json::from_slice(&protocol.encode()).unwrap();
        assert_eq!(protocol_json["topic_alias_max"], 65535);
        assert_eq!(protocol_json["client_pkid_persistent"], false);
    }

    #[test]
    fn mqtt_detection_and_slow_subscribe_encoders_emit_expected_json() {
        let flapping = MqttFlappingDetect::default();
        let flapping_json: serde_json::Value = serde_json::from_slice(&flapping.encode()).unwrap();
        assert_eq!(flapping_json["enable"], false);
        assert_eq!(flapping_json["max_client_connections"], 15);

        let slow_subscribe = MqttSlowSubscribeConfig::default();
        let slow_subscribe_json: serde_json::Value =
            serde_json::from_slice(&slow_subscribe.encode()).unwrap();
        assert_eq!(slow_subscribe_json["enable"], false);
        assert_eq!(slow_subscribe_json["record_time"], 1000);
        assert_eq!(slow_subscribe_json["delay_type"], "Whole");
    }
}
