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

use crate::core::cache::MetaCacheManager;
use crate::core::error::MetaServiceError;
use crate::raft::route::amqp::DataRouteAmqp;
use crate::raft::route::common::DataRouteCluster;
use crate::raft::route::engine::DataRouteJournal;
use crate::raft::route::kafka::DataRouteKafka;
use crate::raft::route::kv::DataRouteKv;
use crate::raft::route::mq9::DataRouteMq9;
use crate::raft::route::mqtt::DataRouteMqtt;
use crate::raft::route::nats::DataRouteNats;
use broker_core::cache::NodeCacheManager;
use bytes::Bytes;
use data::{StorageData, StorageDataType};
use delay_task::manager::DelayTaskManager;
use rocksdb_engine::rocksdb::RocksDBEngine;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub mod amqp;
pub mod common;
pub mod data;
pub mod engine;
pub mod kafka;
pub mod kv;
pub mod mq9;
pub mod mqtt;
pub mod nats;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct AppResponseData {
    pub value: Option<Bytes>,
}

#[derive(Clone)]
pub struct DataRoute {
    route_kv: DataRouteKv,
    route_mq9: DataRouteMq9,
    route_mqtt: DataRouteMqtt,
    route_nats: DataRouteNats,
    route_journal: DataRouteJournal,
    route_cluster: DataRouteCluster,
    route_kafka: DataRouteKafka,
    route_amqp: DataRouteAmqp,
}

impl DataRoute {
    pub fn new(
        rocksdb_engine_handler: Arc<RocksDBEngine>,
        cache_manager: Arc<MetaCacheManager>,
        delay_task_manager: Arc<DelayTaskManager>,
        node_cache: Arc<NodeCacheManager>,
    ) -> DataRoute {
        let route_kv = DataRouteKv::new(rocksdb_engine_handler.clone());
        let route_mqtt = DataRouteMqtt::new(
            rocksdb_engine_handler.clone(),
            cache_manager.clone(),
            node_cache.clone(),
            delay_task_manager.clone(),
        );

        let route_mq9 = DataRouteMq9::new(rocksdb_engine_handler.clone());
        let route_nats = DataRouteNats::new(rocksdb_engine_handler.clone());
        let route_cluster =
            DataRouteCluster::new(rocksdb_engine_handler.clone(), cache_manager.clone());
        let route_kafka = DataRouteKafka::new(rocksdb_engine_handler.clone());
        let route_amqp = DataRouteAmqp::new(rocksdb_engine_handler.clone(), cache_manager.clone());
        let route_journal = DataRouteJournal::new(rocksdb_engine_handler, cache_manager);
        DataRoute {
            route_kv,
            route_mq9,
            route_mqtt,
            route_nats,
            route_journal,
            route_cluster,
            route_kafka,
            route_amqp,
        }
    }

