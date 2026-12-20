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

use super::cache::MQTTCacheManager;
use super::keep_alive::client_keep_live_time;
use crate::core::error::MqttBrokerError;
use crate::core::session::delete_session_by_local;
use crate::core::tool::ResultMqttBrokerError;
use crate::mqtt::connect::build_connect_ack_fail_packet;
use crate::storage::session::{SessionBatcher, SessionStorage};
use crate::subscribe::manager::SubscribeManager;
use common_base::tools::now_second;
use common_base::uuid::unique_id;
use common_security::auth::acl::normalize_source_ip;
use grpc_clients::pool::ClientPool;
use metadata_struct::mqtt::connection::{ConnectionConfig, MQTTConnection};
use metadata_struct::mqtt::session::MqttSession;
use network_server::common::connection_manager::ConnectionManager;
use protocol::mqtt::common::{
    Connect, ConnectProperties, ConnectReturnCode, DisconnectProperties, MqttPacket, MqttProtocol,
};
use std::net::SocketAddr;
use std::sync::Arc;

pub const REQUEST_RESPONSE_PREFIX_NAME: &str = "$SYS/request_response";

#[derive(Clone)]
pub struct DisconnectConnectionContext {
    pub cache_manager: Arc<MQTTCacheManager>,
    pub client_pool: Arc<ClientPool>,
    pub session_batcher: Arc<SessionBatcher>,
    pub connection_manager: Arc<ConnectionManager>,
    pub subscribe_manager: Arc<SubscribeManager>,
    pub disconnect_properties: Option<DisconnectProperties>,
    pub connection: MQTTConnection,
    pub session: MqttSession,
    pub protocol: MqttProtocol,
}

pub async fn build_connection(
    tenant: &str,
    connect_id: u64,
    client_id: String,
    cache_manager: &Arc<MQTTCacheManager>,
    connect: &Connect,
    connect_properties: &Option<ConnectProperties>,
    addr: &SocketAddr,
) -> MQTTConnection {
    let config = cache_manager.node_cache.get_cluster_config();
    let keep_alive = client_keep_live_time(cache_manager, connect.keep_alive).await;
    let (client_receive_maximum, max_packet_size, topic_alias_max, request_problem_info) =
        if let Some(properties) = connect_properties {
            let client_receive_maximum = if let Some(value) = properties.receive_maximum {
                value
            } else {
                config.mqtt_runtime.protocol.receive_max
            };

            let max_packet_size = if let Some(value) = properties.max_packet_size {
                if value > 0 {
                    std::cmp::min(value, config.mqtt_runtime.protocol.max_packet_size)
                } else {
                    config.mqtt_runtime.protocol.max_packet_size
                }
            } else {
                config.mqtt_runtime.protocol.max_packet_size
            };

            let topic_alias_max = if let Some(value) = properties.topic_alias_max {
                if value > 0 {
                    std::cmp::min(value, config.mqtt_runtime.protocol.topic_alias_max)
                } else {
                    config.mqtt_runtime.protocol.topic_alias_max
                }
            } else {
                config.mqtt_runtime.protocol.topic_alias_max
            };

            let request_problem_info = properties.request_problem_info.unwrap_or_default();

            (
                client_receive_maximum,
                max_packet_size,
                topic_alias_max,
                request_problem_info,
            )
        } else {
            (
                config.mqtt_runtime.protocol.receive_max,
                config.mqtt_runtime.protocol.max_packet_size,
                config.mqtt_runtime.protocol.topic_alias_max,
                0,
            )
        };

    let config = ConnectionConfig {
        tenant: tenant.to_string(),
        connect_id,
        client_id: client_id.clone(),
        receive_maximum: client_receive_maximum,
        max_packet_size,
        topic_alias_max,
        request_problem_info,
        keep_alive,
        source_ip_addr: addr.to_string(),
        source_ip: normalize_source_ip(&addr.to_string()),
        clean_session: connect.clean_session,
    };
    MQTTConnection::new(config)
}

