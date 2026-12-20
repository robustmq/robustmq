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

use crate::cache::NodeCacheManager;
use common_base::error::common::CommonError;
use common_base::tools::{get_local_ip, now_second};
use common_config::broker::broker_config;
use common_config::config::BrokerConfig;
use grpc_clients::meta::common::call::{
    cluster_status, delete_resource_config, get_resource_config, heartbeat, kv_set, leave_cluster,
    node_list, register_node, set_resource_config, unregister_node,
};
use grpc_clients::pool::ClientPool;
use metadata_struct::meta::extend::{
    KafkaAdvertiserNodeExtend, KafkaNodeExtend, MqttNodeExtend, NatsNodeExtend, NodeExtend,
};
use metadata_struct::meta::node::BrokerNode;
use protocol::meta::meta_service_common::{
    ClusterStatusRequest, DeleteResourceConfigRequest, GetResourceConfigRequest, HeartbeatRequest,
    LeaveClusterRequest, NodeListRequest, RegisterNodeRequest, SetRequest,
    SetResourceConfigRequest, UnRegisterNodeRequest,
};
use std::sync::Arc;

pub struct ClusterStorage {
    client_pool: Arc<ClientPool>,
}

impl ClusterStorage {
    pub fn new(client_pool: Arc<ClientPool>) -> Self {
        ClusterStorage { client_pool }
    }

    pub async fn meta_cluster_status(&self) -> Result<String, CommonError> {
        let request = ClusterStatusRequest {};
        let conf = broker_config();
        let reply =
            cluster_status(&self.client_pool, &conf.get_meta_service_addr(), request).await?;
        Ok(reply.content)
    }

    pub async fn raft_ping(&self) -> Result<(), CommonError> {
        let conf = broker_config();
        let request = SetRequest {
            key: "__robustmq_raft_ping__".to_string(),
            value: "1".to_string(),
        };
        kv_set(&self.client_pool, &conf.get_meta_service_addr(), request).await?;
        Ok(())
    }

    pub async fn node_list(&self) -> Result<Vec<BrokerNode>, CommonError> {
        let conf = broker_config();
        let request = NodeListRequest {};

        let reply = node_list(&self.client_pool, &conf.get_meta_service_addr(), request).await?;

        let mut node_list: Vec<BrokerNode> = Vec::new();
        for node in reply.nodes {
            let data = BrokerNode::decode(&node)?;
            node_list.push(data);
        }

        Ok(node_list)
    }

    /// Permanently remove a node from the Raft cluster (scale-in). The meta
    /// Leader removes it from every shard's membership; quorum safety is enforced
    /// on the meta side. Intended for a node that is already stopped/retired.
    pub async fn leave_cluster(&self, node_id: u64) -> Result<(), CommonError> {
        let conf = broker_config();
        let request = LeaveClusterRequest { node_id };
        leave_cluster(&self.client_pool, &conf.get_meta_service_addr(), request).await?;
        Ok(())
    }

