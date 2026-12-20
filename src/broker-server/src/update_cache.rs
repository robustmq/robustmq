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

use amqp_broker::core::cache::AmqpCacheManager;
use broker_core::dynamic_config::{update_cluster_dynamic_config, ClusterDynamicConfig};
use common_base::error::{common::CommonError, ResultCommonError};
use common_base::utils::serialize;
use kafka_broker::core::cache::KafkaCacheManager;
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
use metadata_struct::mqtt::share_group::{ShareGroup, ShareGroupMember, ShareGroupParams};
use metadata_struct::nats::subscribe::NatsSubscribe;
use metadata_struct::resource_config::ResourceConfig;
use metadata_struct::schema::{SchemaData, SchemaResourceBind};
use metadata_struct::tenant::Tenant;
use metadata_struct::topic::Topic;
use mqtt_broker::core::topic::{create_topic_by_mqtt, delete_topic_by_mqtt};
use tracing::warn;

use mqtt_broker::{
    broker::MqttBrokerServerParams, core::dynamic_cache::update_mqtt_cache_metadata,
};
use nats_broker::core::topic::{create_topic_by_nats_and_mq9, delete_topic_by_nats_and_mq9};
use nats_broker::push::parse::{ParseAction, ParseSubscribeData, SubscribeSource};
use nats_broker::{
    broker::NatsBrokerServerParams, core::dynamic_cache::update_nats_cache_metadata,
};
use protocol::broker::broker::{
    BrokerUpdateCacheActionType, BrokerUpdateCacheResourceType, UpdateCacheRecord,
};
use std::str::FromStr;
use std::sync::Arc;
use storage_engine::{core::dynamic_cache::update_storage_cache_metadata, StorageEngineParams};

pub async fn update_cache(
    mqtt_params: &MqttBrokerServerParams,
    nats_params: &NatsBrokerServerParams,
    storage_params: &StorageEngineParams,
    kafka_cache: &Arc<KafkaCacheManager>,
    amqp_cache: &Arc<AmqpCacheManager>,
    record: &UpdateCacheRecord,
) -> ResultCommonError {
    match record.resource_type() {
        // MQTT Broker
        BrokerUpdateCacheResourceType::Session
        | BrokerUpdateCacheResourceType::Subscribe
        | BrokerUpdateCacheResourceType::AutoSubscribeRule
        | BrokerUpdateCacheResourceType::TopicRewriteRule => {
            if let Err(e) = update_mqtt_cache_metadata(
                &mqtt_params.cache_manager,
                &mqtt_params.subscribe_manager,
                record,
            )
            .await
            {
                return Err(CommonError::CommonError(e.to_string()));
            }
        }

        // Cluster — Node, Config, Tenant, User, Acl, Blacklist, Group, ShareGroupMember, Connector, Schema, Topic
        BrokerUpdateCacheResourceType::ClusterResourceConfig
        | BrokerUpdateCacheResourceType::Node
        | BrokerUpdateCacheResourceType::Tenant
        | BrokerUpdateCacheResourceType::User
        | BrokerUpdateCacheResourceType::Acl
        | BrokerUpdateCacheResourceType::Blacklist
        | BrokerUpdateCacheResourceType::ShareGroup
        | BrokerUpdateCacheResourceType::ShareGroupMember
        | BrokerUpdateCacheResourceType::Connector
        | BrokerUpdateCacheResourceType::Schema
        | BrokerUpdateCacheResourceType::SchemaResource
        | BrokerUpdateCacheResourceType::GroupOffset
        | BrokerUpdateCacheResourceType::Topic => {
            if let Err(e) = update_cluster_cache_metadata(mqtt_params, nats_params, record).await {
                return Err(CommonError::CommonError(e.to_string()));
            }
        }

        // Kafka
        BrokerUpdateCacheResourceType::KafkaQuota => {
            let quota: KafkaClientQuota = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    kafka_cache.set_quota(quota);
                }
                BrokerUpdateCacheActionType::Delete => {
                    kafka_cache.remove_quota(&quota.entity_key());
                }
            }
        }

        BrokerUpdateCacheResourceType::KafkaDelegationToken => match record.action_type() {
            BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                let token: KafkaDelegationToken = serialize::deserialize(&record.data)?;
                kafka_cache.set_delegation_token(token);
            }
            BrokerUpdateCacheActionType::Delete => {
                let token_id: String = serialize::deserialize(&record.data)?;
                kafka_cache.remove_delegation_token(&token_id);
            }
        },

        BrokerUpdateCacheResourceType::KafkaScram => {
            let credential: KafkaScramCredential = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    kafka_cache.set_scram_credential(credential);
                }
                BrokerUpdateCacheActionType::Delete => {
                    kafka_cache.remove_scram_credential(&credential.entity_key());
                }
            }
        }

        // AMQP
        BrokerUpdateCacheResourceType::AmqpExchange => {
            let exchange: AmqpExchange = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    amqp_cache.set_exchange(exchange);
                }
                BrokerUpdateCacheActionType::Delete => {
                    amqp_cache.remove_exchange(&exchange.tenant, &exchange.exchange_name);
                }
            }
        }

        BrokerUpdateCacheResourceType::AmqpQueue => {
            let queue: AmqpQueue = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    amqp_cache.set_queue(queue);
                }
                BrokerUpdateCacheActionType::Delete => {
                    amqp_cache.remove_queue(&queue.tenant, &queue.queue_name);
                }
            }
        }

        BrokerUpdateCacheResourceType::AmqpBinding => {
            let binding: AmqpBinding = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    amqp_cache.set_binding(binding);
                }
                BrokerUpdateCacheActionType::Delete => {
                    amqp_cache.remove_binding(&binding.tenant, &binding.key());
                }
            }
        }

        // NATS / MQ9
        BrokerUpdateCacheResourceType::NatsSubscribe
        | BrokerUpdateCacheResourceType::Mq9Mail
        | BrokerUpdateCacheResourceType::Mq9Agent
        | BrokerUpdateCacheResourceType::Mq9ForwardRule => {
            if let Err(e) = update_nats_cache_metadata(
                &nats_params.cache_manager,
                &nats_params.subscribe_manager,
                record,
            )
            .await
            {
                return Err(CommonError::CommonError(e.to_string()));
            }
        }

        // Storage Engine
        BrokerUpdateCacheResourceType::Shard
        | BrokerUpdateCacheResourceType::Segment
        | BrokerUpdateCacheResourceType::SegmentMeta => {
            if let Err(e) = update_storage_cache_metadata(
                &storage_params.cache_manager,
                &storage_params.rocksdb_engine_handler,
                &storage_params.fetcher_manager,
                record,
            )
            .await
            {
                return Err(CommonError::CommonError(e.to_string()));
            }
        }
    }
    Ok(())
}

