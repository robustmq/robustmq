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

use super::{MqttService, MqttServiceConnectContext};
use crate::core::cache::{ConnectionLiveTime, MQTTCacheManager};
use crate::core::connection::response_information;
use crate::core::connection::{build_connection, get_client_id};
use crate::core::content_type::payload_format_indicator_check_by_lastwill;
use crate::core::error::MqttBrokerError;
use crate::core::event::st_report_connected_event;
use crate::core::flapping_detect::check_flapping_detect;
use crate::core::keep_alive::send_disconnect_packet;
use crate::core::last_will::save_last_will_message;
use crate::core::limit::connection_total_num_limit;
use crate::core::security::{security_check_connect, ConnectAuthResult};
use crate::core::session::{session_process, BuildSessionContext};
use crate::core::string_validator::{validate_client_id, validate_password, validate_username};
use crate::core::sub_auto::try_auto_subscribe;
use crate::core::tenant::{get_tenant_info, try_decode_client_id};
use crate::core::topic::topic_name_validator;
use common_base::tools::now_second;
use common_config::config::BrokerConfig;
use common_metrics::mqtt::auth::{record_mqtt_auth_failed, record_mqtt_auth_success};
use protocol::mqtt::common::{
    ConnAck, ConnAckProperties, Connect, ConnectProperties, ConnectReturnCode,
    DisconnectReasonCode, LastWill, LastWillProperties, Login, MqttPacket, MqttProtocol,
};
use rate_limit::mqtt::MQTTRateLimiterManager;
use std::cmp::min;
use std::sync::Arc;
use tracing::warn;

