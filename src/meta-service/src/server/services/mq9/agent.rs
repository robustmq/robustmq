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

use crate::core::error::MetaServiceError;
use crate::core::notify::{send_notify_by_create_mq9_agent, send_notify_by_delete_mq9_agent};
use crate::raft::manager::MultiRaftManager;
use crate::raft::route::data::{StorageData, StorageDataType};
use crate::storage::mq9::agent::Mq9AgentStorage;
use common_base::utils::serialize::encode_to_bytes;
use metadata_struct::mq9::agent::MQ9Agent;
use node_call::NodeCallManager;
use protocol::meta::meta_service_mq9::{
    AgentSearchItem, CreateAgentReply, CreateAgentRequest, DeleteAgentReply, DeleteAgentRequest,
    ListAgentReply, ListAgentRequest, SearchAgentReply, SearchAgentRequest,
};
use rocksdb_engine::rocksdb::RocksDBEngine;
use std::pin::Pin;
use std::sync::Arc;
use tonic::codegen::tokio_stream::Stream;
use tonic::Status;

pub type ListAgentStream =
    Result<Pin<Box<dyn Stream<Item = Result<ListAgentReply, Status>> + Send>>, MetaServiceError>;

pub fn list_agent_by_req(
    rocksdb_engine_handler: &Arc<RocksDBEngine>,
    req: &ListAgentRequest,
) -> ListAgentStream {
    let storage = Mq9AgentStorage::new(rocksdb_engine_handler.clone());
    let agents: Vec<MQ9Agent> = if !req.tenant.is_empty() {
        storage.list_by_tenant(&req.tenant)?
    } else {
        storage.list()?
    };

    let output = async_stream::try_stream! {
        for agent in agents {
            yield ListAgentReply { agent: agent.encode()? };
        }
    };

    Ok(Box::pin(output))
}

pub async fn create_agent_by_req(
    raft_manager: &Arc<MultiRaftManager>,
    call_manager: &Arc<NodeCallManager>,
    rocksdb_engine_handler: &Arc<RocksDBEngine>,
    req: &CreateAgentRequest,
) -> Result<CreateAgentReply, MetaServiceError> {
    let agent = MQ9Agent::decode(&req.content)?;

    let storage = Mq9AgentStorage::new(rocksdb_engine_handler.clone());
    if storage.get(&req.tenant, &agent.name)?.is_some() {
        return Ok(CreateAgentReply {});
    }

    let data = StorageData::new(StorageDataType::Mq9CreateAgent, encode_to_bytes(req));
    raft_manager.write_data(&req.tenant, data).await?;

    send_notify_by_create_mq9_agent(call_manager, agent).await?;

    Ok(CreateAgentReply {})
}

pub async fn delete_agent_by_req(
    raft_manager: &Arc<MultiRaftManager>,
    call_manager: &Arc<NodeCallManager>,
    rocksdb_engine_handler: &Arc<RocksDBEngine>,
    req: &DeleteAgentRequest,
) -> Result<DeleteAgentReply, MetaServiceError> {
    let storage = Mq9AgentStorage::new(rocksdb_engine_handler.clone());
    if let Some(agent) = storage.get(&req.tenant, &req.name)? {
        let data = StorageData::new(StorageDataType::Mq9DeleteAgent, encode_to_bytes(req));
        raft_manager.write_data(&req.tenant, data).await?;
        send_notify_by_delete_mq9_agent(call_manager, agent).await?;
    }
    Ok(DeleteAgentReply {})
}

const DEFAULT_SEARCH_LIMIT: u32 = 10;

pub async fn search_agent_by_req(
    rocksdb_engine_handler: &Arc<RocksDBEngine>,
    req: &SearchAgentRequest,
) -> Result<SearchAgentReply, MetaServiceError> {
    let storage = Mq9AgentStorage::new(rocksdb_engine_handler.clone());
    let agents = if req.tenant.is_empty() {
        storage.list()?
    } else {
        storage.list_by_tenant(&req.tenant)?
    };

    let agents: Vec<MQ9Agent> = agents
        .into_iter()
        .filter(|a| agent_matches_structured(a, &req.skills, &req.tags))
        .collect();
    let items = filter_and_paginate_agents(agents, &req.text, req.limit, req.offset);
    Ok(SearchAgentReply { items })
}