    /// Returns the node plus the broker_epoch meta assigned.
    pub async fn register_node(
        &self,
        cache_manager: &Arc<NodeCacheManager>,
        config: &BrokerConfig,
    ) -> Result<(BrokerNode, u64), CommonError> {
        let local_ip = config.broker_ip.clone().unwrap_or_else(get_local_ip);
        let extend = NodeExtend {
            mqtt: MqttNodeExtend {
                grpc_addr: format!("{}:{}", local_ip, config.grpc_port),
                mqtt_addr: format!("{}:{}", local_ip, config.mqtt_runtime.server.tcp_port),
                mqtts_addr: format!("{}:{}", local_ip, config.mqtt_runtime.server.tls_port),
                websocket_addr: format!(
                    "{}:{}",
                    local_ip, config.mqtt_runtime.server.websocket_port
                ),
                websockets_addr: format!(
                    "{}:{}",
                    local_ip, config.mqtt_runtime.server.websockets_port
                ),
                quic_addr: format!("{}:{}", local_ip, config.mqtt_runtime.server.quic_port),
            },
            nats: NatsNodeExtend {
                tcp_addr: format!("{}:{}", local_ip, config.nats_runtime.tcp_port),
                tls_addr: format!("{}:{}", local_ip, config.nats_runtime.tls_port),
                ws_addr: format!("{}:{}", local_ip, config.nats_runtime.ws_port),
                wss_addr: format!("{}:{}", local_ip, config.nats_runtime.wss_port),
            },
            kafka: KafkaNodeExtend {
                tcp_addr: format!("{}:{}", local_ip, config.kafka_runtime.tcp_port),
                advertiser: config
                    .kafka_runtime
                    .advertiser
                    .iter()
                    .filter(|item| !item.tenant.is_empty() && item.tcp_port != 0)
                    .map(|item| KafkaAdvertiserNodeExtend {
                        tenant: item.tenant.clone(),
                        tcp_addr: format!("{}:{}", local_ip, item.tcp_port),
                    })
                    .collect(),
            },
        };

        let node = BrokerNode {
            roles: config.roles.clone(),
            node_ip: local_ip.clone(),
            node_id: config.broker_id,
            grpc_addr: format!("{}:{}", local_ip, config.grpc_port),
            http_addr: format!("{}:{}", local_ip, config.http_port),
            engine_addr: format!("{}:{}", local_ip, config.storage_runtime.tcp_port),
            extend,
            start_time: cache_manager.get_start_time(),
            register_time: now_second(),
            storage_fold: config.storage_runtime.data_path.clone(),
        };

        let req = RegisterNodeRequest {
            node: node.encode()?,
        };
        let reply = register_node(
            &self.client_pool,
            &config.get_meta_service_addr(),
            req.clone(),
        )
        .await?;
        Ok((node, reply.broker_epoch))
    }

    pub async fn unregister_node(&self, config: &BrokerConfig) -> Result<(), CommonError> {
        let req = UnRegisterNodeRequest {
            node_id: config.broker_id,
        };

        unregister_node(&self.client_pool, &config.get_meta_service_addr(), req).await?;
        Ok(())
    }

    pub async fn heartbeat(&self) -> Result<(), CommonError> {
        let config = broker_config();
        let req = HeartbeatRequest {
            node_id: config.broker_id,
        };

        // Send the heartbeat to EVERY meta node, not just one. The heartbeat only
        // refreshes the in-memory `node_heartbeat` table on the meta node that
        // handles it (it is not raft-replicated), and the expiry check runs solely
        // on the metadata leader. A single-target heartbeat that lands on a follower
        // leaves the leader's table stale, so after a leadership change the leader
        // wrongly expires every node every `heartbeat_timeout_ms`, causing endless
        // leader/ISR churn. Refreshing all nodes keeps the current — and any future —
        // leader's table fresh. Succeeds if at least one meta node ack'd.
        let addrs = config.get_meta_service_addr();
        let mut acked = false;
        let mut last_err: Option<CommonError> = None;
        for addr in &addrs {
            match heartbeat(&self.client_pool, std::slice::from_ref(addr), req).await {
                Ok(_) => acked = true,
                Err(e) => last_err = Some(e),
            }
        }
        if acked {
            Ok(())
        } else {
            Err(last_err
                .unwrap_or_else(|| CommonError::CommonError("no meta service addr".to_string())))
        }
    }

    pub async fn set_dynamic_config(
        &self,
        resource: &str,
        data: Vec<u8>,
    ) -> Result<(), CommonError> {
        let config = broker_config();
        let resources = self.dynamic_config_resources(resource);
        let request = SetResourceConfigRequest {
            resources,
            config: data,
        };

        set_resource_config(&self.client_pool, &config.get_meta_service_addr(), request).await?;

        Ok(())
    }

    pub async fn delete_dynamic_config(&self, resource: &str) -> Result<(), CommonError> {
        let config = broker_config();
        let resources = self.dynamic_config_resources(resource);
        let request = DeleteResourceConfigRequest { resources };

        delete_resource_config(&self.client_pool, &config.get_meta_service_addr(), request).await?;
        Ok(())
    }

    pub async fn get_dynamic_config(&self, resource: &str) -> Result<Vec<u8>, CommonError> {
        let config = broker_config();
        let resources = self.dynamic_config_resources(resource);
        let request = GetResourceConfigRequest { resources };

        let reply =
            get_resource_config(&self.client_pool, &config.get_meta_service_addr(), request)
                .await?;
        Ok(reply.config)
    }

    fn dynamic_config_resources(&self, resource: &str) -> Vec<String> {
        vec!["cluster".to_string(), resource.to_string()]
    }
}
