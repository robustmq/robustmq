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

use super::PREFIX_META;

// =====================================================================
// Meta namespace (PREFIX_META = "/meta/") — cluster control-plane state
// replicated via Raft: nodes, config, offsets, journal metadata, tenants
// and all per-protocol (MQTT / NATS / MQ9) resource records.
// =====================================================================

// Cluster nodes.
#[inline]
pub fn key_node(node_id: u64) -> String {
    format!("{}clusters/node/{}", PREFIX_META, node_id)
}

#[inline]
pub fn key_node_prefix() -> String {
    format!("{}clusters/node/", PREFIX_META)
}

/// Per-node broker_epoch counter, kept separate from the node record.
#[inline]
pub fn key_node_epoch(node_id: u64) -> String {
    format!("{}clusters/node_epoch/{}", PREFIX_META, node_id)
}

// Resource config.
#[inline]
pub fn key_resource_config(resource_key: &str) -> String {
    format!("{}config/{}", PREFIX_META, resource_key)
}

// Consumer group offsets.
#[inline]
pub fn key_offset(tenant: &str, group: &str, shard_name: &str) -> String {
    format!("{}offset/{}/{}/{}", PREFIX_META, tenant, group, shard_name)
}

#[inline]
pub fn key_offset_by_group(tenant: &str, group: &str) -> String {
    format!("{}offset/{}/{}/", PREFIX_META, tenant, group)
}

#[inline]
pub fn key_offset_prefix_all() -> String {
    format!("{}offset/", PREFIX_META)
}

// Journal: shards.
#[inline]
pub fn key_shard(shard_name: &str) -> String {
    format!("{}journal/shard/{}", PREFIX_META, shard_name)
}

#[inline]
pub fn key_all_shard() -> &'static str {
    "/meta/journal/shard/"
}

// Journal: segments.
#[inline]
pub fn key_segment(shard_name: &str, segment_seq: u32) -> String {
    format!(
        "{}journal/segment/{}/{}",
        PREFIX_META, shard_name, segment_seq
    )
}

#[inline]
pub fn key_all_segment() -> &'static str {
    "/meta/journal/segment/"
}

#[inline]
pub fn key_segment_shard_prefix(shard_name: &str) -> String {
    format!("{}journal/segment/{}/", PREFIX_META, shard_name)
}

// Journal: segment metadata.
#[inline]
pub fn key_segment_metadata(shard_name: &str, segment_seq: u32) -> String {
    format!(
        "{}journal/segment_meta/{}/{}",
        PREFIX_META, shard_name, segment_seq
    )
}

#[inline]
pub fn key_all_segment_metadata() -> &'static str {
    "/meta/journal/segment_meta/"
}

#[inline]
pub fn key_segment_metadata_shard_prefix(shard_name: &str) -> String {
    format!("{}journal/segment_meta/{}/", PREFIX_META, shard_name)
}

// Tenants.
#[inline]
pub fn storage_key_tenant(tenant_name: &str) -> String {
    format!("{}tenant/{}", PREFIX_META, tenant_name)
}

#[inline]
pub fn storage_key_tenant_prefix() -> String {
    format!("{}tenant/", PREFIX_META)
}

// MQTT: users.
#[inline]
pub fn storage_key_mqtt_user(tenant: &str, user_name: &str) -> String {
    format!("{}mqtt/user/{}/{}", PREFIX_META, tenant, user_name)
}