impl MqttService {
    pub async fn connect(&self, context: MqttServiceConnectContext) -> MqttPacket {
        let cluster = self.cache_manager.node_cache.get_cluster_config();

        if let Some(res) = connect_validator(
            &self.protocol,
            &cluster,
            &context.connect,
            &context.connect_properties,
            &context.last_will,
            &context.last_will_properties,
            &context.login,
        ) {
            return res;
        }

        // client id
        let (data, resp) = get_client_id(
            &self.protocol,
            context.connect.clean_session,
            &context.connect.client_id,
            &context.connect_properties,
        );

        if let Some(pkt) = resp {
            return pkt;
        }

        let Some((mut client_id, new_client_id)) = data else {
            return build_connect_ack_fail_packet(
                &self.protocol,
                ConnectReturnCode::UnspecifiedError,
                &context.connect_properties,
                Some("get_client_id returned empty result".to_string()),
            );
        };

        // decode tenant
        let listen_port = self
            .connection_manager
            .get_connect(context.connect_id)
            .map(|c| c.listen_port)
            .unwrap_or(0);
        let tenant = match get_tenant_info(
            &self.cache_manager,
            &client_id,
            &context.connect_properties,
            &context.login,
            listen_port,
        ) {
            Ok(tenant) => tenant,
            Err(e) => {
                return build_connect_ack_fail_packet(
                    &self.protocol,
                    ConnectReturnCode::UnspecifiedError,
                    &context.connect_properties,
                    Some(e.to_string()),
                );
            }
        };

        if let Some(pkt) = check_connection_limit(
            &self.cache_manager,
            &self.limit_manager,
            &self.protocol,
            &tenant.tenant_name,
            &context.connect_properties,
        )
        .await
        {
            return pkt;
        }

        client_id = try_decode_client_id(&client_id);

        let connect_lock = self.cache_manager.client_connect_lock(&client_id);
        let _connect_guard = connect_lock.lock().await;

        // build connection
        let connection = build_connection(
            &tenant.tenant_name,
            context.connect_id,
            client_id.clone(),
            &self.cache_manager,
            &context.connect,
            &context.connect_properties,
            &context.addr,
        )
        .await;

        // flapping detect check
        if cluster.mqtt_runtime.flapping_detect.enable {
            if let Err(e) = check_flapping_detect(
                &tenant.tenant_name,
                context.connect.client_id.clone(),
                &self.cache_manager,
                &self.security_manager,
                &self.rocksdb_engine_handler,
            )
            .await
            {
                return build_connect_ack_fail_packet(
                    &self.protocol,
                    ConnectReturnCode::ConnectionRateExceeded,
                    &context.connect_properties,
                    Some(e.to_string()),
                );
            }
        }
        // auth check (blacklist + login)
        match security_check_connect(
            &self.security_manager,
            &self.cache_manager.node_cache,
            &tenant.tenant_name,
            &connection.client_id,
            &connection.source_ip,
            &context.login,
            &context.connect_properties,
        )
        .await
        {
            Ok(ConnectAuthResult::Allowed) => {
                record_mqtt_auth_success();
            }
            Ok(ConnectAuthResult::Banned) => {
                record_mqtt_auth_failed();
                return build_connect_ack_fail_packet(
                    &self.protocol,
                    ConnectReturnCode::Banned,
                    &context.connect_properties,
                    Some("client is banned".to_string()),
                );
            }
            Ok(ConnectAuthResult::NotAuthorized) => {
                record_mqtt_auth_failed();
                return build_connect_ack_fail_packet(
                    &self.protocol,
                    ConnectReturnCode::NotAuthorized,
                    &context.connect_properties,
                    Some("login not authorized".to_string()),
                );
            }
            Err(e) => {
                return build_connect_ack_fail_packet(
                    &self.protocol,
                    ConnectReturnCode::ServerUnavailable,
                    &context.connect_properties,
                    Some(e.to_string()),
                );
            }
        }

        take_over_existing_connection(
            &self.cache_manager,
            &self.connection_manager,
            &client_id,
            context.connect_id,
        )
        .await;

        // session process
        let (session, new_session) = match session_process(
            &self.protocol,
            BuildSessionContext {
                tenant: tenant.tenant_name.clone(),
                connect_id: context.connect_id,
                client_id: client_id.clone(),
                connect: context.connect.clone(),
                connect_properties: context.connect_properties.clone(),
                last_will: context.last_will.clone(),
                last_will_properties: context.last_will_properties.clone(),
                client_pool: self.client_pool.clone(),
                session_batcher: self.session_batcher.clone(),
                cache_manager: self.cache_manager.clone(),
                subscribe_manager: self.subscribe_manager.clone(),
            },
        )
        .await
        {
            Ok((session, new_session)) => (session, new_session),
            Err(e) => {
                return build_connect_ack_fail_packet(
                    &self.protocol,
                    ConnectReturnCode::ServerUnavailable,
                    &context.connect_properties,
                    Some(e.to_string()),
                );
            }
        };
        if let Err(e) = save_last_will_message(
            &tenant.tenant_name,
            &client_id,
            &context.last_will,
            &context.last_will_properties,
            &self.storage_driver_manager,
        )
        .await
        {
            return build_connect_ack_fail_packet(
                &self.protocol,
                ConnectReturnCode::UnspecifiedError,
                &context.connect_properties,
                Some(e.to_string()),
            );
        }
        if let Err(e) = try_auto_subscribe(
            client_id.clone(),
            &tenant.tenant_name,
            &context.login,
            context.addr.ip().to_string(),
            &self.protocol,
            &self.client_pool,
            &self.cache_manager,
            &self.subscribe_manager,
        )
        .await
        {
            return build_connect_ack_fail_packet(
                &self.protocol,
                ConnectReturnCode::UnspecifiedError,
                &context.connect_properties,
                Some(e.to_string()),
            );
        }
        let live_time = ConnectionLiveTime {
            protocol: self.protocol.clone(),
            keep_live: context.connect.keep_alive,
            heartbeat: now_second(),
        };
        self.cache_manager
            .report_heartbeat(client_id.clone(), live_time);
        self.cache_manager.add_session(&client_id, &session);
        self.cache_manager
            .add_connection(context.connect_id, connection.clone());
        st_report_connected_event(
            &self.event_manager,
            &self.connection_manager,
            context.connect_id,
            &connection,
            &session,
        )
        .await;

        build_connect_ack_success_packet(ResponsePacketMqttConnectSuccessContext {
            protocol: self.protocol.clone(),
            cluster: cluster.clone(),
            client_id: client_id.clone(),
            auto_client_id: new_client_id,
            session_expiry_interval: session.session_expiry_interval as u32,
            session_present: !new_session,
            keep_alive: connection.keep_alive,
            connect_properties: context.connect_properties.clone(),
        })
    }
}

