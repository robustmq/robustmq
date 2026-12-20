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

use crate::core::error::MetaServiceError;
use common_base::utils::serialize;
use metadata_struct::adapter::adapter_offset::GroupOffsetShardsDelete;
use metadata_struct::amqp::binding::AmqpBinding;
use metadata_struct::amqp::exchange::AmqpExchange;
use metadata_struct::amqp::queue::AmqpQueue;
use metadata_struct::auth::acl::SecurityAcl;
use metadata_struct::auth::blacklist::SecurityBlackList;
use metadata_struct::auth::user::SecurityUser;
use metadata_struct::connector::MQTTConnector;
use metadata_struct::kafka::delegation_token::KafkaDelegationToken;
use metadata_struct::kafka::quota::KafkaClientQuota;
use metadata_struct::kafka::scram::KafkaScramCredential;
use metadata_struct::meta::node::BrokerNode;
use metadata_struct::mq9::agent::MQ9Agent;
use metadata_struct::mq9::forward_rule::Mq9ForwardRule;
use metadata_struct::mq9::mail::MQ9Mail;
use metadata_struct::mqtt::auto_subscribe::MqttAutoSubscribeRule;
use metadata_struct::mqtt::session::MqttSession;
use metadata_struct::mqtt::share_group::ShareGroup;
use metadata_struct::mqtt::share_group::ShareGroupMember;
use metadata_struct::mqtt::subscribe::MqttSubscribe;
use metadata_struct::mqtt::topic::Topic;
use metadata_struct::mqtt::topic_rewrite_rule::MqttTopicRewriteRule;
use metadata_struct::nats::subscribe::NatsSubscribe;
use metadata_struct::resource_config::ResourceConfig;
use metadata_struct::schema::{SchemaData, SchemaResourceBind};
use metadata_struct::storage::{
    segment::EngineSegment, segment_meta::EngineSegmentMetadata, shard::EngineShard,
};
use metadata_struct::tenant::Tenant;
use node_call::{NodeCallData, NodeCallManager, UpdateCacheData};
use protocol::broker::broker::{BrokerUpdateCacheActionType, BrokerUpdateCacheResourceType};
use std::sync::Arc;

// Tenant
pub async fn send_notify_by_create_tenant(
    call_manager: &Arc<NodeCallManager>,
    tenant: Tenant,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Tenant,
        serialize::serialize(&tenant)?,
    )
    .await
}

pub async fn send_notify_by_update_tenant(
    call_manager: &Arc<NodeCallManager>,
    tenant: Tenant,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Update,
        BrokerUpdateCacheResourceType::Tenant,
        serialize::serialize(&tenant)?,
    )
    .await
}

pub async fn send_notify_by_delete_tenant(
    call_manager: &Arc<NodeCallManager>,
    tenant: Tenant,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Tenant,
        serialize::serialize(&tenant)?,
    )
    .await
}

// MQTT Session
pub async fn send_notify_by_add_session(
    call_manager: &Arc<NodeCallManager>,
    session: MqttSession,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Session,
        serialize::serialize(&session)?,
    )
    .await
}

pub async fn send_notify_by_delete_session(
    call_manager: &Arc<NodeCallManager>,
    session: MqttSession,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Session,
        serialize::serialize(&session)?,
    )
    .await
}

// MQTT Schema
pub async fn send_notify_by_add_schema(
    call_manager: &Arc<NodeCallManager>,
    schema: SchemaData,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Schema,
        serialize::serialize(&schema)?,
    )
    .await
}

pub async fn send_notify_by_delete_schema(
    call_manager: &Arc<NodeCallManager>,
    schema: SchemaData,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Schema,
        serialize::serialize(&schema)?,
    )
    .await
}

pub async fn send_notify_by_add_schema_bind(
    call_manager: &Arc<NodeCallManager>,
    bind_data: SchemaResourceBind,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::SchemaResource,
        serialize::serialize(&bind_data)?,
    )
    .await
}

pub async fn send_notify_by_delete_schema_bind(
    call_manager: &Arc<NodeCallManager>,
    bind_data: SchemaResourceBind,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::SchemaResource,
        serialize::serialize(&bind_data)?,
    )
    .await
}

// MQTT Connector
pub async fn send_notify_by_add_connector(
    call_manager: &Arc<NodeCallManager>,
    connector: MQTTConnector,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Connector,
        serialize::serialize(&connector)?,
    )
    .await
}

