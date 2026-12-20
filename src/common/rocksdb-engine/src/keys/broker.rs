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

use super::PREFIX_BROKER;

// =====================================================================
// Broker namespace (PREFIX_BROKER = "/broker/") — broker-local runtime
// records: system alarms and audit/observability logs.
// =====================================================================

// System alarm events.
pub fn system_event_key(alarm_name: &str, create_time: i64) -> String {
    format!(
        "{}system_alarm/{}/{}",
        PREFIX_BROKER, alarm_name, create_time
    )
}

pub fn system_event_prefix_key() -> String {
    format!("{}system_alarm/", PREFIX_BROKER)
}

// Ban (blacklist) audit log.
pub fn ban_log_key(tenant: &str, ban_type: &str, resource_name: &str, create_time: i64) -> String {
    format!(
        "{}ban_log/{}/{}/{}/{}",
        PREFIX_BROKER, tenant, ban_type, resource_name, create_time
    )
}

pub fn ban_log_prefix_key() -> String {
    format!("{}ban_log/", PREFIX_BROKER)
}

pub fn ban_log_prefix_key_by_tenant(tenant: &str) -> String {
    format!("{}ban_log/{}/", PREFIX_BROKER, tenant)
}

// mq9 / NATS security audit log. `seq` disambiguates same-millisecond records.
pub fn mq9_audit_log_key(tenant: &str, create_time: u128, seq: u64) -> String {
    format!(
        "{}mq9_audit/{}/{:020}/{:010}",
        PREFIX_BROKER, tenant, create_time, seq
    )
}

pub fn mq9_audit_log_prefix_key() -> String {
    format!("{}mq9_audit/", PREFIX_BROKER)
}

pub fn mq9_audit_log_prefix_key_by_tenant(tenant: &str) -> String {
    format!("{}mq9_audit/{}/", PREFIX_BROKER, tenant)
}

// Slow-subscription audit log.
pub fn slow_sub_log_key(tenant: &str, client_id: &str, topic_name: &str) -> String {
    format!(
        "{}slow_sub_log/{}/{}/{}",
        PREFIX_BROKER, tenant, client_id, topic_name
    )
}

pub fn slow_sub_log_prefix_key() -> String {
    format!("{}slow_sub_log/", PREFIX_BROKER)
}

pub fn slow_sub_log_prefix_key_by_tenant(tenant: &str) -> String {
    format!("{}slow_sub_log/{}/", PREFIX_BROKER, tenant)
}