#[inline]
pub fn storage_key_mqtt_user_tenant_prefix(tenant: &str) -> String {
    format!("{}mqtt/user/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_mqtt_user_prefix() -> String {
    format!("{}mqtt/user/", PREFIX_META)
}

// MQTT: topics.
#[inline]
pub fn storage_key_mqtt_topic(tenant: &str, topic_name: &str) -> String {
    format!("{}mqtt/topic/{}/{}", PREFIX_META, tenant, topic_name)
}

#[inline]
pub fn storage_key_mqtt_topic_tenant_prefix(tenant: &str) -> String {
    format!("{}mqtt/topic/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_mqtt_topic_cluster_prefix() -> String {
    format!("{}mqtt/topic/", PREFIX_META)
}

// MQTT: sessions.
#[inline]
pub fn storage_key_mqtt_session(tenant: &str, client_id: &str) -> String {
    format!("{}mqtt/session/{}/{}", PREFIX_META, tenant, client_id)
}

#[inline]
pub fn storage_key_mqtt_session_prefix() -> String {
    format!("{}mqtt/session/", PREFIX_META)
}

#[inline]
pub fn storage_key_mqtt_session_tenant_prefix(tenant: &str) -> String {
    format!("{}mqtt/session/{}/", PREFIX_META, tenant)
}

// MQTT: shared-subscription groups and members.
#[inline]
pub fn storage_key_share_group(tenant: &str, group_name: &str) -> String {
    format!(
        "{}cluster/share_group/{}/{}",
        PREFIX_META, tenant, group_name
    )
}

#[inline]
pub fn storage_key_share_group_tenant_prefix(tenant: &str) -> String {
    format!("{}cluster/share_group/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_share_group_prefix() -> String {
    format!("{}cluster/share_group/", PREFIX_META)
}

#[inline]
pub fn storage_key_share_group_member_all_prefix() -> String {
    format!("{}cluster/share_group_member/", PREFIX_META)
}

pub fn storage_key_share_group_member(broker_id: u64, connect_id: u64, sid: &str) -> String {
    format!(
        "{}cluster/share_group_member/{}/{}/{}",
        PREFIX_META, broker_id, connect_id, sid
    )
}

#[inline]
pub fn storage_key_share_group_member_prefix(broker_id: u64, connect_id: u64) -> String {
    format!(
        "{}cluster/share_group_member/{}/{}/",
        PREFIX_META, broker_id, connect_id
    )
}

// MQTT: subscriptions.
#[inline]
pub fn storage_key_mqtt_subscribe(client_id: &str, path: &str) -> String {
    format!("{}mqtt/subscribe/{}/{}", PREFIX_META, client_id, path)
}

#[inline]
pub fn storage_key_mqtt_subscribe_client_id_prefix(client_id: &str) -> String {
    format!("{}mqtt/subscribe/{}/", PREFIX_META, client_id)
}

#[inline]
pub fn storage_key_mqtt_subscribe_prefix() -> String {
    format!("{}mqtt/subscribe/", PREFIX_META)
}

// MQTT: connectors.
#[inline]
pub fn storage_key_mqtt_connector(connector_name: &str) -> String {
    format!("{}mqtt/connector/{}", PREFIX_META, connector_name)
}

#[inline]
pub fn storage_key_mqtt_connector_prefix() -> String {
    format!("{}mqtt/connector/", PREFIX_META)
}

// MQTT: schemas.
#[inline]
pub fn storage_key_mqtt_schema(tenant: &str, schema_name: &str) -> String {
    format!("{}mqtt/schema/{}/{}", PREFIX_META, tenant, schema_name)
}

#[inline]
pub fn storage_key_mqtt_schema_tenant_prefix(tenant: &str) -> String {
    format!("{}mqtt/schema/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_mqtt_schema_prefix() -> String {
    format!("{}mqtt/schema/", PREFIX_META)
}

// MQTT: schema bindings.
#[inline]
pub fn storage_key_mqtt_schema_bind(
    tenant: &str,
    resource_name: &str,
    schema_name: &str,
) -> String {
    format!(
        "{}mqtt/schema_bind/{}/{}/{}",
        PREFIX_META, tenant, resource_name, schema_name
    )
}

#[inline]
pub fn storage_key_mqtt_schema_bind_prefix_by_resource(
    tenant: &str,
    resource_name: &str,
) -> String {
    format!(
        "{}mqtt/schema_bind/{}/{}/",
        PREFIX_META, tenant, resource_name
    )
}

#[inline]
pub fn storage_key_mqtt_schema_bind_tenant_prefix(tenant: &str) -> String {
    format!("{}mqtt/schema_bind/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_mqtt_schema_bind_prefix() -> String {
    format!("{}mqtt/schema_bind/", PREFIX_META)
}

// MQTT: ACLs.
#[inline]
pub fn storage_key_mqtt_acl(tenant: &str, name: &str) -> String {
    format!("{}mqtt/acl/{}/{}", PREFIX_META, tenant, name)
}

#[inline]
pub fn storage_key_mqtt_acl_tenant_prefix(tenant: &str) -> String {
    format!("{}mqtt/acl/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_mqtt_acl_prefix() -> String {
    format!("{}mqtt/acl/", PREFIX_META)
}

// MQTT: blacklist.
#[inline]
pub fn storage_key_mqtt_blacklist(tenant: &str, name: &str) -> String {
    format!("{}mqtt/blacklist/{}/{}", PREFIX_META, tenant, name)
}

#[inline]
pub fn storage_key_mqtt_blacklist_tenant_prefix(tenant: &str) -> String {
    format!("{}mqtt/blacklist/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_mqtt_blacklist_prefix() -> String {
    format!("{}mqtt/blacklist/", PREFIX_META)
}

// MQTT: topic rewrite rules.
#[inline]
pub fn storage_key_mqtt_topic_rewrite_rule(tenant: &str, name: &str) -> String {
    format!("{}mqtt/topic_rewrite_rule/{}/{}", PREFIX_META, tenant, name)
}

#[inline]
pub fn storage_key_mqtt_topic_rewrite_rule_prefix() -> String {
    format!("{}mqtt/topic_rewrite_rule/", PREFIX_META)
}

#[inline]
pub fn storage_key_mqtt_topic_rewrite_rule_tenant_prefix(tenant: &str) -> String {
    format!("{}mqtt/topic_rewrite_rule/{}/", PREFIX_META, tenant)
}

// MQTT: auto-subscribe rules.
#[inline]
pub fn storage_key_mqtt_auto_subscribe_rule(tenant: &str, name: &str) -> String {
    format!(
        "{}mqtt/auto_subscribe_rule/{}/{}",
        PREFIX_META, tenant, name
    )
}

#[inline]
pub fn storage_key_mqtt_auto_subscribe_rule_prefix() -> String {
    format!("{}mqtt/auto_subscribe_rule/", PREFIX_META)
}

#[inline]
pub fn storage_key_mqtt_auto_subscribe_rule_tenant_prefix(tenant: &str) -> String {
    format!("{}mqtt/auto_subscribe_rule/{}/", PREFIX_META, tenant)
}

// MQTT: retain messages.
#[inline]
pub fn storage_key_mqtt_retain_message(tenant: &str, topic_name: &str) -> String {
    format!(
        "{}mqtt/retain_message/{}/{}",
        PREFIX_META, tenant, topic_name
    )
}

#[inline]
pub fn storage_key_mqtt_retain_message_tenant_prefix(tenant: &str) -> String {
    format!("{}mqtt/retain_message/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_mqtt_retain_message_prefix() -> String {
    format!("{}mqtt/retain_message/", PREFIX_META)
}

// NATS: subscriptions.
#[inline]
pub fn storage_key_nats_subscribe(broker_id: u64, connect_id: u64, sid: &str) -> String {
    format!(
        "{}nats/subscribe/{}/{}/{}",
        PREFIX_META, broker_id, connect_id, sid
    )
}

#[inline]
pub fn storage_key_nats_subscribe_broker_prefix(broker_id: u64) -> String {
    format!("{}nats/subscribe/{}/", PREFIX_META, broker_id)
}

#[inline]
pub fn storage_key_nats_subscribe_prefix() -> String {
    format!("{}nats/subscribe/", PREFIX_META)
}

// MQ9: mailboxes.
#[inline]
pub fn storage_key_mq9_mail(tenant: &str, mail_address: &str) -> String {
    format!("{}mq9/mail/{}/{}", PREFIX_META, tenant, mail_address)
}

#[inline]
pub fn storage_key_mq9_mail_tenant_prefix(tenant: &str) -> String {
    format!("{}mq9/mail/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_mq9_mail_prefix() -> String {
    format!("{}mq9/mail/", PREFIX_META)
}

// MQ9: agents.
#[inline]
pub fn storage_key_mq9_agent(tenant: &str, name: &str) -> String {
    format!("{}mq9/agent/{}/{}", PREFIX_META, tenant, name)
}

#[inline]
pub fn storage_key_mq9_agent_tenant_prefix(tenant: &str) -> String {
    format!("{}mq9/agent/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_mq9_agent_prefix() -> String {
    format!("{}mq9/agent/", PREFIX_META)
}

// MQ9: forward rules.
#[inline]
pub fn storage_key_mq9_forward_rule(tenant: &str, rule_name: &str) -> String {
    format!("{}mq9/forward_rule/{}/{}", PREFIX_META, tenant, rule_name)
}

#[inline]
pub fn storage_key_mq9_forward_rule_tenant_prefix(tenant: &str) -> String {
    format!("{}mq9/forward_rule/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_mq9_forward_rule_prefix() -> String {
    format!("{}mq9/forward_rule/", PREFIX_META)
}

// Cluster: topic-deletion tombstones.
#[inline]
pub fn storage_key_cluster_delete_topic(topic_id: &str) -> String {
    format!("{}cluster/delete-topic/{}", PREFIX_META, topic_id)
}

#[inline]
pub fn storage_key_cluster_delete_topic_prefix() -> String {
    format!("{}cluster/delete-topic/", PREFIX_META)
}

// Kafka: client quotas.
#[inline]
pub fn storage_key_kafka_quota(tenant: &str, entity_type: &str, name_key: &str) -> String {
    format!(
        "{}kafka/quota/{}/{}/{}",
        PREFIX_META, tenant, entity_type, name_key
    )
}

#[inline]
pub fn storage_key_kafka_quota_tenant_prefix(tenant: &str) -> String {
    format!("{}kafka/quota/{}/", PREFIX_META, tenant)
}

// Kafka: delegation tokens.
#[inline]
pub fn storage_key_kafka_delegation_token(tenant: &str, token_id: &str) -> String {
    format!(
        "{}kafka/delegation_token/{}/{}",
        PREFIX_META, tenant, token_id
    )
}

#[inline]
pub fn storage_key_kafka_delegation_token_tenant_prefix(tenant: &str) -> String {
    format!("{}kafka/delegation_token/{}/", PREFIX_META, tenant)
}

// Kafka: SCRAM credentials.
#[inline]
pub fn storage_key_kafka_scram(tenant: &str, user: &str, mechanism: i8) -> String {
    format!(
        "{}kafka/scram/{}/{}/{}",
        PREFIX_META, tenant, user, mechanism
    )
}

#[inline]
pub fn storage_key_kafka_scram_tenant_prefix(tenant: &str) -> String {
    format!("{}kafka/scram/{}/", PREFIX_META, tenant)
}

// AMQP: exchanges.
#[inline]
pub fn storage_key_amqp_exchange(tenant: &str, exchange_name: &str) -> String {
    format!("{}amqp/exchange/{}/{}", PREFIX_META, tenant, exchange_name)
}

#[inline]
pub fn storage_key_amqp_exchange_tenant_prefix(tenant: &str) -> String {
    format!("{}amqp/exchange/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_amqp_exchange_cluster_prefix() -> String {
    format!("{}amqp/exchange/", PREFIX_META)
}

// AMQP: queues.
#[inline]
pub fn storage_key_amqp_queue(tenant: &str, queue_name: &str) -> String {
    format!("{}amqp/queue/{}/{}", PREFIX_META, tenant, queue_name)
}

#[inline]
pub fn storage_key_amqp_queue_tenant_prefix(tenant: &str) -> String {
    format!("{}amqp/queue/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_amqp_queue_cluster_prefix() -> String {
    format!("{}amqp/queue/", PREFIX_META)
}

// AMQP: bindings.
#[inline]
pub fn storage_key_amqp_binding(tenant: &str, binding_key: &str) -> String {
    format!("{}amqp/binding/{}/{}", PREFIX_META, tenant, binding_key)
}

#[inline]
pub fn storage_key_amqp_binding_tenant_prefix(tenant: &str) -> String {
    format!("{}amqp/binding/{}/", PREFIX_META, tenant)
}

#[inline]
pub fn storage_key_amqp_binding_cluster_prefix() -> String {
    format!("{}amqp/binding/", PREFIX_META)
}
