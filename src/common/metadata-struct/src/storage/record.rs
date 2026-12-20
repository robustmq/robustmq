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

use bytes::Bytes;
use common_base::{
    error::common::CommonError,
    tools::now_second,
    utils::{crc::calc_crc32, serialize},
};
use rkyv::{Archive, Deserialize as RkyvDeserialize, Serialize as RkyvSerialize};
use serde::{Deserialize, Serialize};

#[derive(Archive, RkyvSerialize, RkyvDeserialize, Clone, Debug, Serialize, Deserialize)]
pub struct StorageHeader {
    pub name: String,
    pub value: String,
}

#[derive(
    Archive, RkyvSerialize, RkyvDeserialize, Clone, Debug, Serialize, Deserialize, Default,
)]
pub struct StorageRecordMetadata {
    pub offset: u64,
    pub shard: String,
    pub segment: u32,
    pub header: Option<Vec<StorageHeader>>,
    pub key: Option<Bytes>,
    pub tags: Option<Vec<String>>,
    pub create_t: u64,
    pub expire_at: u64,
    pub crc_num: u32,
}

impl StorageRecordMetadata {
    pub fn encode(&self) -> Vec<u8> {
        rkyv::to_bytes::<rkyv::rancor::Error>(self)
            .unwrap()
            .to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Box<dyn std::error::Error>> {
        Ok(rkyv::from_bytes::<Self, rkyv::rancor::Error>(bytes)?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        offset: u64,
        shard: &str,
        segment: u32,
        header: &Option<Vec<StorageHeader>>,
        key: &Option<Bytes>,
        tags: &Option<Vec<String>>,
        expire_at: u64,
        data: &Bytes,
    ) -> Self {
        StorageRecordMetadata {
            offset,
            shard: shard.to_string(),
            segment,
            header: header.clone(),
            key: key.clone(),
            tags: tags.clone(),
            create_t: now_second(),
            crc_num: calc_crc32(data),
            expire_at,
        }
    }

    /// Create a minimal metadata (Builder pattern entry point)
    pub fn build(offset: u64, shard: String, segment: u32) -> Self {
        StorageRecordMetadata {
            offset,
            shard,
            segment,
            header: None,
            key: None,
            tags: None,
            create_t: now_second(),
            crc_num: 0,
            expire_at: 0,
        }
    }

    /// Set offset (chainable)
    pub fn with_offset(mut self, offset: u64) -> Self {
        self.offset = offset;
        self
    }

    /// Set shard (chainable)
    pub fn with_shard(mut self, shard: String) -> Self {
        self.shard = shard;
        self
    }

    /// Set segment (chainable)
    pub fn with_segment(mut self, segment: u32) -> Self {
        self.segment = segment;
        self
    }

    /// Set header (chainable)
    pub fn with_header(mut self, header: Option<Vec<StorageHeader>>) -> Self {
        self.header = header;
        self
    }

    /// Set key (chainable)
    pub fn with_key(mut self, key: Option<Bytes>) -> Self {
        self.key = key;
        self
    }

    /// Set tags (chainable)
    pub fn with_tags(mut self, tags: Option<Vec<String>>) -> Self {
        self.tags = tags;
        self
    }

    /// Set timestamp (chainable)
    pub fn with_timestamp(mut self, timestamp: u64) -> Self {
        self.create_t = timestamp;
        self
    }

    /// Set create_t (chainable)
    pub fn with_create_t(mut self, create_t: u64) -> Self {
        self.create_t = create_t;
        self
    }

    /// Set crc_num from data (chainable)
    pub fn with_crc_from_data(mut self, data: &Bytes) -> Self {
        self.crc_num = calc_crc32(data);
        self
    }

    /// Set crc_num directly (chainable)
    pub fn with_crc_num(mut self, crc_num: u32) -> Self {
        self.crc_num = crc_num;
        self
    }

    /// Set expire_at (chainable)
    pub fn with_expire_at(mut self, expire_at: u64) -> Self {
        self.expire_at = expire_at;
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageRecord {
    pub metadata: StorageRecordMetadata,
    pub protocol_data: Option<StorageRecordProtocolData>,
    pub data: Bytes,
}

impl StorageRecord {
    pub fn encode(&self) -> Result<Vec<u8>, CommonError> {
        serialize::serialize(self)
    }

    pub fn decode(data: &[u8]) -> Result<Self, CommonError> {
        serialize::deserialize(data)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct StorageRecordProtocolData {
    pub mqtt: Option<StorageRecordProtocolDataMqtt>,
    pub nats: Option<StorageRecordProtocolDataNats>,
    pub mq9: Option<StorageRecordProtocolDataMq9>,
    pub amqp: Option<StorageRecordProtocolDataAmqp>,
}

impl StorageRecordProtocolData {}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct StorageRecordProtocolDataMqtt {
    pub client_id: String,
    pub retain: bool,
    pub format_indicator: Option<u8>,
    pub response_topic: Option<String>,
    pub correlation_data: Option<Bytes>,
    pub content_type: Option<String>,
    pub user_properties: Vec<(String, String)>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct StorageRecordProtocolDataNats {
    pub reply_to: Option<String>,
    pub header: Option<Bytes>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct StorageRecordProtocolDataMq9 {
    pub priority: String,
    pub header: Option<Bytes>,
    pub reply_to: Option<String>,
    /// True when the payload was recognized as an A2A protocol message at ingress.
    #[serde(default)]
    pub is_a2a: bool,
}

/// AMQP's `AMQPProperties`, carried opaquely through storage so Basic.Deliver
/// and Basic.GetOk can reconstruct the original properties on redelivery
/// instead of always sending an empty set.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct StorageRecordProtocolDataAmqp {
    pub content_type: Option<String>,
    pub content_encoding: Option<String>,
    pub delivery_mode: Option<u8>,
    pub priority: Option<u8>,
    pub correlation_id: Option<String>,
    pub reply_to: Option<String>,
    pub expiration: Option<String>,
    pub message_id: Option<String>,
    pub timestamp: Option<u64>,
    pub kind: Option<String>,
    pub user_id: Option<String>,
    pub app_id: Option<String>,
    pub cluster_id: Option<String>,
    pub headers: Vec<(String, String)>,
    // Set true when this record was written by the requeue primitive
    // (Nack/Reject/Recover, connection cleanup, or crash recovery), so a
    // later Get/Consume can report AMQP's `redelivered` flag correctly.
    pub redelivered: bool,
}