async fn take_over_existing_connection(
    cache_manager: &Arc<MQTTCacheManager>,
    connection_manager: &Arc<network_server::common::connection_manager::ConnectionManager>,
    client_id: &str,
    new_connect_id: u64,
) {
    let Some(previous_connect_id) = cache_manager
        .get_connect_id(client_id)
        .filter(|connect_id| *connect_id != new_connect_id)
    else {
        return;
    };

    if let Some(previous_network) = connection_manager.get_connect(previous_connect_id) {
        if previous_network.is_mqtt5() {
            let packet = crate::mqtt::disconnect::build_distinct_packet(
                cache_manager,
                previous_connect_id,
                &MqttProtocol::Mqtt5,
                Some(DisconnectReasonCode::SessionTakenOver),
                None,
                Some("session taken over by a new connection".to_string()),
            );
            send_disconnect_packet(
                connection_manager,
                &previous_network,
                previous_connect_id,
                packet,
            )
            .await;
        }
    }

    connection_manager.close_connect(previous_connect_id).await;
    cache_manager.remove_connection(previous_connect_id);
    cache_manager
        .pkid_manager
        .clear_publish_to_client_ack_waiters(client_id);
}

async fn check_connection_limit(
    cache_manager: &Arc<MQTTCacheManager>,
    limit_manager: &Arc<MQTTRateLimiterManager>,
    protocol: &MqttProtocol,
    tenant_name: &str,
    connect_properties: &Option<ConnectProperties>,
) -> Option<MqttPacket> {
    if connection_total_num_limit(cache_manager, tenant_name).await {
        return Some(build_connect_ack_fail_packet(
            protocol,
            ConnectReturnCode::QuotaExceeded,
            connect_properties,
            Some(format!(
                "Connection limit exceeded for tenant [{}]",
                tenant_name
            )),
        ));
    }

    if let Err(e) = limit_manager.connection_rate_limit(tenant_name).await {
        return Some(build_connect_ack_fail_packet(
            protocol,
            ConnectReturnCode::ConnectionRateExceeded,
            connect_properties,
            Some(e.to_string()),
        ));
    }

    None
}

#[derive(Clone)]
struct ResponsePacketMqttConnectSuccessContext {
    pub protocol: MqttProtocol,
    pub cluster: BrokerConfig,
    pub client_id: String,
    pub auto_client_id: bool,
    pub session_expiry_interval: u32,
    pub session_present: bool,
    pub keep_alive: u16,
    pub connect_properties: Option<ConnectProperties>,
}

fn build_connect_ack_success_packet(
    context: ResponsePacketMqttConnectSuccessContext,
) -> MqttPacket {
    if !context.protocol.is_mqtt5() {
        return MqttPacket::ConnAck(
            ConnAck {
                session_present: context.session_present,
                code: ConnectReturnCode::Success,
            },
            None,
        );
    }

    let assigned_client_identifier = if context.auto_client_id {
        Some(context.client_id)
    } else {
        None
    };

    let properties = ConnAckProperties {
        session_expiry_interval: Some(context.session_expiry_interval),
        receive_max: Some(context.cluster.mqtt_runtime.protocol.receive_max),
        max_qos: Some(2),
        retain_available: Some(1),
        max_packet_size: Some(context.cluster.mqtt_runtime.protocol.max_packet_size),
        assigned_client_identifier,
        topic_alias_max: Some(context.cluster.mqtt_runtime.protocol.topic_alias_max),
        reason_string: None,
        user_properties: Vec::new(),
        wildcard_subscription_available: Some(1),
        subscription_identifiers_available: Some(1),
        shared_subscription_available: Some(1),
        server_keep_alive: Some(context.keep_alive),
        response_information: response_information(&context.connect_properties),
        server_reference: None,
        authentication_method: None,
        authentication_data: None,
    };
    MqttPacket::ConnAck(
        ConnAck {
            session_present: context.session_present,
            code: ConnectReturnCode::Success,
        },
        Some(properties),
    )
}

#[cfg(test)]
mod takeover_tests {
    use super::take_over_existing_connection;
    use crate::core::cache::MQTTCacheManager;
    use crate::core::tool::test_build_mqtt_cache_manager;
    use metadata_struct::connection::{NetworkConnection, NetworkConnectionType};
    use metadata_struct::mqtt::connection::{ConnectionConfig, MQTTConnection};
    use metadata_struct::mqtt::session::MqttSession;
    use metadata_struct::tenant::DEFAULT_TENANT;
    use network_server::common::connection_manager::ConnectionManager;
    use protocol::robust::RobustMQProtocol;
    use std::sync::Arc;