pub async fn update_cluster_cache_metadata(
    mqtt_params: &MqttBrokerServerParams,
    nats_params: &NatsBrokerServerParams,
    record: &UpdateCacheRecord,
) -> Result<(), CommonError> {
    match record.resource_type() {
        BrokerUpdateCacheResourceType::Node => {
            let node: BrokerNode = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    mqtt_params.node_cache.add_node(node);
                }
                BrokerUpdateCacheActionType::Delete => {
                    mqtt_params.node_cache.remove_node(node);
                }
            }
        }

        BrokerUpdateCacheResourceType::ClusterResourceConfig => {
            let config: ResourceConfig = serialize::deserialize(&record.data)?;
            // `config.resource` is built by joining the resource path segments
            // with '/' (see `ClusterStorage::dynamic_config_resources`, which
            // always prefixes with "cluster", e.g. "cluster/KafkaDynamic"),
            // but `ClusterDynamicConfig::from_str` only recognizes bare
            // variant names ("KafkaDynamic"). Matching on the full joined
            // string always failed here, silently (the `if let Ok` swallowed
            // it) — meaning every node *other* than the one that handled the
            // original admin-API write never applied cluster dynamic-config
            // changes at all, no matter how long it waited. Use the last path
            // segment, which is the actual resource-type name regardless of
            // how many segments precede it.
            let resource_type = config
                .resource
                .rsplit('/')
                .next()
                .unwrap_or(&config.resource);
            match ClusterDynamicConfig::from_str(resource_type) {
                Ok(config_type) => {
                    update_cluster_dynamic_config(
                        &mqtt_params.node_cache,
                        config_type,
                        config.config,
                    )?;
                }
                Err(e) => {
                    warn!(
                        "Unrecognized ClusterResourceConfig resource '{}': {}",
                        config.resource, e
                    );
                }
            }
        }

        BrokerUpdateCacheResourceType::Topic => match record.action_type() {
            BrokerUpdateCacheActionType::Create => {
                // Cache
                let topic = serialize::deserialize::<Topic>(&record.data)?;
                mqtt_params.node_cache.add_topic(&topic);

                // MQTT Broker
                create_topic_by_mqtt(
                    &mqtt_params.cache_manager,
                    &mqtt_params.subscribe_manager,
                    &topic,
                )
                .await?;

                // Nats & MQ9
                create_topic_by_nats_and_mq9(nats_params.subscribe_manager.clone(), &topic).await;

                // Kafka
            }

            BrokerUpdateCacheActionType::Update => {}
            BrokerUpdateCacheActionType::Delete => {
                // Cache
                let topic = serialize::deserialize::<Topic>(&record.data)?;
                mqtt_params
                    .node_cache
                    .delete_topic(&topic.tenant, &topic.topic_name);

                // MQTT Broker
                delete_topic_by_mqtt(&topic, &mqtt_params.subscribe_manager).await?;

                // Nats & MQ9
                delete_topic_by_nats_and_mq9(nats_params.subscribe_manager.clone(), &topic).await;

                // Kafka
            }
        },

        BrokerUpdateCacheResourceType::Tenant => {
            let tenant: Tenant = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    mqtt_params.node_cache.add_tenant(tenant);
                }
                BrokerUpdateCacheActionType::Delete => {
                    mqtt_params.node_cache.remove_tenant(&tenant.tenant_name);
                }
            }
        }

        BrokerUpdateCacheResourceType::User => {
            let user: SecurityUser = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    mqtt_params.security_manager.metadata.add_user(user);
                }
                BrokerUpdateCacheActionType::Delete => {
                    mqtt_params
                        .security_manager
                        .metadata
                        .del_user(&user.tenant, &user.username);
                }
            }
        }

        BrokerUpdateCacheResourceType::Acl => {
            let acl: SecurityAcl = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    mqtt_params.security_manager.metadata.add_acl(acl);
                }
                BrokerUpdateCacheActionType::Delete => {
                    mqtt_params.security_manager.metadata.remove_acl(acl);
                }
            }
        }

        BrokerUpdateCacheResourceType::Blacklist => {
            let blacklist: SecurityBlackList = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    mqtt_params
                        .security_manager
                        .metadata
                        .add_blacklist(blacklist);
                }
                BrokerUpdateCacheActionType::Delete => {
                    mqtt_params
                        .security_manager
                        .metadata
                        .remove_blacklist(blacklist);
                }
            }
        }

        BrokerUpdateCacheResourceType::Connector => {
            let connector: MQTTConnector = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    mqtt_params.connector_manager.add_connector(&connector);
                }
                BrokerUpdateCacheActionType::Delete => {
                    mqtt_params
                        .connector_manager
                        .remove_connector(&connector.connector_name);
                }
            }
        }

        BrokerUpdateCacheResourceType::Schema => {
            let schema: SchemaData = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    mqtt_params.schema_manager.add_schema(schema);
                }
                BrokerUpdateCacheActionType::Delete => {
                    mqtt_params
                        .schema_manager
                        .remove_schema(&schema.tenant, &schema.name);
                }
            }
        }

        BrokerUpdateCacheResourceType::SchemaResource => {
            let schema_resource: SchemaResourceBind = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    mqtt_params.schema_manager.add_bind(&schema_resource);
                }
                BrokerUpdateCacheActionType::Delete => {
                    mqtt_params.schema_manager.remove_bind(&schema_resource);
                }
            }
        }

        BrokerUpdateCacheResourceType::GroupOffset => match record.action_type() {
            BrokerUpdateCacheActionType::Create => {}
            BrokerUpdateCacheActionType::Update => {
                let del: GroupOffsetShardsDelete = serialize::deserialize(&record.data)?;
                mqtt_params
                    .storage_driver_manager
                    .offset_manager
                    .remove_shards(&del.tenant, &del.group_name, &del.shard_names);
            }
            BrokerUpdateCacheActionType::Delete => {
                let group: ShareGroup = serialize::deserialize(&record.data)?;
                mqtt_params
                    .storage_driver_manager
                    .offset_manager
                    .remove_group(&group.tenant, &group.group_name);
            }
        },

        BrokerUpdateCacheResourceType::ShareGroup => {
            let group: ShareGroup = serialize::deserialize(&record.data)?;
            match record.action_type() {
                BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                    mqtt_params.node_cache.add_share_group(group);
                }
                BrokerUpdateCacheActionType::Delete => {
                    mqtt_params
                        .node_cache
                        .remove_share_group(&group.tenant, &group.group_name);
                }
            }
        }

        BrokerUpdateCacheResourceType::ShareGroupMember => match record.action_type() {
            BrokerUpdateCacheActionType::Create | BrokerUpdateCacheActionType::Update => {
                let member: ShareGroupMember = serialize::deserialize(&record.data)?;
                nats_params.broker_cache.add_share_group_member(&member);
                // Only NATS needs this as a live subscription; AMQP re-reads
                // share_group_members fresh on every dispatch tick.
                if matches!(member.params, ShareGroupParams::NATS(_)) {
                    nats_params
                        .subscribe_manager
                        .send_parse_event(ParseSubscribeData {
                            action: ParseAction::Add,
                            source: SubscribeSource::NatsCore,
                            subscribe: Some(NatsSubscribe {
                                tenant: member.tenant,
                                connect_id: member.connect_id,
                                sid: member.sid,
                                broker_id: member.broker_id,
                                subject: member.sub_path,
                                queue_group: Some(member.group_name),
                                create_time: member.create_time,
                                known_topic_offsets: Default::default(),
                            }),
                            topic: None,
                        })
                        .await;
                }
            }

            BrokerUpdateCacheActionType::Delete => {
                let member: ShareGroupMember = serialize::deserialize(&record.data)?;
                nats_params.broker_cache.remove_share_group_member(&member);

                if matches!(member.params, ShareGroupParams::NATS(_)) {
                    nats_params
                        .subscribe_manager
                        .send_parse_event(ParseSubscribeData {
                            action: ParseAction::Remove,
                            source: SubscribeSource::NatsCore,
                            subscribe: Some(NatsSubscribe {
                                tenant: member.tenant,
                                connect_id: member.connect_id,
                                broker_id: member.broker_id,
                                queue_group: Some(member.group_name),
                                sid: member.sid,
                                subject: member.sub_path,
                                create_time: member.create_time,
                                known_topic_offsets: Default::default(),
                            }),
                            topic: None,
                        })
                        .await;
                }
            }
        },

        _ => {}
    }
    Ok(())
}