pub async fn send_notify_by_delete_connector(
    call_manager: &Arc<NodeCallManager>,
    connector: MQTTConnector,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Connector,
        serialize::serialize(&connector)?,
    )
    .await
}

// MQTT User
pub async fn send_notify_by_add_user(
    call_manager: &Arc<NodeCallManager>,
    user: SecurityUser,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::User,
        serialize::serialize(&user)?,
    )
    .await
}

pub async fn send_notify_by_delete_user(
    call_manager: &Arc<NodeCallManager>,
    user: SecurityUser,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::User,
        serialize::serialize(&user)?,
    )
    .await
}

// MQTT ACL
pub async fn send_notify_by_add_acl(
    call_manager: &Arc<NodeCallManager>,
    acl: SecurityAcl,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Acl,
        serialize::serialize(&acl)?,
    )
    .await
}

pub async fn send_notify_by_delete_acl(
    call_manager: &Arc<NodeCallManager>,
    acl: SecurityAcl,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Acl,
        serialize::serialize(&acl)?,
    )
    .await
}

// MQTT Blacklist
pub async fn send_notify_by_add_blacklist(
    call_manager: &Arc<NodeCallManager>,
    blacklist: SecurityBlackList,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Blacklist,
        serialize::serialize(&blacklist)?,
    )
    .await
}

pub async fn send_notify_by_delete_blacklist(
    call_manager: &Arc<NodeCallManager>,
    blacklist: SecurityBlackList,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Blacklist,
        serialize::serialize(&blacklist)?,
    )
    .await
}

// MQTT Subscribe
pub async fn send_notify_by_add_subscribe(
    call_manager: &Arc<NodeCallManager>,
    subscribe: MqttSubscribe,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Subscribe,
        serialize::serialize(&subscribe)?,
    )
    .await
}

pub async fn send_notify_by_delete_subscribe(
    call_manager: &Arc<NodeCallManager>,
    subscribe: MqttSubscribe,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Subscribe,
        serialize::serialize(&subscribe)?,
    )
    .await
}

// MQTT Topic
pub async fn send_notify_by_set_topic(
    call_manager: &Arc<NodeCallManager>,
    topic: Topic,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Topic,
        serialize::serialize(&topic)?,
    )
    .await
}

pub async fn send_notify_by_delete_topic(
    call_manager: &Arc<NodeCallManager>,
    topic: Topic,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Topic,
        serialize::serialize(&topic)?,
    )
    .await
}

// Cluster Node
pub async fn send_notify_by_add_node(
    call_manager: &Arc<NodeCallManager>,
    node: BrokerNode,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Node,
        serialize::serialize(&node)?,
    )
    .await
}

pub async fn send_notify_by_delete_node(
    call_manager: &Arc<NodeCallManager>,
    node: BrokerNode,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Node,
        serialize::serialize(&node)?,
    )
    .await
}

// Kafka client quota
pub async fn send_notify_by_set_kafka_quota(
    call_manager: &Arc<NodeCallManager>,
    quota: KafkaClientQuota,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Update,
        BrokerUpdateCacheResourceType::KafkaQuota,
        serialize::serialize(&quota)?,
    )
    .await
}

pub async fn send_notify_by_delete_kafka_quota(
    call_manager: &Arc<NodeCallManager>,
    quota: KafkaClientQuota,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::KafkaQuota,
        serialize::serialize(&quota)?,
    )
    .await
}

// AMQP exchange
pub async fn send_notify_by_set_exchange(
    call_manager: &Arc<NodeCallManager>,
    exchange: AmqpExchange,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Update,
        BrokerUpdateCacheResourceType::AmqpExchange,
        serialize::serialize(&exchange)?,
    )
    .await
}

pub async fn send_notify_by_delete_exchange(
    call_manager: &Arc<NodeCallManager>,
    exchange: AmqpExchange,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::AmqpExchange,
        serialize::serialize(&exchange)?,
    )
    .await
}

// AMQP queue
pub async fn send_notify_by_set_queue(
    call_manager: &Arc<NodeCallManager>,
    queue: AmqpQueue,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Update,
        BrokerUpdateCacheResourceType::AmqpQueue,
        serialize::serialize(&queue)?,
    )
    .await
}

pub async fn send_notify_by_delete_queue(
    call_manager: &Arc<NodeCallManager>,
    queue: AmqpQueue,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::AmqpQueue,
        serialize::serialize(&queue)?,
    )
    .await
}

// AMQP binding
pub async fn send_notify_by_set_binding(
    call_manager: &Arc<NodeCallManager>,
    binding: AmqpBinding,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Update,
        BrokerUpdateCacheResourceType::AmqpBinding,
        serialize::serialize(&binding)?,
    )
    .await
}