    #[tokio::test]
    async fn takeover_closes_previous_connection_without_removing_session() {
        let cache_manager: Arc<MQTTCacheManager> = test_build_mqtt_cache_manager().await;
        let connection_manager = Arc::new(ConnectionManager::new());
        let client_id = "takeover-client";

        let session = MqttSession::new(
            DEFAULT_TENANT.to_string(),
            client_id.to_string(),
            60,
            false,
            None,
            true,
        );
        cache_manager.add_session(client_id, &session);

        let network = NetworkConnection::new(
            NetworkConnectionType::Tcp,
            "127.0.0.1:1883".parse().unwrap(),
            None,
        );
        let previous_connect_id = network.connection_id();
        let mut network = network;
        network.set_protocol(RobustMQProtocol::MQTT5);
        connection_manager.add_connection(network);

        let connection = MQTTConnection::new(ConnectionConfig {
            tenant: DEFAULT_TENANT.to_string(),
            connect_id: previous_connect_id,
            client_id: client_id.to_string(),
            receive_maximum: 10,
            max_packet_size: 1024,
            topic_alias_max: 10,
            request_problem_info: 1,
            keep_alive: 60,
            source_ip_addr: "127.0.0.1:1883".to_string(),
            source_ip: "127.0.0.1".to_string(),
            clean_session: false,
        });
        cache_manager.add_connection(previous_connect_id, connection);

        take_over_existing_connection(
            &cache_manager,
            &connection_manager,
            client_id,
            previous_connect_id + 1,
        )
        .await;

        assert!(connection_manager
            .get_connect(previous_connect_id)
            .is_none());
        assert!(cache_manager.get_connection(previous_connect_id).is_none());
        assert!(cache_manager.get_session_info(client_id).is_some());
    }
}

pub fn build_connect_ack_fail_packet(
    protocol: &MqttProtocol,
    code: ConnectReturnCode,
    connect_properties: &Option<ConnectProperties>,
    error_reason: Option<String>,
) -> MqttPacket {
    warn!(
        protocol = ?protocol,
        reason_code = ?code,
        reason = error_reason.as_deref(),
        "build connect ack fail packet"
    );

    if !protocol.is_mqtt5() {
        let new_code = if code == ConnectReturnCode::ClientIdentifierNotValid {
            ConnectReturnCode::IdentifierRejected
        } else if code == ConnectReturnCode::ProtocolError
            || code == ConnectReturnCode::UnsupportedProtocolVersion
        {
            ConnectReturnCode::UnacceptableProtocolVersion
        } else if code == ConnectReturnCode::Banned {
            ConnectReturnCode::NotAuthorized
        } else if code == ConnectReturnCode::Success
            || code == ConnectReturnCode::NotAuthorized
            || code == ConnectReturnCode::IdentifierRejected
            || code == ConnectReturnCode::BadUserNamePassword
        {
            code
        } else {
            ConnectReturnCode::ServiceUnavailable
        };
        return MqttPacket::ConnAck(
            ConnAck {
                session_present: false,
                code: new_code,
            },
            None,
        );
    }

    let mut properties = ConnAckProperties::default();
    let is_request_problem_info = if let Some(pros) = connect_properties {
        if let Some(problem) = pros.request_problem_info {
            problem == 1
        } else {
            false
        }
    } else {
        false
    };

    if is_request_problem_info {
        properties.reason_string = error_reason;
    }

    MqttPacket::ConnAck(
        ConnAck {
            session_present: false,
            code,
        },
        Some(properties),
    )
}