pub fn get_client_id(
    protocol: &MqttProtocol,
    clean_session: bool,
    client_id: &str,
    connect_properties: &Option<ConnectProperties>,
) -> (Option<(String, bool)>, Option<MqttPacket>) {
    match protocol {
        MqttProtocol::Mqtt3 => {
            if client_id.is_empty() {
                return (
                    None,
                    Some(build_connect_ack_fail_packet(
                        protocol,
                        ConnectReturnCode::IdentifierRejected,
                        connect_properties,
                        Some("client_id is required for MQTT 3.x".to_string()),
                    )),
                );
            }
            // For MQTT 3.x, client_id is provided by client (non-empty here),
            // so it is NOT an auto-assigned client identifier.
            (Some((client_id.to_owned(), false)), None)
        }

        MqttProtocol::Mqtt4 => {
            if client_id.is_empty() && !clean_session {
                return (
                    None,
                    Some(build_connect_ack_fail_packet(
                        protocol,
                        ConnectReturnCode::IdentifierRejected,
                        connect_properties,
                        Some("client_id is required when clean_session is false".to_string()),
                    )),
                );
            }

            if client_id.is_empty() {
                (Some((unique_id(), true)), None)
            } else {
                (Some((client_id.to_owned(), false)), None)
            }
        }

        MqttProtocol::Mqtt5 => {
            if client_id.is_empty() {
                (Some((unique_id(), true)), None)
            } else {
                (Some((client_id.to_owned(), false)), None)
            }
        }
    }
}

pub fn response_information(connect_properties: &Option<ConnectProperties>) -> Option<String> {
    if let Some(properties) = connect_properties {
        if let Some(request_response_info) = properties.request_response_info {
            if request_response_info == 1 {
                return Some(REQUEST_RESPONSE_PREFIX_NAME.to_string());
            }
        }
    }
    None
}

/// Handle connection teardown and persist session state according to MQTT semantics.
///
/// - MQTT 3.1 / 3.1.1: if `Clean Session = 1`, the session is deleted on disconnect; otherwise the
///   session is kept and marked offline.
/// - MQTT 5.0: the effective Session Expiry Interval used at disconnect time is:
///   `DISCONNECT.properties.session_expiry_interval` (if present) otherwise the value stored in the
///   session (set during CONNECT). If the effective expiry is 0, delete the session immediately;
///   otherwise keep the session, mark it offline, and persist the effective expiry.
pub async fn disconnect_connection(context: DisconnectConnectionContext) -> ResultMqttBrokerError {
    let session_storage = SessionStorage::new(context.client_pool.clone());
    let session_expiry_interval =
        get_session_expiry_interval(&context.session, &context.disconnect_properties);
    let delete = is_delete_session(
        &context.connection,
        &context.protocol,
        session_expiry_interval,
    );
    if delete {
        session_storage
            .delete_session(
                context.connection.tenant.clone(),
                context.connection.client_id.clone(),
            )
            .await?;
        delete_session_by_local(
            &context.cache_manager,
            &context.subscribe_manager,
            &context.connection.tenant,
            &context.connection.client_id,
        );
    } else {
        let mut new_session = context.session.clone();
        if context.protocol.is_mqtt5() {
            new_session.session_expiry_interval = session_expiry_interval as u64;
        }
        new_session.connection_id = None;
        new_session.broker_id = None;
        new_session.reconnect_time = None;
        new_session.distinct_time = Some(now_second());
        context
            .session_batcher
            .set_session(context.connection.client_id.clone(), &new_session)
            .await?;
    }

    context
        .connection_manager
        .close_connect(context.connection.connect_id)
        .await;
    context
        .cache_manager
        .remove_connection(context.connection.connect_id);
    // Wake any in-flight QoS1/QoS2 push waiters for this client instead of
    // letting them block the bucket push thread until the ack timeout.
    context
        .cache_manager
        .pkid_manager
        .clear_publish_to_client_ack_waiters(&context.connection.client_id);
    Ok(())
}

