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

use crate::{
    auth::AdminPrincipal,
    state::HttpState,
    tool::{
        query::{apply_pagination, apply_sorting, build_query_params, Queryable},
        PageReplyData,
    },
};
use axum::extract::{Extension, Query, State};
use common_base::http_response::{error_response, success_response};
use metadata_struct::mq9::audit::Mq9AuditLog;
use nats_broker::core::audit::Mq9AuditStorage;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct AuditLogListReq {
    pub tenant: Option<String>,
    pub action: Option<String>,
    pub result: Option<String>,
    pub resource: Option<String>,
    pub limit: Option<u32>,
    pub page: Option<u32>,
    pub sort_field: Option<String>,
    pub sort_by: Option<String>,
}

impl Queryable for Mq9AuditLog {
    fn get_field_str(&self, field: &str) -> Option<String> {
        match field {
            "tenant" => Some(self.tenant.clone()),
            "action" => Some(self.action.clone()),
            "result" => Some(self.result.clone()),
            "resource" => Some(self.resource.clone()),
            "create_time" => Some(format!("{:020}", self.create_time)),
            _ => None,
        }
    }
}

/// List this node's mq9 audit records for one tenant.
///
/// The admin API is a global super-admin surface: `tenant` is an explicit
/// query filter, not an authorization boundary. Access requires an
/// authenticated admin principal inserted by `auth_middleware`, checked here
/// explicitly as defense in depth.
pub async fn audit_log_list(
    State(state): State<Arc<HttpState>>,
    Extension(principal): Extension<AdminPrincipal>,
    Query(params): Query<AuditLogListReq>,
) -> String {
    if !principal.is_admin {
        return error_response("forbidden: admin role required".to_string());
    }

    let tenant = match params.tenant.as_deref() {
        Some(t) if !t.trim().is_empty() => t.to_string(),
        _ => return error_response("tenant is required".to_string()),
    };

    let options = build_query_params(
        params.page,
        params.limit,
        params.sort_field,
        params.sort_by,
        None,
        None,
        None,
    );

    let logs = match Mq9AuditStorage::new(state.rocksdb_engine_handler.clone()).list(Some(&tenant))
    {
        Ok(logs) => logs,
        Err(e) => return error_response(e.to_string()),
    };

    let filtered: Vec<Mq9AuditLog> = logs
        .into_iter()
        .filter(|l| l.tenant == tenant)
        .filter(|l| params.action.as_deref().is_none_or(|a| l.action == a))
        .filter(|l| params.result.as_deref().is_none_or(|r| l.result == r))
        .filter(|l| params.resource.as_deref().is_none_or(|r| l.resource == r))
        .collect();

    let sorted = apply_sorting(filtered, &options);
    let pagination = apply_pagination(sorted, &options);
    success_response(PageReplyData {
        data: pagination.0,
        total_count: pagination.1,
    })
}
