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

//! Delayed messages waiting on any node, whatever protocol set them up: MQTT `$delayed/`,
//! the mq9 `mq9-delay` header, and the NATS, Kafka and AMQP `delay` header.
//!
//! Each node keeps the messages its delay queue holds in the list's order, so the list asks every
//! node for its first `offset + limit` and how many it holds, and merges them. When a node cannot
//! answer (down, or still recovering), the list reads the shared index instead, as recovery does.

use crate::{
    state::HttpState,
    tool::{
        extractor::ValidatedJson,
        query::{
            apply_filters, apply_pagination, apply_sorting, build_query_params, OrderDirection,
            QueryOptions, Queryable, Sorting,
        },
        PageReplyData,
    },
};
use axum::extract::{Query, State};
use common_base::http_response::{error_response, success_response};
use delay_message::held::{cmp_as_text, HeldView};
use delay_message::manager::{DelayMessageManager, HOLDER_CALL_TIMEOUT};
use grpc_clients::broker::common::call::broker_list_held_delay_message;
use metadata_struct::delay_info::DelayMessageIndexInfo;
use protocol::broker::broker::{ListHeldDelayMessageReply, ListHeldDelayMessageRequest};
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, sync::Arc, time::Duration};
use tracing::debug;
use validator::Validate;

/// How long the list waits for the delay index, which lives on the storage nodes.
const DELAY_INDEX_READ_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Serialize, Deserialize, Debug, Default, Clone)]
pub struct DelayMessageListReq {
    pub limit: Option<u32>,
    pub page: Option<u32>,
    pub sort_field: Option<String>,
    pub sort_by: Option<String>,
    pub filter_field: Option<String>,
    pub filter_values: Option<Vec<String>>,
    pub exact_match: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DelayMessageListRow {
    pub id: String,
    pub tenant: String,
    pub protocol: String,
    /// The topic, subject, mailbox or queue the message will be delivered to.
    pub target: String,
    /// The Kafka partition the message will be delivered to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partition: Option<u32>,
    /// Seconds since the epoch.
    pub due_time: u64,
}

impl From<DelayMessageIndexInfo> for DelayMessageListRow {
    fn from(info: DelayMessageIndexInfo) -> Self {
        DelayMessageListRow {
            id: info.unique_id,
            tenant: info.tenant,
            // Entries saved before the index named its protocol came from MQTT or mq9.
            protocol: if info.protocol.is_empty() {
                "unknown".to_string()
            } else {
                info.protocol
            },
            target: info.target_topic_name,
            partition: info.partition,
            due_time: info.target_timestamp,
        }
    }
}

impl Queryable for DelayMessageListRow {
    fn get_field_str(&self, field: &str) -> Option<String> {
        match field {
            "id" => Some(self.id.clone()),
            "tenant" => Some(self.tenant.clone()),
            "protocol" => Some(self.protocol.clone()),
            "target" => Some(self.target.clone()),
            "partition" => self.partition.map(|p| p.to_string()),
            "due_time" => Some(self.due_time.to_string()),
            _ => None,
        }
    }
}

/// A listed message and its place in publish order, which breaks ties in the list's order.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct ListedRow {
    row: DelayMessageListRow,
    seq: u64,
}

impl From<DelayMessageIndexInfo> for ListedRow {
    fn from(info: DelayMessageIndexInfo) -> Self {
        let seq = info.seq;
        ListedRow {
            row: info.into(),
            seq,
        }
    }
}

impl Queryable for ListedRow {
    fn get_field_str(&self, field: &str) -> Option<String> {
        self.row.get_field_str(field)
    }
}

/// The list's order: the field asked for, as the other lists sort (its text, descending unless
/// `asc`), then due second, publish order and id.
fn list_order(a: &ListedRow, b: &ListedRow, options: &Option<QueryOptions>) -> Ordering {
    if let Some(sorting) = options.as_ref().and_then(|o| o.sorting.as_ref()) {
        let by_field = a
            .get_field_str(&sorting.order_by)
            .cmp(&b.get_field_str(&sorting.order_by));
        let by_field = if sorting.direction == OrderDirection::DESC {
            by_field.reverse()
        } else {
            by_field
        };
        if by_field != Ordering::Equal {
            return by_field;
        }
    }
    (a.row.due_time, a.seq, &a.row.id).cmp(&(b.row.due_time, b.seq, &b.row.id))
}

