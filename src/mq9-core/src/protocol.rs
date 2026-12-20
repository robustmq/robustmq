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

// ── Requests ──────────────────────────────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize)]
pub struct AgentRegisterReq {
    pub name: String,
    pub payload: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AgentReportReq {
    pub name: String,
    pub report_info: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MailboxCreateReq {
    pub name: Option<String>,
    pub ttl: Option<u64>,
    pub desc: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct MsgQueryReq {
    pub key: Option<String>,
    pub tags: Option<Vec<String>>,
    pub since: Option<u64>,
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliverPolicy {
    Earliest,
    #[default]
    Latest,
    FromTime,
    FromId,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MsgAckReq {
    pub group_name: String,
    pub mail_address: String,
    pub msg_id: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MsgFetchConfig {
    pub num_msgs: Option<u32>,
    /// If the mailbox is empty, the server waits this many milliseconds before returning.
    /// Defaults to 500 ms when not specified.
    pub max_wait_ms: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MsgFetchReq {
    /// Consumer group name. When omitted, a transient random group is used —
    /// no offset is committed and every call starts fresh from `deliver`.
    pub group_name: Option<String>,
    #[serde(default = "DeliverPolicy::default")]
    pub deliver: DeliverPolicy,
    pub from_time: Option<u64>,
    pub from_id: Option<u64>,
    pub force_deliver: Option<bool>,
    pub config: Option<MsgFetchConfig>,
    /// Shared-subscription pull mode. When true and `group_name` is set,
    /// concurrent fetchers in the same group compete for messages: offsets are
    /// committed as soon as a message is returned to one fetcher, so each
    /// message is delivered to only one member of the group.
    #[serde(default)]
    pub shared: Option<bool>,
}

// ── Reply item ────────────────────────────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize)]
pub struct MsgItem {
    pub msg_id: u64,
    pub payload: String,
    pub priority: String,
    pub header: Option<Vec<u8>>,
    pub create_time: u64,
    /// Callback mailbox carried by the `mq9-reply-to` header (or NATS reply-to).
    #[serde(default)]
    pub reply_to: Option<String>,
    /// True when the payload was recognized as an A2A protocol message.
    #[serde(default)]
    pub is_a2a: bool,
}

// ── Per-command reply types ───────────────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct MailboxCreateReply {
    pub error: String,
    #[serde(default)]
    pub mail_address: String,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct MsgSendReply {
    pub error: String,
    #[serde(default)]
    pub msg_id: i64,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct MsgFetchReply {
    pub error: String,
    #[serde(default)]
    pub messages: Vec<MsgItem>,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct MsgAckReply {
    pub error: String,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct MsgQueryReply {
    pub error: String,
    #[serde(default)]
    pub messages: Vec<MsgItem>,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct MsgDeleteReply {
    pub error: String,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct AgentRegisterReply {
    pub error: String,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct AgentUnregisterReply {
    pub error: String,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct AgentReportReply {
    pub error: String,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct AgentDiscoverReq {
    pub text: Option<String>,
    pub limit: Option<u32>,
    pub page: Option<u32>,
    /// Structured filter: match AgentCard `skills[].id` (any of).
    #[serde(default)]
    pub skills: Option<Vec<String>>,
    /// Structured filter: match AgentCard `skills[].tags` (any of).
    #[serde(default)]
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct AgentDiscoverReply {
    pub error: String,
    #[serde(default)]
    pub agents: Vec<serde_json::Value>,
}

// ── Helpers ───────────────────────────────────────────────────────────────────

pub fn err_reply(error: impl Into<String>) -> String {
    #[derive(Serialize)]
    struct ErrOnly {
        error: String,
    }
    serde_json::to_string(&ErrOnly {
        error: error.into(),
    })
    .unwrap_or_default()
}
