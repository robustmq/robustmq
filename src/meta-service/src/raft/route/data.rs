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

use core::fmt;

use bytes::Bytes;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct StorageData {
    pub data_type: StorageDataType,
    pub value: Bytes,
}

impl StorageData {
    pub fn new(data_type: StorageDataType, value: Bytes) -> StorageData {
        StorageData { data_type, value }
    }
}

impl fmt::Display for StorageData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({:?}, {:?})", self.data_type, self.value)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum StorageDataType {
    // Cluster
    ClusterAddNode,
    ClusterDeleteNode,

    // KV
    KvSet,
    KvDelete,

    // Tenant
    TenantCreate,
    TenantUpdate,
    TenantDelete,

    // Common
    SchemaSet,
    SchemaDelete,
    SchemaBindSet,
    SchemaBindDelete,
    ResourceConfigSet,
    ResourceConfigDelete,
    OffsetSet,
    OffsetDelete,
    OffsetDeleteShards,

    // Kafka
    KafkaSetQuota,
    KafkaDeleteQuota,
    KafkaSetDelegationToken,
    KafkaDeleteDelegationToken,
    KafkaSetScram,
    KafkaDeleteScram,

    // AMQP
    AmqpSetExchange,
    AmqpDeleteExchange,
    AmqpSetQueue,
    AmqpDeleteQueue,
    AmqpSetBinding,
    AmqpDeleteBinding,

    // StorageEngine
    StorageEngineSetShard,
    StorageEngineDeleteShard,
    StorageEngineSetSegment,
    StorageEngineDeleteSegment,
    StorageEngineSetSegmentMetadata,
    StorageEngineDeleteSegmentMetadata,
    StorageEngineUpdateSegmentIsr,

    // mqtt
    MqttSetUser,
    MqttDeleteUser,
    MqttSetTopic,
    MqttDeleteTopic,
    MqttSetSession,
    MqttDeleteSession,
    MqttSetAcl,
    MqttDeleteAcl,
    MqttSetBlacklist,
    MqttDeleteBlacklist,
    MqttCreateTopicRewriteRule,
    MqttDeleteTopicRewriteRule,
    MqttSetSubscribe,
    MqttDeleteSubscribe,
    MqttSetConnector,
    MqttDeleteConnector,
    MqttCreateAutoSubscribeRule,
    MqttDeleteAutoSubscribeRule,
    MqttSetGroupLeader,
    MqttDeleteGroupLeader,
    MqttAddGroupMember,
    MqttDeleteGroupMember,

    // nats
    NatsSetSubscribe,
    NatsDeleteSubscribe,

    // mq9
    Mq9CreateMail,
    Mq9DeleteMail,
    Mq9CreateAgent,
    Mq9DeleteAgent,
    Mq9CreateForwardRule,
    Mq9DeleteForwardRule,
}