fn filter_and_paginate_agents(
    agents: Vec<MQ9Agent>,
    query: &str,
    limit: u32,
    offset: u32,
) -> Vec<AgentSearchItem> {
    let limit = if limit == 0 {
        DEFAULT_SEARCH_LIMIT
    } else {
        limit
    } as usize;
    agents
        .iter()
        .filter(|agent| agent_matches_query(agent, query))
        .skip(offset as usize)
        .take(limit)
        .map(agent_to_search_item)
        .collect()
}

fn agent_matches_query(agent: &MQ9Agent, query: &str) -> bool {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|token| token.to_lowercase())
        .collect();
    if tokens.is_empty() {
        return true;
    }
    let haystack = agent_search_text(agent);
    tokens.iter().all(|token| haystack.contains(token))
}

/// Structured AgentCard filter: every non-empty dimension must match.
/// `skills` matches any `skills[].id`, `tags` matches any `skills[].tags[]`
/// (both case-insensitive).
fn agent_matches_structured(agent: &MQ9Agent, skills: &[String], tags: &[String]) -> bool {
    if skills.is_empty() && tags.is_empty() {
        return true;
    }
    let card: serde_json::Value = match serde_json::from_str(&agent.agent_info) {
        Ok(card) => card,
        Err(_) => return false,
    };
    let card_skills = card
        .get("skills")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let skill_ids: Vec<String> = card_skills
        .iter()
        .filter_map(|s| s.get("id").and_then(|v| v.as_str()))
        .map(str::to_lowercase)
        .collect();
    let skill_tags: Vec<String> = card_skills
        .iter()
        .filter_map(|s| s.get("tags").and_then(|v| v.as_array()))
        .flatten()
        .filter_map(|t| t.as_str())
        .map(str::to_lowercase)
        .collect();
    let any_in = |wanted: &[String], have: &[String]| {
        wanted.iter().any(|w| have.contains(&w.to_lowercase()))
    };
    (skills.is_empty() || any_in(skills, &skill_ids))
        && (tags.is_empty() || any_in(tags, &skill_tags))
}

/// Lowercased text assembled from the agent name and every string value in
/// its AgentCard JSON (description, skills, tags, ...). JSON keys are not
/// included so field names cannot produce false matches.
fn agent_search_text(agent: &MQ9Agent) -> String {
    let mut parts = vec![agent.name.clone()];
    match serde_json::from_str::<serde_json::Value>(&agent.agent_info) {
        Ok(card) => collect_json_strings(&card, &mut parts),
        Err(_) => parts.push(agent.agent_info.clone()),
    }
    parts.join(" ").to_lowercase()
}