    //Receive write operations performed by the Raft state machine and write subsequent service data after Raft state machine synchronization is complete.
    pub async fn route(
        &self,
        storage_data: &StorageData,
    ) -> Result<Option<Bytes>, MetaServiceError> {
        match storage_data.data_type {
            // Meta Service
            StorageDataType::KvSet => {
                self.route_kv.set(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::KvDelete => {
                self.route_kv.delete(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::ClusterAddNode => {
                let broker_epoch = self
                    .route_cluster
                    .add_node(storage_data.value.clone())
                    .await?;
                Ok(Some(Bytes::copy_from_slice(&broker_epoch.to_le_bytes())))
            }
            StorageDataType::ClusterDeleteNode => {
                self.route_cluster
                    .delete_node(storage_data.value.clone())
                    .await?;
                Ok(None)
            }

            StorageDataType::ResourceConfigSet => {
                self.route_cluster
                    .set_resource_config(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::ResourceConfigDelete => {
                self.route_cluster
                    .delete_resource_config(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::OffsetSet => {
                let committed = self
                    .route_cluster
                    .save_offset_data(storage_data.value.clone())?;
                Ok(Some(Bytes::copy_from_slice(&[committed as u8])))
            }
            StorageDataType::OffsetDelete => {
                self.route_cluster
                    .delete_offset_data(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::OffsetDeleteShards => {
                self.route_cluster
                    .delete_offset_data_shards(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::KafkaSetQuota => {
                self.route_kafka.set_quota(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::KafkaDeleteQuota => {
                self.route_kafka.delete_quota(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::KafkaSetScram => {
                self.route_kafka
                    .set_scram_credential(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::KafkaDeleteScram => {
                self.route_kafka
                    .delete_scram_credential(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::KafkaSetDelegationToken => {
                self.route_kafka
                    .set_delegation_token(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::KafkaDeleteDelegationToken => {
                self.route_kafka
                    .delete_delegation_token(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::AmqpSetExchange => {
                self.route_amqp.set_exchange(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::AmqpDeleteExchange => {
                self.route_amqp
                    .delete_exchange(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::AmqpSetQueue => {
                self.route_amqp.set_queue(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::AmqpDeleteQueue => {
                self.route_amqp.delete_queue(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::AmqpSetBinding => {
                self.route_amqp.set_binding(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::AmqpDeleteBinding => {
                self.route_amqp.delete_binding(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::TenantCreate => {
                self.route_cluster
                    .create_tenant(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::TenantUpdate => {
                self.route_cluster
                    .update_tenant(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::TenantDelete => {
                self.route_cluster
                    .delete_tenant(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::SchemaSet => {
                self.route_cluster.set_schema(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::SchemaDelete => {
                self.route_cluster
                    .delete_schema(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::SchemaBindSet => {
                self.route_cluster
                    .set_schema_bind(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::SchemaBindDelete => {
                self.route_cluster
                    .delete_schema_bind(storage_data.value.clone())?;
                Ok(None)
            }

            // Storage Engine
            StorageDataType::StorageEngineSetShard => Ok(Some(
                self.route_journal
                    .set_shard(storage_data.value.clone())
                    .await?,
            )),
            StorageDataType::StorageEngineDeleteShard => {
                self.route_journal
                    .delete_shard(storage_data.value.clone())
                    .await?;
                Ok(None)
            }
            StorageDataType::StorageEngineSetSegment => Ok(Some(
                self.route_journal
                    .set_segment(storage_data.value.clone())
                    .await?,
            )),
            StorageDataType::StorageEngineDeleteSegment => {
                self.route_journal
                    .delete_segment(storage_data.value.clone())
                    .await?;
                Ok(None)
            }

            StorageDataType::StorageEngineUpdateSegmentIsr => Ok(Some(
                self.route_journal
                    .update_segment_isr(storage_data.value.clone())
                    .await?,
            )),
            StorageDataType::StorageEngineSetSegmentMetadata => Ok(Some(
                self.route_journal
                    .set_segment_meta(storage_data.value.clone())
                    .await?,
            )),
            StorageDataType::StorageEngineDeleteSegmentMetadata => {
                self.route_journal
                    .delete_segment_meta(storage_data.value.clone())
                    .await?;
                Ok(None)
            }

            // Mqtt Broker
            StorageDataType::MqttSetAcl => {
                self.route_mqtt.create_acl(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttDeleteAcl => {
                self.route_mqtt.delete_acl(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttSetBlacklist => {
                self.route_mqtt
                    .create_blacklist(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttDeleteBlacklist => {
                self.route_mqtt
                    .delete_blacklist(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttSetUser => {
                self.route_mqtt.create_user(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttDeleteUser => {
                self.route_mqtt.delete_user(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttSetTopic => {
                self.route_mqtt
                    .create_topic(storage_data.value.clone())
                    .await?;
                Ok(None)
            }
            StorageDataType::MqttDeleteTopic => {
                self.route_mqtt.delete_topic(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttSetSession => {
                self.route_mqtt
                    .create_session(storage_data.value.clone())
                    .await?;
                Ok(None)
            }
            StorageDataType::MqttDeleteSession => {
                self.route_mqtt.delete_session(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttCreateTopicRewriteRule => {
                self.route_mqtt
                    .create_topic_rewrite_rule(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttDeleteTopicRewriteRule => {
                self.route_mqtt
                    .delete_topic_rewrite_rule(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttSetSubscribe => {
                self.route_mqtt.set_subscribe(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttDeleteSubscribe => {
                self.route_mqtt
                    .delete_subscribe(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttSetConnector => {
                self.route_mqtt.set_connector(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttDeleteConnector => {
                self.route_mqtt
                    .delete_connector(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttSetGroupLeader => {
                self.route_mqtt
                    .create_group_leader(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttDeleteGroupLeader => {
                self.route_mqtt
                    .delete_group_leader(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttAddGroupMember => {
                self.route_mqtt
                    .add_group_member(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttDeleteGroupMember => {
                self.route_mqtt
                    .delete_group_member(storage_data.value.clone())?;
                Ok(None)
            }

            // auto subscribe
            StorageDataType::MqttCreateAutoSubscribeRule => {
                self.route_mqtt
                    .create_auto_subscribe_rule(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::MqttDeleteAutoSubscribeRule => {
                self.route_mqtt
                    .delete_auto_subscribe_rule(storage_data.value.clone())?;
                Ok(None)
            }

            // nats subscribe
            StorageDataType::NatsSetSubscribe => {
                self.route_nats.set_subscribe(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::NatsDeleteSubscribe => {
                self.route_nats
                    .delete_subscribe(storage_data.value.clone())?;
                Ok(None)
            }

            // mq9
            StorageDataType::Mq9CreateMail => {
                self.route_mq9.create_mail(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::Mq9DeleteMail => {
                self.route_mq9.delete_mail(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::Mq9CreateAgent => {
                self.route_mq9.create_agent(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::Mq9DeleteAgent => {
                self.route_mq9.delete_agent(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::Mq9CreateForwardRule => {
                self.route_mq9
                    .create_forward_rule(storage_data.value.clone())?;
                Ok(None)
            }
            StorageDataType::Mq9DeleteForwardRule => {
                self.route_mq9
                    .delete_forward_rule(storage_data.value.clone())?;
                Ok(None)
            }
        }
    }
}
