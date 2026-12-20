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

use broker_core::cache::NodeCacheManager;
use common_base::error::ResultCommonError;
use common_base::task::TaskSupervisor;
use grpc_clients::pool::ClientPool;
use metadata_struct::connection::NetworkConnectionType;
use network_server::common::channel::RequestChannel;
use network_server::common::connection_manager::ConnectionManager;
use network_server::context::ServerContext;
use network_server::tcp::server::TcpServer;
use protocol::robust::RobustMQProtocol;
use rate_limit::global::GlobalRateLimiterManager;
use std::sync::Arc;
use tokio::sync::broadcast;

pub struct KafkaServerParams {
    pub connection_manager: Arc<ConnectionManager>,
    pub client_pool: Arc<ClientPool>,
    pub broker_cache: Arc<NodeCacheManager>,
    pub global_limit_manager: Arc<GlobalRateLimiterManager>,
    pub task_supervisor: Arc<TaskSupervisor>,
    pub stop_sx: broadcast::Sender<bool>,
    pub request_channel: Arc<RequestChannel>,
}

pub struct KafkaServer {
    tcp_server: TcpServer,
    /// Extra listeners bound to a specific tenant (Advertiser): (server, port).
    advertiser_servers: Vec<(TcpServer, u32)>,
}

impl KafkaServer {
    pub fn new(params: KafkaServerParams) -> Self {
        let server_context = ServerContext {
            connection_manager: params.connection_manager.clone(),
            client_pool: params.client_pool.clone(),
            network_type: NetworkConnectionType::Tcp,
            stop_sx: params.stop_sx.clone(),
            broker_cache: params.broker_cache.clone(),
            request_channel: params.request_channel.clone(),
            global_limit_manager: params.global_limit_manager.clone(),
            task_supervisor: params.task_supervisor.clone(),
        };

        let tcp_server = TcpServer::new(RobustMQProtocol::KAFKA, server_context.clone());

        let mut advertiser_servers = Vec::new();
        let mut used_ports = std::collections::HashSet::new();
        for item in &common_config::broker::broker_config()
            .kafka_runtime
            .advertiser
        {
            if item.tenant.is_empty() || item.tcp_port == 0 {
                continue;
            }
            if !used_ports.insert(item.tcp_port) {
                tracing::warn!(
                    "Skip Kafka advertiser listener for tenant [{}] on duplicated port {}",
                    item.tenant,
                    item.tcp_port
                );
                continue;
            }
            advertiser_servers.push((
                TcpServer::new(RobustMQProtocol::KAFKA, server_context.clone()),
                item.tcp_port,
            ));
        }

        KafkaServer {
            tcp_server,
            advertiser_servers,
        }
    }

    pub async fn start(&self, port: u32) -> ResultCommonError {
        self.tcp_server.start(false, port).await?;
        for (server, advertiser_port) in &self.advertiser_servers {
            server.start(false, *advertiser_port).await?;
        }
        Ok(())
    }

    pub async fn stop(&self) {
        self.tcp_server.stop().await;
        for (server, _) in &self.advertiser_servers {
            server.stop().await;
        }
    }
}