/// `list_order` for two messages read in place from this node's held set: the same fields, as
/// `DelayMessageListRow` gives them.
fn held_order(a: &HeldView, b: &HeldView, sorting: &Sorting) -> Ordering {
    fn protocol<'a>(m: &HeldView<'a>) -> &'a str {
        if m.protocol.is_empty() {
            "unknown"
        } else {
            m.protocol
        }
    }
    let by_field = match sorting.order_by.as_str() {
        "id" => a.id.cmp(b.id),
        "tenant" => a.tenant.cmp(b.tenant),
        "protocol" => protocol(a).cmp(protocol(b)),
        "target" => a.target.cmp(b.target),
        "partition" => match (a.partition, b.partition) {
            (Some(x), Some(y)) => cmp_as_text(x.into(), y.into()),
            (x, y) => x.is_some().cmp(&y.is_some()),
        },
        "due_time" => cmp_as_text(a.due, b.due),
        _ => Ordering::Equal,
    };
    let by_field = if sorting.direction == OrderDirection::DESC {
        by_field.reverse()
    } else {
        by_field
    };
    by_field.then_with(|| (a.due, a.seq, a.id).cmp(&(b.due, b.seq, b.id)))
}

/// Where the page asked for ends: `offset + limit`.
fn page_end(options: &Option<QueryOptions>) -> Option<usize> {
    options
        .as_ref()
        .and_then(|o| o.pagination.as_ref())
        .map(|p| (p.offset as usize).saturating_add(p.limit as usize))
}

/// This node's part of the list: the first of its messages in the list's order, up to the end
/// of the page, and how many the filter keeps. `None` while this node cannot tell.
fn held_part(
    manager: &DelayMessageManager,
    options: &Option<QueryOptions>,
) -> Option<(Vec<ListedRow>, usize)> {
    let end = page_end(options);
    let filtered = options.as_ref().is_some_and(|o| !o.filters.is_empty());
    if filtered {
        // A filter needs every message as a row. It never comes over HTTP: the query string
        // cannot carry `filter_values` (`tool/query.rs`).
        let (entries, _) = manager.list_held(None)?;
        let rows: Vec<ListedRow> = entries.into_iter().map(ListedRow::from).collect();
        let mut rows = apply_filters(rows, options);
        let total = rows.len();
        rows.sort_by(|a, b| list_order(a, b, options));
        if let Some(end) = end {
            rows.truncate(end);
        }
        return Some((rows, total));
    }
    // The held set is read in place: only the page's rows are copied. Held in due order, a page
    // by due time reads only its own rows.
    let (entries, total) = match options.as_ref().and_then(|o| o.sorting.as_ref()) {
        None => manager.list_held(end)?,
        Some(sorting) if sorting.order_by == "due_time" => {
            manager.list_held_by_due(end, sorting.direction == OrderDirection::DESC)?
        }
        Some(sorting) => manager.list_held_by(end, |a, b| held_order(a, b, sorting))?,
    };
    Some((entries.into_iter().map(ListedRow::from).collect(), total))
}

/// Answers another node's `ListHeldDelayMessage`: this node's part of the list for the query it
/// sends (`DelayMessageListReq` as JSON).
pub fn held_part_reply(
    manager: &DelayMessageManager,
    query: &str,
) -> Result<ListHeldDelayMessageReply, String> {
    let params: DelayMessageListReq =
        serde_json::from_str(query).map_err(|e| format!("invalid list query: {e}"))?;
    let options = query_options(params);
    let Some((rows, total)) = held_part(manager, &options) else {
        return Ok(ListHeldDelayMessageReply {
            complete: false,
            total: 0,
            entries: Vec::new(),
        });
    };
    Ok(ListHeldDelayMessageReply {
        complete: true,
        total: total as u64,
        entries: serde_json::to_vec(&rows).map_err(|e| e.to_string())?,
    })
}

fn query_options(params: DelayMessageListReq) -> Option<QueryOptions> {
    build_query_params(
        params.page,
        params.limit,
        params.sort_field,
        params.sort_by,
        params.filter_field,
        params.filter_values,
        params.exact_match,
    )
}

