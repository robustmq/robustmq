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

//! mq9 / NATS security audit log (broker-local RocksDB).

use common_base::error::common::CommonError;
use common_base::tools::now_millis;
use common_config::broker::broker_config;
use metadata_struct::mq9::audit::Mq9AuditLog;
use rocksdb_engine::keys::broker::{
    mq9_audit_log_key, mq9_audit_log_prefix_key, mq9_audit_log_prefix_key_by_tenant,
};
use rocksdb_engine::rocksdb::RocksDBEngine;
use rocksdb_engine::storage::broker::{engine_prefix_list_by_broker, engine_save_by_broker};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tracing::warn;

pub const AUDIT_ALLOWED: &str = "allowed";
pub const AUDIT_DENIED: &str = "denied";
pub const AUDIT_RATE_LIMITED: &str = "rate_limited";
pub const AUDIT_ERROR: &str = "error";

static AUDIT_SEQ: AtomicU64 = AtomicU64::new(0);

pub struct Mq9AuditStorage {
    rocksdb_engine_handler: Arc<RocksDBEngine>,
}

impl Mq9AuditStorage {
    pub fn new(rocksdb_engine_handler: Arc<RocksDBEngine>) -> Self {
        Mq9AuditStorage {
            rocksdb_engine_handler,
        }
    }

    pub fn save(&self, log: &Mq9AuditLog) -> Result<(), CommonError> {
        let seq = AUDIT_SEQ.fetch_add(1, Ordering::Relaxed);
        let key = mq9_audit_log_key(&log.tenant, log.create_time, seq);
        engine_save_by_broker(&self.rocksdb_engine_handler, &key, log.clone())
    }

    pub fn list(&self, tenant: Option<&str>) -> Result<Vec<Mq9AuditLog>, CommonError> {
        let prefix = match tenant {
            Some(t) => mq9_audit_log_prefix_key_by_tenant(t),
            None => mq9_audit_log_prefix_key(),
        };
        let data =
            engine_prefix_list_by_broker::<Mq9AuditLog>(&self.rocksdb_engine_handler, &prefix)?;
        Ok(data.into_iter().map(|raw| raw.data).collect())
    }
}

/// Identity of the connection an audit record is about.
pub struct AuditIdentity<'a> {
    pub tenant: &'a str,
    pub user: &'a str,
    pub client_name: &'a str,
    pub source_ip: &'a str,
    pub connect_id: u64,
}

/// Best-effort audit write: audit failures are logged, never fail the request.
pub fn record_audit(
    rocksdb_engine_handler: &Arc<RocksDBEngine>,
    identity: &AuditIdentity<'_>,
    action: &str,
    resource: &str,
    result: &str,
    detail: &str,
) {
    if !broker_config().nats_runtime.mq9_audit_enable {
        return;
    }
    let log = Mq9AuditLog {
        tenant: identity.tenant.to_string(),
        action: action.to_string(),
        resource: resource.to_string(),
        user: identity.user.to_string(),
        client_name: identity.client_name.to_string(),
        source_ip: identity.source_ip.to_string(),
        connect_id: identity.connect_id,
        result: result.to_string(),
        detail: detail.to_string(),
        create_time: now_millis(),
    };
    if let Err(e) = Mq9AuditStorage::new(rocksdb_engine_handler.clone()).save(&log) {
        warn!("Failed to write mq9 audit log: {}", e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rocksdb_engine::test::test_rocksdb_instance;

    #[test]
    fn audit_records_are_saved_and_listed_by_tenant() {
        let rocksdb = test_rocksdb_instance();
        let id_a = AuditIdentity {
            tenant: "tenant_a",
            user: "alice",
            client_name: "c1",
            source_ip: "127.0.0.1",
            connect_id: 1,
        };
        let id_b = AuditIdentity {
            tenant: "tenant_b",
            ..id_a
        };
        record_audit(&rocksdb, &id_a, "MSG.SEND", "mbox1", AUDIT_ALLOWED, "");
        record_audit(&rocksdb, &id_a, "MSG.SEND", "mbox1", AUDIT_ALLOWED, "");
        record_audit(&rocksdb, &id_b, "CONNECT", "", AUDIT_DENIED, "blacklisted");

        let storage = Mq9AuditStorage::new(rocksdb);
        let a = storage.list(Some("tenant_a")).unwrap();
        assert_eq!(a.len(), 2, "same-millisecond records must not overwrite");
        assert!(a
            .iter()
            .all(|l| l.tenant == "tenant_a" && l.user == "alice"));
        let b = storage.list(Some("tenant_b")).unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].result, AUDIT_DENIED);
        assert_eq!(storage.list(None).unwrap().len(), 3);
    }
}
