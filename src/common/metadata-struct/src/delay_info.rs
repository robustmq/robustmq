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

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DelayMessageIndexInfo {
    pub unique_id: String,
    pub tenant: String,
    pub target_topic_name: String,
    pub offset: u64,
    pub target_timestamp: u64,
    pub retry_count: u32,
    /// The protocol the message was published with: "mqtt", "mq9", "nats", "kafka" or "amqp".
    /// Empty for an entry saved before this field existed.
    pub protocol: String,
    /// Broker id of the node whose delay queue holds the message. `None` for an entry saved
    /// before this field existed.
    pub holder: Option<u64>,
    /// The partition the message is delivered to (Kafka). `None`: the adapter's own choice.
    pub partition: Option<u32>,
    /// The message's own key. The stored copy is keyed by `unique_id`, so the key is kept here
    /// for protocols that deliver the message as it was published.
    pub key: Option<Vec<u8>>,
    /// Publish order on the holding node. Messages for one target that fall due at the same
    /// second are delivered in this order.
    pub seq: u64,
}