fn connect_validator(
    protocol: &MqttProtocol,
    cluster: &BrokerConfig,
    connect: &Connect,
    connect_properties: &Option<ConnectProperties>,
    last_will: &Option<LastWill>,
    last_will_properties: &Option<LastWillProperties>,
    login: &Option<Login>,
) -> Option<MqttPacket> {
    if cluster.mqtt_runtime.auth.is_self_protection_status {
        return Some(build_connect_ack_fail_packet(
            protocol,
            ConnectReturnCode::ServerBusy,
            connect_properties,
            Some(MqttBrokerError::ClusterIsInSelfProtection.to_string()),
        ));
    }

    if !connect.client_id.is_empty() {
        if let Err(e) = validate_client_id(&connect.client_id, protocol.is_mqtt5()) {
            return Some(build_connect_ack_fail_packet(
                protocol,
                ConnectReturnCode::ClientIdentifierNotValid,
                connect_properties,
                Some(e),
            ));
        }
    }

    if let Some(login_info) = login {
        if let Err(e) = validate_username(&login_info.username) {
            return Some(build_connect_ack_fail_packet(
                protocol,
                ConnectReturnCode::BadUserNamePassword,
                connect_properties,
                Some(e),
            ));
        }
        if let Err(e) = validate_password(&login_info.password) {
            return Some(build_connect_ack_fail_packet(
                protocol,
                ConnectReturnCode::BadUserNamePassword,
                connect_properties,
                Some(e),
            ));
        }
    }

    if let Some(properties) = connect_properties {
        if let Some(receive_max) = properties.receive_maximum {
            if receive_max == 0 {
                return Some(build_connect_ack_fail_packet(
                    protocol,
                    ConnectReturnCode::ProtocolError,
                    connect_properties,
                    Some("receive_maximum must not be 0".to_string()),
                ));
            }
        }

        if let Some(max_packet_size) = properties.max_packet_size {
            if max_packet_size == 0 {
                return Some(build_connect_ack_fail_packet(
                    protocol,
                    ConnectReturnCode::ProtocolError,
                    connect_properties,
                    Some("max_packet_size must not be 0".to_string()),
                ));
            }
        }

        if let Some(request_response_info) = properties.request_response_info {
            if request_response_info > 1 {
                return Some(build_connect_ack_fail_packet(
                    protocol,
                    ConnectReturnCode::ProtocolError,
                    connect_properties,
                    Some("request_response_info must be 0 or 1".to_string()),
                ));
            }
        }

        if let Some(request_problem_info) = properties.request_problem_info {
            if request_problem_info > 1 {
                return Some(build_connect_ack_fail_packet(
                    protocol,
                    ConnectReturnCode::ProtocolError,
                    connect_properties,
                    Some("request_problem_info must be 0 or 1".to_string()),
                ));
            }
        }
    }

    if let Some(will) = last_will {
        if will.topic.is_empty() {
            return Some(build_connect_ack_fail_packet(
                protocol,
                ConnectReturnCode::TopicNameInvalid,
                connect_properties,
                Some("will topic is empty".to_string()),
            ));
        }

        let topic_name = match String::from_utf8(will.topic.to_vec()) {
            Ok(da) => da,
            Err(e) => {
                return Some(build_connect_ack_fail_packet(
                    protocol,
                    ConnectReturnCode::TopicNameInvalid,
                    connect_properties,
                    Some(e.to_string()),
                ));
            }
        };

        if let Err(e) = topic_name_validator(&topic_name) {
            return Some(build_connect_ack_fail_packet(
                protocol,
                ConnectReturnCode::TopicNameInvalid,
                connect_properties,
                Some(e.to_string()),
            ));
        }

        if !payload_format_indicator_check_by_lastwill(last_will, last_will_properties) {
            return Some(build_connect_ack_fail_packet(
                protocol,
                ConnectReturnCode::PayloadFormatInvalid,
                connect_properties,
                Some("will payload format invalid".to_string()),
            ));
        }

        let max_packet_size = connection_max_packet_size(connect_properties, cluster) as usize;
        if will.message.len() > max_packet_size {
            return Some(build_connect_ack_fail_packet(
                protocol,
                ConnectReturnCode::PacketTooLarge,
                connect_properties,
                Some("will payload exceeds max packet size".to_string()),
            ));
        }
    }
    None
}

