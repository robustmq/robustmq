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
    state::HttpState,
    tool::{
        query::{apply_pagination, apply_sorting, build_query_params, Queryable},
        PageReplyData,
    },
};
use axum::extract::{Query, State};
use axum::Json;
use common_base::http_response::{error_response, success_response};
use common_config::broker::broker_config;
use grpc_clients::meta::mq9::call::{
    placement_create_mq9_forward_rule, placement_delete_mq9_forward_rule,
};
use metadata_struct::mq9::forward_rule::Mq9ForwardRule;
use protocol::meta::meta_service_mq9::{CreateForwardRuleRequest, DeleteForwardRuleRequest};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct ForwardRuleListReq {
    pub tenant: Option<String>,
    pub rule_name: Option<String>,
    pub limit: Option<u32>,
    pub page: Option<u32>,
    pub sort_field: Option<String>,
    pub sort_by: Option<String>,
}

impl Queryable for Mq9ForwardRule {
    fn get_field_str(&self, field: &str) -> Option<String> {
        match field {
            "tenant" => Some(self.tenant.clone()),
            "rule_name" => Some(self.rule_name.clone()),
            _ => None,
        }
    }
}

pub async fn forward_rule_list(
    State(state): State<Arc<HttpState>>,
    Query(params): Query<ForwardRuleListReq>,
) -> String {
    let nats_context = match &state.nats_context {
        Some(ctx) => ctx,
        None => return error_response("nats-broker is not running".to_string()),
    };

    // Require an explicit tenant scope so rules cannot be enumerated across
    // tenants through an unfiltered listing.
    let tenant = match params.tenant.as_deref() {
        Some(t) if !t.trim().is_empty() => t,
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

    let rules: Vec<Mq9ForwardRule> = nats_context
        .cache_manager
        .forward_rules
        .iter()
        .flat_map(|entry| entry.value().clone())
        .filter(|rule| {
            if rule.tenant != tenant {
                return false;
            }
            if let Some(name) = params.rule_name.as_deref() {
                if rule.rule_name != name {
                    return false;
                }
            }
            true
        })
        .collect();

    let sorted = apply_sorting(rules, &options);
    let pagination = apply_pagination(sorted, &options);

    success_response(PageReplyData {
        data: pagination.0,
        total_count: pagination.1,
    })
}

pub async fn forward_rule_create(
    State(state): State<Arc<HttpState>>,
    Json(rule): Json<Mq9ForwardRule>,
) -> String {
    if rule.tenant.trim().is_empty() || rule.rule_name.trim().is_empty() {
        return error_response("tenant and rule_name are required".to_string());
    }
    let content = match rule.encode() {
        Ok(content) => content,
        Err(e) => return error_response(e.to_string()),
    };
    let request = CreateForwardRuleRequest {
        tenant: rule.tenant.clone(),
        content,
    };
    match placement_create_mq9_forward_rule(
        &state.client_pool,
        &broker_config().get_meta_service_addr(),
        request,
    )
    .await
    {
        Ok(_) => success_response("success"),
        Err(e) => error_response(e.to_string()),
    }
}

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct DeleteForwardRuleReq {
    pub tenant: String,
    pub rule_name: String,
}

pub async fn forward_rule_delete(
    State(state): State<Arc<HttpState>>,
    Json(params): Json<DeleteForwardRuleReq>,
) -> String {
    if params.tenant.trim().is_empty() || params.rule_name.trim().is_empty() {
        return error_response("tenant and rule_name are required".to_string());
    }
    let request = DeleteForwardRuleRequest {
        tenant: params.tenant,
        rule_name: params.rule_name,
    };
    match placement_delete_mq9_forward_rule(
        &state.client_pool,
        &broker_config().get_meta_service_addr(),
        request,
    )
    .await
    {
        Ok(_) => success_response("success"),
        Err(e) => error_response(e.to_string()),
    }
}