/// The page from every node's part. `None` when a node cannot give its part.
async fn list_from_holders(
    state: &Arc<HttpState>,
    params: &DelayMessageListReq,
    options: &Option<QueryOptions>,
) -> Option<(Vec<DelayMessageListRow>, usize)> {
    let manager = &state.delay_message_manager;
    let (mut rows, mut total) = held_part(manager, options)?;

    let query = serde_json::to_string(params).ok()?;
    let others: Vec<(u64, String)> = state
        .broker_cache
        .node_lists
        .iter()
        .filter(|node| *node.key() != manager.broker_id)
        .map(|node| (*node.key(), node.value().grpc_addr.clone()))
        .collect();
    let calls: Vec<_> = others
        .into_iter()
        .map(|(node_id, addr)| {
            let client_pool = state.client_pool.clone();
            let request = ListHeldDelayMessageRequest {
                query: query.clone(),
            };
            let call = tokio::spawn(async move {
                tokio::time::timeout(
                    HOLDER_CALL_TIMEOUT,
                    broker_list_held_delay_message(&client_pool, &[addr.as_str()], request),
                )
                .await
            });
            (node_id, call)
        })
        .collect();
    for (node_id, call) in calls {
        let reply = match call.await {
            Ok(Ok(Ok(reply))) if reply.complete => reply,
            Ok(Ok(Ok(_))) => {
                debug!(
                    "Node {node_id} is still recovering its delay messages: listing from the index"
                );
                return None;
            }
            other => {
                debug!(
                    "Node {node_id} gave no delay message list ({other:?}): listing from the index"
                );
                return None;
            }
        };
        let part: Vec<ListedRow> = serde_json::from_slice(&reply.entries).ok()?;
        rows.extend(part);
        total += reply.total as usize;
    }

    rows.sort_by(|a, b| list_order(a, b, options));
    let offset = options
        .as_ref()
        .and_then(|o| o.pagination.as_ref())
        .map_or(0, |p| p.offset as usize);
    let page = rows.into_iter().skip(offset);
    let page: Vec<DelayMessageListRow> = match options.as_ref().and_then(|o| o.pagination.as_ref())
    {
        Some(p) => page.take(p.limit as usize).map(|r| r.row).collect(),
        None => page.map(|r| r.row).collect(),
    };
    Some((page, total))
}

/// The page from the shared index: complete whichever node is down, at the cost of reading every
/// entry.
async fn list_from_index(
    state: &Arc<HttpState>,
    options: &Option<QueryOptions>,
) -> Result<(Vec<DelayMessageListRow>, usize), String> {
    let entries = match tokio::time::timeout(
        DELAY_INDEX_READ_TIMEOUT,
        state.delay_message_manager.list_waiting(),
    )
    .await
    {
        Ok(Ok(entries)) => entries,
        Ok(Err(e)) => return Err(e.to_string()),
        Err(_) => {
            return Err(format!(
                "Timed out after {}s reading the delay message index",
                DELAY_INDEX_READ_TIMEOUT.as_secs()
            ))
        }
    };

    let rows: Vec<DelayMessageListRow> = entries.into_iter().map(Into::into).collect();
    let filtered = apply_filters(rows, options);
    let sorted = apply_sorting(filtered, options);
    Ok(apply_pagination(sorted, options))
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Validate)]
pub struct DelayMessageCancelReq {
    #[validate(length(min = 1, max = 256, message = "id length must be between 1-256"))]
    pub id: String,
}

pub async fn delay_message_list(
    State(state): State<Arc<HttpState>>,
    Query(params): Query<DelayMessageListReq>,
) -> String {
    let options = query_options(params.clone());
    let page = match list_from_holders(&state, &params, &options).await {
        Some(page) => page,
        None => match list_from_index(&state, &options).await {
            Ok(page) => page,
            Err(e) => return error_response(e),
        },
    };
    success_response(PageReplyData {
        data: page.0,
        total_count: page.1,
    })
}

