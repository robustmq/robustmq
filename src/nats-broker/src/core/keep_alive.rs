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

use crate::core::cache::NatsCacheManager;
use crate::core::queue_name::delete_member_by_group;
use crate::core::write_client::write_nats_packet;
use crate::push::manager::NatsSubscribeManager;
use crate::storage::subscribe::NatsSubscribeStorage;
use common_base::error::ResultCommonError;
use common_base::tools::{loop_select_ticket, now_second};
use common_config::broker::broker_config;
use network_server::common::connection_manager::ConnectionManager;
use protocol::nats::packet::NatsPacket;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use tracing::{debug, warn};

const PING_SEND_TIMEOUT: Duration = Duration::from_secs(1);
const ERR_SEND_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct NatsClientKeepAlive {
    connection_manager: Arc<ConnectionManager>,
    cache_manager: Arc<NatsCacheManager>,
    subscribe_manager: Arc<NatsSubscribeManager>,
}

impl NatsClientKeepAlive {
    pub fn new(
        connection_manager: Arc<ConnectionManager>,
        cache_manager: Arc<NatsCacheManager>,
        subscribe_manager: Arc<NatsSubscribeManager>,
    ) -> Self {
        NatsClientKeepAlive {
            connection_manager,
            cache_manager,
            subscribe_manager,
        }
    }

    pub async fn start_heartbeat_check(&self, stop_send: &broadcast::Sender<bool>) {
        let conf = broker_config();
        let tick_ms = conf.nats_runtime.ping_interval * 1000;
        let ac_fn = async || -> ResultCommonError { self.tick().await };
        loop_select_ticket(ac_fn, tick_ms, stop_send).await;
    }

    async fn tick(&self) -> ResultCommonError {
        let conf = broker_config();
        let timeout = conf.nats_runtime.ping_interval * conf.nats_runtime.ping_max;
        let alive_ids = self.close_stale_connections(timeout).await;
        // Only PING connections that completed the CONNECT handshake and have
        // been open for at least one ping interval. Pinging earlier makes the
        // server PING race ahead of the PONG a client expects as the reply to
        // its handshake PING (`nats` CLI / Go client fail with "expected
        // 'PONG', got 'PING'"); nats-server likewise waits a full interval.
        let now = now_second();
        let ping_ids: Vec<u64> = alive_ids
            .into_iter()
            .filter(|id| {
                self.cache_manager
                    .get_connection(*id)
                    .map(|c| {
                        should_server_ping(c.create_time, now, conf.nats_runtime.ping_interval)
                    })
                    .unwrap_or(false)
            })
            .collect();
        self.ping_alive_connections(
            &ping_ids,
            conf.nats_runtime.ping_send_chunk,
            conf.nats_runtime.ping_interval,
        )
        .await;
        Ok(())
    }

    async fn close_stale_connections(&self, timeout_threshold: u64) -> Vec<u64> {
        let now = now_second();
        let mut alive_ids = Vec::new();
        let mut stale_ids = Vec::new();

        for entry in self.connection_manager.connections.iter() {
            let conn = entry.value();
            if !conn.protocol.as_ref().map(|p| p.is_nats()).unwrap_or(false) {
                continue;
            }
            let connect_id = *entry.key();
            let elapsed = now.saturating_sub(conn.last_heartbeat_time);
            if elapsed >= timeout_threshold {
                debug!(
                    connect_id,
                    elapsed, timeout_threshold, "NATS keep-alive timeout, closing connection"
                );
                stale_ids.push(connect_id);
            } else {
                alive_ids.push(connect_id);
            }
        }

        for connect_id in stale_ids {
            self.close_and_cleanup(connect_id).await;
        }

        alive_ids
    }

    async fn close_and_cleanup(&self, connect_id: u64) {
        // close network connection
        send_err_and_close(&self.connection_manager, connect_id).await;

        // remove connection cache
        self.cache_manager.remove_connection(connect_id);

        // remove fanout subscribe
        self.subscribe_manager
            .remove_fanout_by_connection(connect_id);

        // remove queue name subscribe
        self.cleanup_queue_name_subscriptions(connect_id).await;
    }

    async fn cleanup_queue_name_subscriptions(&self, connect_id: u64) {
        let conf = broker_config();
        let storage = NatsSubscribeStorage::new(self.cache_manager.client_pool.clone());
        let subscribes = self
            .subscribe_manager
            .list_subscribes_by_connection(connect_id);

        for sub in subscribes {
            if let Err(e) = storage.delete(conf.broker_id, connect_id, &sub.sid).await {
                warn!(connect_id, sid = %sub.sid, "Failed to delete subscribe: {}", e);
            }
            if sub.queue_group.is_some() {
                if let Err(e) = delete_member_by_group(
                    &self.cache_manager.client_pool,
                    conf.broker_id,
                    connect_id,
                    &sub.sid,
                )
                .await
                {
                    warn!(connect_id, sid = %sub.sid, "Failed to delete share group member: {}", e);
                }
            }
        }
    }

    async fn ping_alive_connections(
        &self,
        alive_ids: &[u64],
        chunk_size: usize,
        ping_interval: u64,
    ) {
        let mut handles = Vec::new();
        for chunk in alive_ids.chunks(chunk_size) {
            let chunk: Vec<u64> = chunk.to_vec();
            let cm = self.connection_manager.clone();
            handles.push(tokio::spawn(async move {
                for connect_id in chunk {
                    send_ping(&cm, connect_id).await;
                }
            }));
        }

        let batch_timeout = Duration::from_secs((ping_interval / 2).max(1));
        let wait_all = async {
            for handle in handles {
                let _ = handle.await;
            }
        };
        if tokio::time::timeout(batch_timeout, wait_all).await.is_err() {
            warn!(
                alive = alive_ids.len(),
                timeout_secs = (ping_interval / 2).max(1),
                "NATS keep-alive PING batch did not finish within timeout"
            );
        }
    }
}

/// Whether the server may send its own PING to a handshaked connection.
fn should_server_ping(connect_time: u64, now: u64, ping_interval: u64) -> bool {
    now.saturating_sub(connect_time) >= ping_interval
}

async fn send_err_and_close(cm: &Arc<ConnectionManager>, connect_id: u64) {
    let send_fut = write_nats_packet(
        cm,
        connect_id,
        NatsPacket::Err("Stale Connection".to_string()),
    );
    match tokio::time::timeout(ERR_SEND_TIMEOUT, send_fut).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => debug!(connect_id, "Failed to send -ERR: {}", e),
        Err(_) => warn!(connect_id, "Timed out sending -ERR on stale connection"),
    }
    cm.close_connect(connect_id).await;
    debug!(
        connect_id,
        "NATS stale connection closed (keep-alive timeout)"
    );
}

async fn send_ping(cm: &Arc<ConnectionManager>, connect_id: u64) {
    let send_fut = write_nats_packet(cm, connect_id, NatsPacket::Ping);
    match tokio::time::timeout(PING_SEND_TIMEOUT, send_fut).await {
        Ok(Ok(())) => debug!(connect_id, "Sent PING to NATS connection"),
        Ok(Err(e)) => debug!(connect_id, "Failed to send PING: {}", e),
        Err(_) => debug!(connect_id, "Timed out sending PING"),
    }
}

#[cfg(test)]
mod ping_tests {
    use super::should_server_ping;

    #[test]
    fn server_ping_waits_one_interval_after_connect() {
        assert!(!should_server_ping(100, 100, 30));
        assert!(!should_server_ping(100, 129, 30));
        assert!(should_server_ping(100, 130, 30));
        assert!(!should_server_ping(200, 100, 30));
    }
}