fn collect_json_strings(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(s) => out.push(s.clone()),
        serde_json::Value::Array(items) => {
            for item in items {
                collect_json_strings(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for v in map.values() {
                collect_json_strings(v, out);
            }
        }
        _ => {}
    }
}

fn agent_to_search_item(agent: &MQ9Agent) -> AgentSearchItem {
    AgentSearchItem {
        agent_id: format!("{}\x00{}", agent.tenant, agent.name),
        name: agent.name.clone(),
        description: agent_description(agent),
        agent_info: agent.agent_info.clone(),
    }
}

fn agent_description(agent: &MQ9Agent) -> String {
    serde_json::from_str::<serde_json::Value>(&agent.agent_info)
        .ok()
        .and_then(|card| {
            card.get("description")
                .and_then(|d| d.as_str())
                .map(str::to_string)
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(tenant: &str, name: &str, description: &str) -> MQ9Agent {
        let card = serde_json::json!({
            "name": name,
            "description": description,
            "skills": [{
                "id": "payment",
                "name": "Payment",
                "description": "Process payments and generate invoices",
                "tags": ["payment", "invoice"]
            }]
        });
        MQ9Agent {
            tenant: tenant.to_string(),
            name: name.to_string(),
            agent_info: card.to_string(),
            create_time: 0,
        }
    }

    #[test]
    fn agent_matches_query_empty_query_matches_everything() {
        let a = agent("t1", "agent.translator", "Translates text");
        assert!(agent_matches_query(&a, ""));
        assert!(agent_matches_query(&a, "   "));
    }

    #[test]
    fn agent_matches_query_is_case_insensitive() {
        let a = agent("t1", "PaymentAgent", "Payment processing");
        assert!(agent_matches_query(&a, "paymentagent"));
        assert!(agent_matches_query(&a, "PAYMENT"));
    }

    #[test]
    fn agent_matches_query_requires_all_tokens() {
        let a = agent("t1", "payment-agent", "Payment processing, invoices");
        assert!(agent_matches_query(&a, "payment invoice"));
        assert!(!agent_matches_query(&a, "payment quantum"));
    }

    #[test]
    fn agent_matches_query_searches_skill_fields() {
        let a = agent("t1", "agent.translator", "Translates text");
        assert!(agent_matches_query(&a, "payment invoice"));
    }

    #[test]
    fn agent_matches_query_ignores_json_keys() {
        let a = agent("t1", "agent.translator", "Translates text");
        assert!(!agent_matches_query(&a, "description"));
    }

    #[test]
    fn filter_and_paginate_applies_limit_and_offset() {
        let agents = vec![
            agent("t1", "a1", "alpha"),
            agent("t1", "a2", "alpha"),
            agent("t1", "a3", "alpha"),
        ];
        let items = filter_and_paginate_agents(agents.clone(), "alpha", 2, 1);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "a2");
        assert_eq!(items[1].name, "a3");

        // limit 0 falls back to the default limit (10)
        let items = filter_and_paginate_agents(agents, "alpha", 0, 0);
        assert_eq!(items.len(), 3);
    }

    #[test]
    fn agent_matches_structured_filters_by_skill_id_and_tag() {
        let a = agent("t", "pay", "billing agent");
        // Fixture skill: id "payment" — see agent() helper.
        assert!(agent_matches_structured(&a, &[], &[]));
        assert!(agent_matches_structured(&a, &["PAYMENT".to_string()], &[]));
        assert!(!agent_matches_structured(&a, &["search".to_string()], &[]));
        let card_tags: Vec<String> = serde_json::from_str::<serde_json::Value>(&a.agent_info)
            .unwrap()["skills"][0]["tags"]
            .as_array()
            .map(|t| {
                t.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(tag) = card_tags.first() {
            assert!(agent_matches_structured(&a, &[], std::slice::from_ref(tag)));
            assert!(agent_matches_structured(
                &a,
                &["payment".to_string()],
                std::slice::from_ref(tag)
            ));
        }
        assert!(!agent_matches_structured(
            &a,
            &[],
            &["no-such-tag".to_string()]
        ));
        let broken = MQ9Agent {
            agent_info: "not json".to_string(),
            ..a
        };
        assert!(!agent_matches_structured(
            &broken,
            &["payment".to_string()],
            &[]
        ));
    }

    #[test]
    fn agent_to_search_item_maps_fields() {
        let a = agent("tenant-a", "agent.translator", "Translates text");
        let item = agent_to_search_item(&a);
        assert_eq!(item.agent_id, "tenant-a\x00agent.translator");
        assert_eq!(item.name, "agent.translator");
        assert_eq!(item.description, "Translates text");
        assert_eq!(item.agent_info, a.agent_info);
    }

    #[test]
    fn agent_description_handles_invalid_json() {
        let a = MQ9Agent {
            tenant: "t1".to_string(),
            name: "a".to_string(),
            agent_info: "not json".to_string(),
            create_time: 0,
        };
        assert_eq!(agent_description(&a), "");
        assert!(agent_matches_query(&a, "not json"));
    }
}