pub async fn delay_message_cancel(
    State(state): State<Arc<HttpState>>,
    ValidatedJson(params): ValidatedJson<DelayMessageCancelReq>,
) -> String {
    match state
        .delay_message_manager
        .cancel_on_holder(&params.id)
        .await
    {
        Ok(true) => success_response("success"),
        Ok(false) => error_response(format!(
            "Delay message {} is not waiting: it was never issued, or it has already been delivered or cancelled",
            params.id
        )),
        Err(e) => error_response(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(id: &str, protocol: &str, target: &str, due: u64, seq: u64) -> ListedRow {
        DelayMessageIndexInfo {
            unique_id: id.to_string(),
            tenant: "default".to_string(),
            target_topic_name: target.to_string(),
            target_timestamp: due,
            protocol: protocol.to_string(),
            seq,
            ..Default::default()
        }
        .into()
    }

    fn ids(rows: &[ListedRow]) -> Vec<String> {
        rows.iter().map(|r| r.row.id.clone()).collect()
    }

    #[test]
    fn merged_parts_sort_as_the_index_list_does() {
        // The index list: due second, publish order, id; then the other lists' stable sort.
        let mut index_order = vec![
            listed("c", "kafka", "t1", 10, 1),
            listed("a", "nats", "t2", 10, 2),
            listed("b", "kafka", "t1", 20, 3),
            listed("d", "amqp", "t3", 5, 4),
            listed("e", "nats", "t1", 10, 2),
        ];
        index_order.sort_by(|a, b| list_order(a, b, &None));
        assert_eq!(ids(&index_order), ["d", "c", "a", "e", "b"]);

        for (field, direction) in [
            ("protocol", Some("asc")),
            ("protocol", None),
            ("target", Some("asc")),
            ("target", Some("desc")),
            ("due_time", None),
            ("id", Some("asc")),
            ("tenant", None),
        ] {
            let options = build_query_params(
                None,
                None,
                Some(field.to_string()),
                direction.map(String::from),
                None,
                None,
                None,
            );
            let rows: Vec<DelayMessageListRow> =
                index_order.iter().map(|r| r.row.clone()).collect();
            let expected: Vec<String> = apply_sorting(rows, &options)
                .into_iter()
                .map(|r| r.id)
                .collect();
            // Parts from several nodes arrive in any order.
            let mut merged = index_order.clone();
            merged.reverse();
            merged.sort_by(|a, b| list_order(a, b, &options));
            assert_eq!(ids(&merged), expected, "{field} {direction:?}");
        }
    }

    #[test]
    fn held_order_sorts_as_list_order() {
        let infos: Vec<DelayMessageIndexInfo> = [
            ("c", "default", "kafka", "t1", Some(10), 1_800_000_010, 1),
            ("a", "default", "nats", "t2", None, 1_800_000_010, 2),
            ("b", "other", "kafka", "t1", Some(9), 1_800_000_020, 3),
            ("d", "default", "", "t3", None, 1_800_000_005, 4),
            ("e", "default", "amqp", "t1", Some(2), 1_800_000_010, 2),
            ("f", "other", "kafka", "T1", Some(9), 999_999_999, 5),
        ]
        .into_iter()
        .map(
            |(id, tenant, protocol, target, partition, due, seq)| DelayMessageIndexInfo {
                unique_id: id.to_string(),
                tenant: tenant.to_string(),
                target_topic_name: target.to_string(),
                target_timestamp: due,
                protocol: protocol.to_string(),
                partition,
                seq,
                ..Default::default()
            },
        )
        .collect();
        fn view(m: &DelayMessageIndexInfo) -> (String, HeldView<'_>) {
            let view = HeldView {
                id: &m.unique_id,
                tenant: &m.tenant,
                protocol: &m.protocol,
                target: &m.target_topic_name,
                partition: m.partition,
                due: m.target_timestamp,
                seq: m.seq,
            };
            (m.unique_id.clone(), view)
        }
        for field in [
            "id",
            "tenant",
            "protocol",
            "target",
            "partition",
            "due_time",
            "nothing",
        ] {
            for direction in [Some("asc"), Some("desc"), None] {
                let options = build_query_params(
                    None,
                    None,
                    Some(field.to_string()),
                    direction.map(String::from),
                    None,
                    None,
                    None,
                );
                let sorting = options.as_ref().unwrap().sorting.as_ref().unwrap();
                let mut rows: Vec<ListedRow> = infos.iter().cloned().map(Into::into).collect();
                rows.sort_by(|a, b| list_order(a, b, &options));
                let mut views: Vec<(String, HeldView)> = infos.iter().map(view).collect();
                views.sort_by(|a, b| held_order(&a.1, &b.1, sorting));
                let views: Vec<String> = views.into_iter().map(|(id, _)| id).collect();
                assert_eq!(views, ids(&rows), "{field} {direction:?}");
            }
        }
    }

    #[test]
    fn a_page_ends_at_offset_plus_limit() {
        let options = build_query_params(Some(3), Some(20), None, None, None, None, None);
        assert_eq!(page_end(&options), Some(60));
        let options = build_query_params(None, None, None, None, None, None, None);
        assert_eq!(page_end(&options), Some(10));
    }

    #[test]
    fn list_row_names_the_fields_and_reads_them_for_sorting() {
        let row: DelayMessageListRow = DelayMessageIndexInfo {
            unique_id: "id-1".to_string(),
            tenant: "default".to_string(),
            target_topic_name: "orders".to_string(),
            target_timestamp: 1_800_000_000,
            protocol: "kafka".to_string(),
            partition: Some(2),
            ..Default::default()
        }
        .into();
        let json = serde_json::to_value(&row).unwrap();
        assert_eq!(json["id"], "id-1");
        assert_eq!(json["tenant"], "default");
        assert_eq!(json["protocol"], "kafka");
        assert_eq!(json["target"], "orders");
        assert_eq!(json["partition"], 2);
        assert_eq!(json["due_time"], 1_800_000_000u64);
        assert_eq!(row.get_field_str("due_time").as_deref(), Some("1800000000"));

        let mqtt: DelayMessageListRow = DelayMessageIndexInfo {
            unique_id: "id-2".to_string(),
            target_topic_name: "/x/y".to_string(),
            protocol: "mqtt".to_string(),
            ..Default::default()
        }
        .into();
        assert!(serde_json::to_value(&mqtt)
            .unwrap()
            .get("partition")
            .is_none());
    }
}