pub async fn send_notify_by_delete_binding(
    call_manager: &Arc<NodeCallManager>,
    binding: AmqpBinding,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::AmqpBinding,
        serialize::serialize(&binding)?,
    )
    .await
}

// Kafka delegation token
pub async fn send_notify_by_set_kafka_delegation_token(
    call_manager: &Arc<NodeCallManager>,
    token: KafkaDelegationToken,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Update,
        BrokerUpdateCacheResourceType::KafkaDelegationToken,
        serialize::serialize(&token)?,
    )
    .await
}

pub async fn send_notify_by_delete_kafka_delegation_token(
    call_manager: &Arc<NodeCallManager>,
    token_id: String,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::KafkaDelegationToken,
        serialize::serialize(&token_id)?,
    )
    .await
}

// Kafka SCRAM credential
pub async fn send_notify_by_set_kafka_scram(
    call_manager: &Arc<NodeCallManager>,
    credential: KafkaScramCredential,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Update,
        BrokerUpdateCacheResourceType::KafkaScram,
        serialize::serialize(&credential)?,
    )
    .await
}

pub async fn send_notify_by_delete_kafka_scram(
    call_manager: &Arc<NodeCallManager>,
    credential: KafkaScramCredential,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::KafkaScram,
        serialize::serialize(&credential)?,
    )
    .await
}

// Cluster Config
pub async fn send_notify_by_set_resource_config(
    call_manager: &Arc<NodeCallManager>,
    config: ResourceConfig,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::ClusterResourceConfig,
        serialize::serialize(&config)?,
    )
    .await
}

// Storage Shard
pub async fn send_notify_by_set_shard(
    call_manager: &Arc<NodeCallManager>,
    shard_info: EngineShard,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Shard,
        shard_info.encode()?,
    )
    .await
}

pub async fn send_notify_by_delete_shard(
    call_manager: &Arc<NodeCallManager>,
    shard_info: EngineShard,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Shard,
        shard_info.encode()?,
    )
    .await
}

// Storage Segment
pub async fn send_notify_by_set_segment(
    call_manager: &Arc<NodeCallManager>,
    segment_info: EngineSegment,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Segment,
        segment_info.encode()?,
    )
    .await
}

pub async fn send_notify_by_update_segment(
    call_manager: &Arc<NodeCallManager>,
    segment_info: EngineSegment,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Update,
        BrokerUpdateCacheResourceType::Segment,
        segment_info.encode()?,
    )
    .await
}

pub async fn send_notify_by_delete_segment(
    call_manager: &Arc<NodeCallManager>,
    segment_info: EngineSegment,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Segment,
        segment_info.encode()?,
    )
    .await
}

// Storage Segment Metadata
pub async fn send_notify_by_set_segment_meta(
    call_manager: &Arc<NodeCallManager>,
    segment_info: EngineSegmentMetadata,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::SegmentMeta,
        segment_info.encode()?,
    )
    .await
}

// MQTT Auto Subscribe Rule
pub async fn send_notify_by_create_auto_subscribe_rule(
    call_manager: &Arc<NodeCallManager>,
    rule: MqttAutoSubscribeRule,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::AutoSubscribeRule,
        rule.encode()?,
    )
    .await
}

pub async fn send_notify_by_delete_auto_subscribe_rule(
    call_manager: &Arc<NodeCallManager>,
    rule: MqttAutoSubscribeRule,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::AutoSubscribeRule,
        rule.encode()?,
    )
    .await
}

// MQTT Topic Rewrite Rule
pub async fn send_notify_by_create_topic_rewrite_rule(
    call_manager: &Arc<NodeCallManager>,
    rule: MqttTopicRewriteRule,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::TopicRewriteRule,
        rule.encode()?,
    )
    .await
}

pub async fn send_notify_by_delete_topic_rewrite_rule(
    call_manager: &Arc<NodeCallManager>,
    rule: MqttTopicRewriteRule,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::TopicRewriteRule,
        rule.encode()?,
    )
    .await
}

// Build and push one cache update notification into node-call manager.
async fn send_update_cache(
    call_manager: &Arc<NodeCallManager>,
    action_type: BrokerUpdateCacheActionType,
    resource_type: BrokerUpdateCacheResourceType,
    data: Vec<u8>,
) -> Result<(), MetaServiceError> {
    let data = NodeCallData::UpdateCache(UpdateCacheData {
        action_type,
        resource_type,
        data,
    });
    call_manager.send(data).await?;
    Ok(())
}