fn connection_max_packet_size(
    connect_properties: &Option<ConnectProperties>,
    cluster: &BrokerConfig,
) -> u32 {
    if let Some(properties) = connect_properties {
        if let Some(size) = properties.max_packet_size {
            return min(size, cluster.mqtt_runtime.protocol.max_packet_size);
        }
    }
    cluster.mqtt_runtime.protocol.max_packet_size
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tool::test_build_mqtt_cache_manager;
    use bytes::Bytes;
    use metadata_struct::mqtt::connection::MQTTConnection;
    use protocol::mqtt::common::{MqttProtocol, QoS};

    fn build_test_connect(client_id: &str) -> Connect {
        Connect {
            keep_alive: 60,
            client_id: client_id.to_string(),
            clean_session: true,
        }
    }

    fn build_test_properties(
        receive_maximum: Option<u16>,
        max_packet_size: Option<u32>,
        request_response_info: Option<u8>,
        request_problem_info: Option<u8>,
    ) -> ConnectProperties {
        ConnectProperties {
            receive_maximum,
            max_packet_size,
            request_response_info,
            request_problem_info,
            ..Default::default()
        }
    }

    fn build_test_last_will(topic: &str, message: &[u8]) -> LastWill {
        LastWill {
            topic: Bytes::from(topic.to_string()),
            message: Bytes::from(message.to_vec()),
            qos: QoS::AtMostOnce,
            retain: false,
        }
    }

    fn build_test_login(username: &str, password: &str) -> Login {
        Login {
            username: username.to_string(),
            password: password.to_string(),
        }
    }

    #[test]
    fn test_client_id_mqtt3_too_long() {
        let protocol = MqttProtocol::Mqtt3;
        let cluster = common_config::broker::default_broker_config();
        let long_id = "a".repeat(24);
        let connect = build_test_connect(&long_id);

        let result = connect_validator(&protocol, &cluster, &connect, &None, &None, &None, &None);
        assert!(result.is_some());
    }

    #[test]
    fn test_client_id_mqtt5_long_valid() {
        let protocol = MqttProtocol::Mqtt5;
        let cluster = common_config::broker::default_broker_config();
        let long_id = "a".repeat(100);
        let connect = build_test_connect(&long_id);

        let result = connect_validator(&protocol, &cluster, &connect, &None, &None, &None, &None);
        assert!(result.is_none());
    }

    #[test]
    fn test_client_id_with_null_char() {
        let protocol = MqttProtocol::Mqtt5;
        let cluster = common_config::broker::default_broker_config();
        let connect = build_test_connect("client\0id");

        let result = connect_validator(&protocol, &cluster, &connect, &None, &None, &None, &None);
        assert!(result.is_some());
    }

    #[test]
    fn test_username_empty() {
        let protocol = MqttProtocol::Mqtt5;
        let cluster = common_config::broker::default_broker_config();
        let connect = build_test_connect("test_client");
        let login = Some(build_test_login("", "password"));

        let result = connect_validator(&protocol, &cluster, &connect, &None, &None, &None, &login);
        assert!(result.is_some());
    }

    #[test]
    fn test_password_empty() {
        let protocol = MqttProtocol::Mqtt5;
        let cluster = common_config::broker::default_broker_config();
        let connect = build_test_connect("test_client");
        let login = Some(build_test_login("username", ""));

        let result = connect_validator(&protocol, &cluster, &connect, &None, &None, &None, &login);
        assert!(result.is_some());
    }

    #[test]
    fn test_username_with_null_char() {
        let protocol = MqttProtocol::Mqtt5;
        let cluster = common_config::broker::default_broker_config();
        let connect = build_test_connect("test_client");
        let login = Some(build_test_login("user\0name", "password"));

        let result = connect_validator(&protocol, &cluster, &connect, &None, &None, &None, &login);
        assert!(result.is_some());
    }

    #[test]
    fn test_receive_maximum_zero() {
        let protocol = MqttProtocol::Mqtt5;
        let cluster = common_config::broker::default_broker_config();
        let connect = build_test_connect("test_client");
        let properties = Some(build_test_properties(Some(0), None, None, None));

        let result = connect_validator(
            &protocol,
            &cluster,
            &connect,
            &properties,
            &None,
            &None,
            &None,
        );
        assert!(result.is_some());
    }

    #[test]
    fn test_max_packet_size_zero() {
        let protocol = MqttProtocol::Mqtt5;
        let cluster = common_config::broker::default_broker_config();
        let connect = build_test_connect("test_client");
        let properties = Some(build_test_properties(None, Some(0), None, None));

        let result = connect_validator(
            &protocol,
            &cluster,
            &connect,
            &properties,
            &None,
            &None,
            &None,
        );
        assert!(result.is_some());
    }

    #[test]
    fn test_request_response_info_invalid() {
        let protocol = MqttProtocol::Mqtt5;
        let cluster = common_config::broker::default_broker_config();
        let connect = build_test_connect("test_client");
        let properties = Some(build_test_properties(None, None, Some(2), None));

        let result = connect_validator(
            &protocol,
            &cluster,
            &connect,
            &properties,
            &None,
            &None,
            &None,
        );
        assert!(result.is_some());
    }

    #[test]
    fn test_request_problem_info_invalid() {
        let protocol = MqttProtocol::Mqtt5;
        let cluster = common_config::broker::default_broker_config();
        let connect = build_test_connect("test_client");
        let properties = Some(build_test_properties(None, None, None, Some(2)));

        let result = connect_validator(
            &protocol,
            &cluster,
            &connect,
            &properties,
            &None,
            &None,
            &None,
        );
        assert!(result.is_some());
    }

    #[test]
    fn test_will_topic_empty() {
        let protocol = MqttProtocol::Mqtt5;
        let cluster = common_config::broker::default_broker_config();
        let connect = build_test_connect("test_client");
        let will = Some(build_test_last_will("", b"test message"));

        let result = connect_validator(&protocol, &cluster, &connect, &None, &will, &None, &None);
        assert!(result.is_some());
    }

    #[test]
    fn test_will_message_empty_is_valid() {
        let protocol = MqttProtocol::Mqtt5;
        let cluster = common_config::broker::default_broker_config();
        let connect = build_test_connect("test_client");
        let will = Some(build_test_last_will("test/topic", b""));

        let result = connect_validator(&protocol, &cluster, &connect, &None, &will, &None, &None);
        assert!(result.is_none(), "Empty will message should be valid");
    }

    #[test]
    fn test_valid_connect() {
        let protocol = MqttProtocol::Mqtt5;
        let cluster = common_config::broker::default_broker_config();
        let connect = build_test_connect("test_client");
        let properties = Some(build_test_properties(
            Some(100),
            Some(1024),
            Some(1),
            Some(1),
        ));

        let result = connect_validator(
            &protocol,
            &cluster,
            &connect,
            &properties,
            &None,
            &None,
            &None,
        );
        assert!(result.is_none());
    }

    fn fail_packet_code(protocol: &MqttProtocol, code: ConnectReturnCode) -> ConnectReturnCode {
        match build_connect_ack_fail_packet(protocol, code, &None, None) {
            MqttPacket::ConnAck(conn_ack, _) => conn_ack.code,
            packet => panic!("expected ConnAck packet, got {packet:?}"),
        }
    }

    fn fail_packet_full(
        protocol: &MqttProtocol,
        code: ConnectReturnCode,
        props: &Option<ConnectProperties>,
        reason: Option<String>,
    ) -> (ConnectReturnCode, Option<ConnAckProperties>) {
        match build_connect_ack_fail_packet(protocol, code, props, reason) {
            MqttPacket::ConnAck(conn_ack, properties) => (conn_ack.code, properties),
            packet => panic!("expected ConnAck packet, got {packet:?}"),
        }
    }

    #[test]
    fn test_v4_downgrade_identifier_rejected_kept() {
        assert_eq!(
            fail_packet_code(&MqttProtocol::Mqtt4, ConnectReturnCode::IdentifierRejected),
            ConnectReturnCode::IdentifierRejected
        );
    }

    #[test]
    fn test_v4_downgrade_bad_username_password_kept() {
        assert_eq!(
            fail_packet_code(&MqttProtocol::Mqtt4, ConnectReturnCode::BadUserNamePassword),
            ConnectReturnCode::BadUserNamePassword
        );
    }

    #[test]
    fn test_v4_downgrade_unsupported_protocol_version() {
        assert_eq!(
            fail_packet_code(
                &MqttProtocol::Mqtt4,
                ConnectReturnCode::UnsupportedProtocolVersion
            ),
            ConnectReturnCode::UnacceptableProtocolVersion
        );
    }

    #[test]
    fn test_v4_downgrade_banned_to_not_authorized() {
        assert_eq!(
            fail_packet_code(&MqttProtocol::Mqtt4, ConnectReturnCode::Banned),
            ConnectReturnCode::NotAuthorized
        );
    }

    #[test]
    fn test_v4_downgrade_existing_mappings_kept() {
        assert_eq!(
            fail_packet_code(
                &MqttProtocol::Mqtt4,
                ConnectReturnCode::ClientIdentifierNotValid
            ),
            ConnectReturnCode::IdentifierRejected
        );
        assert_eq!(
            fail_packet_code(&MqttProtocol::Mqtt4, ConnectReturnCode::ProtocolError),
            ConnectReturnCode::UnacceptableProtocolVersion
        );
        assert_eq!(
            fail_packet_code(&MqttProtocol::Mqtt4, ConnectReturnCode::NotAuthorized),
            ConnectReturnCode::NotAuthorized
        );
        assert_eq!(
            fail_packet_code(&MqttProtocol::Mqtt4, ConnectReturnCode::ServerBusy),
            ConnectReturnCode::ServiceUnavailable
        );
        assert_eq!(
            fail_packet_code(&MqttProtocol::Mqtt3, ConnectReturnCode::UnspecifiedError),
            ConnectReturnCode::ServiceUnavailable
        );
    }

    #[test]
    fn test_v4_downgrade_always_produces_encodable_code() {
        let all_codes = [
            ConnectReturnCode::Success,
            ConnectReturnCode::NotAuthorized,
            ConnectReturnCode::UnspecifiedError,
            ConnectReturnCode::MalformedPacket,
            ConnectReturnCode::ProtocolError,
            ConnectReturnCode::ImplementationSpecificError,
            ConnectReturnCode::UnsupportedProtocolVersion,
            ConnectReturnCode::ClientIdentifierNotValid,
            ConnectReturnCode::BadUserNamePassword,
            ConnectReturnCode::ServerUnavailable,
            ConnectReturnCode::ServerBusy,
            ConnectReturnCode::Banned,
            ConnectReturnCode::BadAuthenticationMethod,
            ConnectReturnCode::TopicNameInvalid,
            ConnectReturnCode::PacketTooLarge,
            ConnectReturnCode::QuotaExceeded,
            ConnectReturnCode::PayloadFormatInvalid,
            ConnectReturnCode::RetainNotSupported,
            ConnectReturnCode::QoSNotSupported,
            ConnectReturnCode::UseAnotherServer,
            ConnectReturnCode::ServerMoved,
            ConnectReturnCode::ConnectionRateExceeded,
            ConnectReturnCode::UnacceptableProtocolVersion,
            ConnectReturnCode::IdentifierRejected,
            ConnectReturnCode::ServiceUnavailable,
        ];
        let v4_encodable = [
            ConnectReturnCode::Success,
            ConnectReturnCode::UnacceptableProtocolVersion,
            ConnectReturnCode::IdentifierRejected,
            ConnectReturnCode::ServiceUnavailable,
            ConnectReturnCode::BadUserNamePassword,
            ConnectReturnCode::NotAuthorized,
        ];
        for protocol in [MqttProtocol::Mqtt3, MqttProtocol::Mqtt4] {
            for code in all_codes {
                let downgraded = fail_packet_code(&protocol, code);
                assert!(
                    v4_encodable.contains(&downgraded),
                    "{code:?} downgraded to {downgraded:?}, which is not encodable in MQTT v4"
                );
            }
        }
    }

    #[test]
    fn test_v5_code_passthrough_with_properties() {
        for code in [
            ConnectReturnCode::UnspecifiedError,
            ConnectReturnCode::ProtocolError,
            ConnectReturnCode::Banned,
            ConnectReturnCode::QuotaExceeded,
            ConnectReturnCode::ConnectionRateExceeded,
        ] {
            let (returned_code, properties) =
                fail_packet_full(&MqttProtocol::Mqtt5, code, &None, None);
            assert_eq!(returned_code, code);
            assert!(properties.is_some());
        }
    }

    #[test]
    fn test_v5_reason_string_gated_by_request_problem_info() {
        let reason = Some("something failed".to_string());
        let with_problem_info = Some(build_test_properties(None, None, None, Some(1)));

        for (props, expected) in [
            (&with_problem_info, Some("something failed")),
            (&None, None),
        ] {
            let (_, properties) = fail_packet_full(
                &MqttProtocol::Mqtt5,
                ConnectReturnCode::UnspecifiedError,
                props,
                reason.clone(),
            );
            assert_eq!(
                properties.unwrap().reason_string.as_deref(),
                expected,
                "unexpected reason_string for problem_info={:?}",
                props.as_ref().and_then(|p| p.request_problem_info)
            );
        }
    }

    #[tokio::test]
    async fn test_connection_total_num_limit_returns_quota_exceeded() {
        let cache_manager = test_build_mqtt_cache_manager().await;
        let mut config = common_config::broker::default_broker_config();
        config.mqtt_runtime.limit.cluster.max_connections_per_node = 0;
        cache_manager.node_cache.set_cluster_config(config);
        cache_manager.add_connection(1, MQTTConnection::default());

        let limit_manager = Arc::new(
            MQTTRateLimiterManager::new(cache_manager.node_cache.clone(), 100, 100).unwrap(),
        );

        let packet = check_connection_limit(
            &cache_manager,
            &limit_manager,
            &MqttProtocol::Mqtt5,
            "default",
            &None,
        )
        .await;

        let code = match packet {
            Some(MqttPacket::ConnAck(conn_ack, _)) => conn_ack.code,
            other => panic!("expected Some(ConnAck), got {other:?}"),
        };
        assert_eq!(code, ConnectReturnCode::QuotaExceeded);
    }
}