impl fmt::Display for StorageDataType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StorageDataType::ClusterAddNode => write!(f, "ClusterAddNode"),
            StorageDataType::ClusterDeleteNode => write!(f, "ClusterDeleteNode"),

            StorageDataType::KvSet => write!(f, "KvSet"),
            StorageDataType::KvDelete => write!(f, "KvDelete"),

            StorageDataType::TenantCreate => write!(f, "TenantCreate"),
            StorageDataType::TenantUpdate => write!(f, "TenantUpdate"),
            StorageDataType::TenantDelete => write!(f, "TenantDelete"),

            StorageDataType::SchemaSet => write!(f, "SchemaSet"),
            StorageDataType::SchemaDelete => write!(f, "SchemaDelete"),
            StorageDataType::SchemaBindSet => write!(f, "SchemaBindSet"),
            StorageDataType::SchemaBindDelete => write!(f, "SchemaBindDelete"),
            StorageDataType::ResourceConfigSet => write!(f, "ResourceConfigSet"),
            StorageDataType::ResourceConfigDelete => write!(f, "ResourceConfigDelete"),
            StorageDataType::OffsetSet => write!(f, "OffsetSet"),
            StorageDataType::OffsetDelete => write!(f, "OffsetDelete"),
            StorageDataType::OffsetDeleteShards => write!(f, "OffsetDeleteShards"),
            StorageDataType::KafkaSetQuota => write!(f, "KafkaSetQuota"),
            StorageDataType::KafkaDeleteQuota => write!(f, "KafkaDeleteQuota"),
            StorageDataType::KafkaSetDelegationToken => write!(f, "KafkaSetDelegationToken"),
            StorageDataType::KafkaSetScram => write!(f, "KafkaSetScram"),
            StorageDataType::KafkaDeleteScram => write!(f, "KafkaDeleteScram"),
            StorageDataType::KafkaDeleteDelegationToken => {
                write!(f, "KafkaDeleteDelegationToken")
            }

            StorageDataType::AmqpSetExchange => write!(f, "AmqpSetExchange"),
            StorageDataType::AmqpDeleteExchange => write!(f, "AmqpDeleteExchange"),
            StorageDataType::AmqpSetQueue => write!(f, "AmqpSetQueue"),
            StorageDataType::AmqpDeleteQueue => write!(f, "AmqpDeleteQueue"),
            StorageDataType::AmqpSetBinding => write!(f, "AmqpSetBinding"),
            StorageDataType::AmqpDeleteBinding => write!(f, "AmqpDeleteBinding"),

            StorageDataType::StorageEngineSetShard => write!(f, "StorageEngineSetShard"),
            StorageDataType::StorageEngineDeleteShard => write!(f, "StorageEngineDeleteShard"),
            StorageDataType::StorageEngineSetSegment => write!(f, "StorageEngineSetSegment"),
            StorageDataType::StorageEngineDeleteSegment => write!(f, "StorageEngineDeleteSegment"),
            StorageDataType::StorageEngineSetSegmentMetadata => {
                write!(f, "StorageEngineSetSegmentMetadata")
            }
            StorageDataType::StorageEngineDeleteSegmentMetadata => {
                write!(f, "StorageEngineDeleteSegmentMetadata")
            }
            StorageDataType::StorageEngineUpdateSegmentIsr => {
                write!(f, "StorageEngineUpdateSegmentIsr")
            }

            StorageDataType::MqttSetUser => write!(f, "MqttSetUser"),
            StorageDataType::MqttDeleteUser => write!(f, "MqttDeleteUser"),
            StorageDataType::MqttSetTopic => write!(f, "MqttSetTopic"),
            StorageDataType::MqttDeleteTopic => write!(f, "MqttDeleteTopic"),
            StorageDataType::MqttSetSession => write!(f, "MqttSetSession"),
            StorageDataType::MqttDeleteSession => write!(f, "MqttDeleteSession"),
            StorageDataType::MqttSetAcl => write!(f, "MqttSetAcl"),
            StorageDataType::MqttDeleteAcl => write!(f, "MqttDeleteAcl"),
            StorageDataType::MqttSetBlacklist => write!(f, "MqttSetBlacklist"),
            StorageDataType::MqttDeleteBlacklist => write!(f, "MqttDeleteBlacklist"),
            StorageDataType::MqttCreateTopicRewriteRule => write!(f, "MqttCreateTopicRewriteRule"),
            StorageDataType::MqttDeleteTopicRewriteRule => write!(f, "MqttDeleteTopicRewriteRule"),
            StorageDataType::MqttSetSubscribe => write!(f, "MqttSetSubscribe"),
            StorageDataType::MqttDeleteSubscribe => write!(f, "MqttDeleteSubscribe"),
            StorageDataType::MqttSetConnector => write!(f, "MqttSetConnector"),
            StorageDataType::MqttDeleteConnector => write!(f, "MqttDeleteConnector"),
            StorageDataType::MqttCreateAutoSubscribeRule => {
                write!(f, "MqttCreateAutoSubscribeRule")
            }
            StorageDataType::MqttDeleteAutoSubscribeRule => {
                write!(f, "MqttDeleteAutoSubscribeRule")
            }
            StorageDataType::MqttSetGroupLeader => {
                write!(f, "MqttSetGroupLeader")
            }
            StorageDataType::MqttDeleteGroupLeader => {
                write!(f, "MqttDeleteGroupLeader")
            }
            StorageDataType::MqttAddGroupMember => {
                write!(f, "MqttAddGroupMember")
            }
            StorageDataType::MqttDeleteGroupMember => {
                write!(f, "MqttDeleteGroupMember")
            }

            StorageDataType::NatsSetSubscribe => write!(f, "NatsSetSubscribe"),
            StorageDataType::NatsDeleteSubscribe => write!(f, "NatsDeleteSubscribe"),

            StorageDataType::Mq9CreateMail => write!(f, "Mq9CreateMail"),
            StorageDataType::Mq9DeleteMail => write!(f, "Mq9DeleteMail"),
            StorageDataType::Mq9CreateAgent => write!(f, "Mq9CreateAgent"),
            StorageDataType::Mq9DeleteAgent => write!(f, "Mq9DeleteAgent"),
            StorageDataType::Mq9CreateForwardRule => write!(f, "Mq9CreateForwardRule"),
            StorageDataType::Mq9DeleteForwardRule => write!(f, "Mq9DeleteForwardRule"),
        }
    }
}