// NATS Subscribe
pub async fn send_notify_by_add_nats_subscribe(
    call_manager: &Arc<NodeCallManager>,
    subscribe: NatsSubscribe,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::NatsSubscribe,
        serialize::serialize(&subscribe)?,
    )
    .await
}

pub async fn send_notify_by_delete_nats_subscribe(
    call_manager: &Arc<NodeCallManager>,
    subscribe: NatsSubscribe,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::NatsSubscribe,
        serialize::serialize(&subscribe)?,
    )
    .await
}

// MQ9 Mail
pub async fn send_notify_by_create_mq9_mail(
    call_manager: &Arc<NodeCallManager>,
    mail: MQ9Mail,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Mq9Mail,
        serialize::serialize(&mail)?,
    )
    .await
}

pub async fn send_notify_by_delete_mq9_mail(
    call_manager: &Arc<NodeCallManager>,
    mail: MQ9Mail,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Mq9Mail,
        serialize::serialize(&mail)?,
    )
    .await
}

// Group
pub async fn send_notify_by_set_share_group(
    call_manager: &Arc<NodeCallManager>,
    group: ShareGroup,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::ShareGroup,
        serialize::serialize(&group)?,
    )
    .await
}

pub async fn send_notify_by_delete_group_offset(
    call_manager: &Arc<NodeCallManager>,
    tenant: &str,
    group_name: &str,
) -> Result<(), MetaServiceError> {
    let group = ShareGroup {
        tenant: tenant.to_string(),
        group_name: group_name.to_string(),
        ..Default::default()
    };
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::GroupOffset,
        serialize::serialize(&group)?,
    )
    .await
}

// Selective counterpart to `send_notify_by_delete_group_offset`; uses the
// Update action to avoid colliding with Delete's whole-group-wipe handling.
pub async fn send_notify_by_delete_offset_shards(
    call_manager: &Arc<NodeCallManager>,
    tenant: &str,
    group_name: &str,
    shard_names: &[String],
) -> Result<(), MetaServiceError> {
    let payload = GroupOffsetShardsDelete {
        tenant: tenant.to_string(),
        group_name: group_name.to_string(),
        shard_names: shard_names.to_vec(),
    };
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Update,
        BrokerUpdateCacheResourceType::GroupOffset,
        serialize::serialize(&payload)?,
    )
    .await
}

pub async fn send_notify_by_delete_share_group(
    call_manager: &Arc<NodeCallManager>,
    tenant: &str,
    group_name: &str,
) -> Result<(), MetaServiceError> {
    let group = ShareGroup {
        tenant: tenant.to_string(),
        group_name: group_name.to_string(),
        ..Default::default()
    };
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::ShareGroup,
        serialize::serialize(&group)?,
    )
    .await
}

pub async fn send_notify_by_add_share_group_member(
    call_manager: &Arc<NodeCallManager>,
    member: &ShareGroupMember,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::ShareGroupMember,
        serialize::serialize(&member)?,
    )
    .await
}

pub async fn send_notify_by_delete_share_group_member(
    call_manager: &Arc<NodeCallManager>,
    member: &ShareGroupMember,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::ShareGroupMember,
        serialize::serialize(&member)?,
    )
    .await
}

pub async fn send_notify_by_create_mq9_agent(
    call_manager: &Arc<NodeCallManager>,
    agent: MQ9Agent,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Mq9Agent,
        serialize::serialize(&agent)?,
    )
    .await
}

pub async fn send_notify_by_delete_mq9_agent(
    call_manager: &Arc<NodeCallManager>,
    agent: MQ9Agent,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Mq9Agent,
        serialize::serialize(&agent)?,
    )
    .await
}

pub async fn send_notify_by_create_mq9_forward_rule(
    call_manager: &Arc<NodeCallManager>,
    rule: Mq9ForwardRule,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Create,
        BrokerUpdateCacheResourceType::Mq9ForwardRule,
        serialize::serialize(&rule)?,
    )
    .await
}

pub async fn send_notify_by_delete_mq9_forward_rule(
    call_manager: &Arc<NodeCallManager>,
    rule: Mq9ForwardRule,
) -> Result<(), MetaServiceError> {
    send_update_cache(
        call_manager,
        BrokerUpdateCacheActionType::Delete,
        BrokerUpdateCacheResourceType::Mq9ForwardRule,
        serialize::serialize(&rule)?,
    )
    .await
}