pub fn build_server_disconnect_conn_context(
    cache_manager: &Arc<MQTTCacheManager>,
    client_pool: &Arc<ClientPool>,
    session_batcher: &Arc<SessionBatcher>,
    connection_manager: &Arc<ConnectionManager>,
    subscribe_manager: &Arc<SubscribeManager>,
    connect_id: u64,
    protocol: &MqttProtocol,
) -> Result<DisconnectConnectionContext, MqttBrokerError> {
    let connection = if let Some(connection) = cache_manager.get_connection(connect_id) {
        connection
    } else {
        return Err(MqttBrokerError::NotFoundConnectionInCache(connect_id));
    };

    let session = if let Some(session) = cache_manager.get_session_info(&connection.client_id) {
        session
    } else {
        return Err(MqttBrokerError::SessionDoesNotExist);
    };

    let disconnect_properties = Some(DisconnectProperties {
        session_expiry_interval: Some(session.session_expiry_interval as u32),
        ..Default::default()
    });

    Ok(DisconnectConnectionContext {
        cache_manager: cache_manager.clone(),
        client_pool: client_pool.clone(),
        session_batcher: session_batcher.clone(),
        connection_manager: connection_manager.clone(),
        subscribe_manager: subscribe_manager.clone(),
        disconnect_properties,
        connection,
        session,
        protocol: protocol.clone(),
    })
}

pub fn is_request_problem_info(cache_manager: &Arc<MQTTCacheManager>, connect_id: u64) -> bool {
    if let Some(connection) = cache_manager.get_connection(connect_id) {
        return connection.is_response_problem_info();
    }
    false
}

fn is_delete_session(
    connection: &MQTTConnection,
    protocol: &MqttProtocol,
    session_expiry_interval: u32,
) -> bool {
    if (protocol.is_mqtt3() || protocol.is_mqtt4()) && connection.clean_session {
        return true;
    }

    if protocol.is_mqtt5() && session_expiry_interval == 0 {
        return true;
    }
    false
}

fn get_session_expiry_interval(
    session: &MqttSession,
    disconnect_properties: &Option<DisconnectProperties>,
) -> u32 {
    if let Some(properties) = disconnect_properties {
        if let Some(expiry) = properties.session_expiry_interval {
            return expiry;
        }
    }
    session.session_expiry_interval as u32
}

#[cfg(test)]
mod test {
    use super::{
        build_connection, get_session_expiry_interval, is_delete_session, response_information,
        REQUEST_RESPONSE_PREFIX_NAME,
    };
    use crate::core::tool::test_build_mqtt_cache_manager;
    use common_config::broker::default_broker_config;
    use metadata_struct::mqtt::connection::{ConnectionConfig, MQTTConnection};
    use metadata_struct::mqtt::session::MqttSession;
    use protocol::mqtt::common::{Connect, ConnectProperties};
    use protocol::mqtt::common::{DisconnectProperties, MqttProtocol};

    #[tokio::test]
    pub async fn build_connection_test() {
        let connect_id = 1;
        let client_id = "client_id-***".to_string();
        let cluster = default_broker_config();
        println!("{cluster:?}");
        let cache_manager = test_build_mqtt_cache_manager().await;
        let connect = Connect {
            keep_alive: 10,
            client_id: client_id.clone(),
            clean_session: true,
        };
        let connect_properties = ConnectProperties {
            session_expiry_interval: Some(60),
            receive_maximum: Some(100),
            max_packet_size: Some(100),
            request_problem_info: Some(0),
            request_response_info: Some(0),
            topic_alias_max: Some(100),
            user_properties: Vec::new(),
            authentication_method: None,
            authentication_data: None,
        };
        let addr = "0.0.0.0:8080".to_string().parse().unwrap();
        let mut conn = build_connection(
            "tenant1",
            connect_id,
            client_id.clone(),
            &cache_manager,
            &connect,
            &Some(connect_properties),
            &addr,
        )
        .await;
        assert_eq!(conn.connect_id, connect_id);
        assert_eq!(conn.client_id, client_id);
        assert!(!conn.is_login);
        conn.login_success("".into());
        assert!(conn.is_login);
        assert_eq!(conn.keep_alive, 10);
        assert_eq!(conn.client_max_receive_maximum, 100);
        assert_eq!(conn.max_packet_size, 100);
        assert_eq!(conn.topic_alias_max, 100);
        assert_eq!(conn.request_problem_info, 0);
    }

