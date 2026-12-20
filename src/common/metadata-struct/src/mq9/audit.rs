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

/// One mq9 / NATS security-audit record, stored broker-locally.
///
/// Records security-relevant events: every mq9 command (who did what on which
/// resource and the result), plus denied CONNECT / publish attempts and rate
/// limit rejections. The message payload itself is never stored.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Mq9AuditLog {
    pub tenant: String,
    /// e.g. `MSG.SEND`, `MAILBOX.CREATE`, `CONNECT`, `PUBLISH`.
    pub action: String,
    /// Target mailbox / subject / agent (empty when not applicable).
    pub resource: String,
    pub user: String,
    pub client_name: String,
    pub source_ip: String,
    pub connect_id: u64,
    /// `allowed` | `denied` | `rate_limited` | `error`.
    pub result: String,
    pub detail: String,
    /// Milliseconds since epoch.
    pub create_time: u128,
}