    #[tokio::test]
    pub async fn get_client_id_test() {
        let (data, resp) = super::get_client_id(
            &protocol::mqtt::common::MqttProtocol::Mqtt3,
            true,
            "",
            &None,
        );
        assert!(data.is_none());
        assert!(resp.is_some());

        let (data, resp) = super::get_client_id(
            &protocol::mqtt::common::MqttProtocol::Mqtt4,
            false,
            "",
            &None,
        );
        assert!(data.is_none());
        assert!(resp.is_some());

        let (data, resp) = super::get_client_id(
            &protocol::mqtt::common::MqttProtocol::Mqtt4,
            true,
            "",
            &None,
        );
        assert!(resp.is_none());
        let (cid, auto) = data.unwrap();
        assert!(!cid.is_empty());
        assert!(auto);

        let (data, resp) = super::get_client_id(
            &protocol::mqtt::common::MqttProtocol::Mqtt5,
            true,
            "",
            &None,
        );
        assert!(resp.is_none());
        let (cid, auto) = data.unwrap();
        assert!(!cid.is_empty());
        assert!(auto);
    }

    #[tokio::test]
    pub async fn response_information_test() {
        let connect_properties = ConnectProperties {
            request_response_info: Some(1),
            ..Default::default()
        };
        let res = response_information(&Some(connect_properties));
        assert_eq!(res.unwrap(), REQUEST_RESPONSE_PREFIX_NAME.to_string());

        let res = response_information(&Some(ConnectProperties::default()));
        assert!(res.is_none());

        let connect_properties = ConnectProperties {
            request_response_info: Some(0),
            ..Default::default()
        };
        let res = response_information(&Some(connect_properties));
        assert!(res.is_none());
    }

    #[test]
    fn session_expiry_prefers_disconnect_property() {
        let session = MqttSession::new("tenant".into(), "client".into(), 60, false, None, true);
        assert_eq!(get_session_expiry_interval(&session, &None), 60);
        assert_eq!(
            get_session_expiry_interval(
                &session,
                &Some(DisconnectProperties {
                    session_expiry_interval: Some(5),
                    ..Default::default()
                }),
            ),
            5
        );
    }

    #[test]
    fn session_delete_rules_match_mqtt_version() {
        let clean = MQTTConnection::new(ConnectionConfig {
            tenant: "tenant".into(),
            connect_id: 1,
            client_id: "client".into(),
            receive_maximum: 10,
            max_packet_size: 1024,
            topic_alias_max: 10,
            request_problem_info: 0,
            keep_alive: 60,
            source_ip_addr: "127.0.0.1:1883".into(),
            source_ip: "127.0.0.1".into(),
            clean_session: true,
        });
        let persistent = MQTTConnection {
            clean_session: false,
            ..clean.clone()
        };

        assert!(is_delete_session(&clean, &MqttProtocol::Mqtt3, 60));
        assert!(is_delete_session(&clean, &MqttProtocol::Mqtt4, 60));
        assert!(!is_delete_session(&persistent, &MqttProtocol::Mqtt4, 60));
        assert!(is_delete_session(&persistent, &MqttProtocol::Mqtt5, 0));
        assert!(!is_delete_session(&persistent, &MqttProtocol::Mqtt5, 60));
    }
}
