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

use crate::delay::{
    delete_delay_entries, delete_delay_index_info, delete_delay_message, read_delay_index_info,
    read_delay_messages, save_delay_index_info,
};
use crate::manager::{
    delivery_target, is_ordered_protocol, DelayMessageManager, ShardCmd, DELAY_MESSAGE_SAVE_MS,
};
use broker_core::inner_topic::DELAY_QUEUE_MESSAGE_TOPIC;
use common_base::error::common::CommonError;
use common_base::task::{TaskKind, TaskSupervisor};
use common_base::tools::now_second;
use common_metrics::mqtt::delay::{
    record_delay_msg_deliver, record_delay_msg_deliver_duration, record_delay_msg_deliver_fail,
    record_delay_msg_retry, record_delay_msg_retry_count,
};
use futures::{FutureExt, StreamExt};
use metadata_struct::adapter::adapter_record::{AdapterWriteRecord, RecordHeader};
use metadata_struct::delay_info::DelayMessageIndexInfo;
use metadata_struct::storage::record::StorageRecord;
use metadata_struct::tenant::DEFAULT_TENANT;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;
use storage_adapter::driver::StorageDriverManager;
use tokio::sync::{broadcast, mpsc};
use tokio::{select, sync::broadcast as bc};
use tokio_util::time::{delay_queue::Key, DelayQueue};
use tracing::{debug, error, info, warn};

pub(crate) fn spawn_delay_message_pop_threads(
    delay_message_manager: &Arc<DelayMessageManager>,
    task_supervisor: &Arc<TaskSupervisor>,
    delay_queue_num: u32,
) {
    info!("Starting delay message pop threads ({})", delay_queue_num);

    for shard_no in 0..delay_queue_num {
        let manager = delay_message_manager.clone();

        // Create command channel for this shard.
        let (tx, rx) = mpsc::unbounded_channel::<ShardCmd>();
        delay_message_manager.register_shard_cmd_tx(shard_no, tx);

        let (stop_send, _) = broadcast::channel(2);
        delay_message_manager.add_delay_queue_pop_thread(shard_no, stop_send.clone());

        task_supervisor.spawn(
            format!("{}_{}", TaskKind::DelayMessagePop, shard_no),
            async move {
                run_shard_loop(shard_no, rx, stop_send, manager).await;
            },
        );
    }
}

/// Per-shard event loop.
/// Owns the DelayQueue exclusively — no Mutex needed.
/// Uses select! to react to either:
///   - a command from the manager (Insert)
///   - a message expiring in the DelayQueue
async fn run_shard_loop(
    shard_no: u32,
    mut rx: mpsc::UnboundedReceiver<ShardCmd>,
    stop_send: bc::Sender<bool>,
    manager: Arc<DelayMessageManager>,
) {
    let mut delay_queue: DelayQueue<DelayMessageIndexInfo> = DelayQueue::new();
    // The ordered entries the queue holds, with their keys (`take_due_with`).
    let mut ordered: OrderedKeys = BTreeMap::new();
    let mut stop_recv = stop_send.subscribe();
    // Ordered messages that fell due while recovery ran: delivered, sorted with the recovered
    // ones, when recovery ends.
    let mut released = manager.is_recovered();
    let mut held: Vec<DelayMessageIndexInfo> = Vec::new();

    loop {
        select! {
            // Stop signal
            val = stop_recv.recv() => {
                match val {
                    Ok(flag) if flag => {
                        info!("Delay message pop thread stopped for shard {}", shard_no);
                        break;
                    }
                    Err(_) => {
                        warn!("Broadcast channel closed, stopping pop thread for shard {}", shard_no);
                        break;
                    }
                    _ => {}
                }
            }

            // Command from manager (Insert / Delete)
            cmd = rx.recv() => {
                match cmd {
                    Some(ShardCmd::Insert(delay_info, target_instant, key_tx)) => {
                        let key = insert_entry(&mut delay_queue, &mut ordered, delay_info, target_instant);
                        let _ = key_tx.send(key);
                    }
                    Some(ShardCmd::InsertBatch(entries, keys_tx)) => {
                        let keys = entries
                            .into_iter()
                            .map(|(delay_info, target_instant)| {
                                insert_entry(&mut delay_queue, &mut ordered, delay_info, target_instant)
                            })
                            .collect();
                        let _ = keys_tx.send(keys);
                    }
                    Some(ShardCmd::Delete(unique_id, key, done_tx)) => {
                        // The entry may have popped since its key was taken, and the key may
                        // name another message by now: remove only this message.
                        if let Some(removed) = delay_queue.try_remove(&key) {
                            let deadline = removed.deadline();
                            let removed = removed.into_inner();
                            if let Some(slot) = ordered_slot(&removed) {
                                ordered.remove(&slot);
                            }
                            if removed.unique_id != unique_id {
                                let other_id = removed.unique_id.clone();
                                let new_key = insert_entry(&mut delay_queue, &mut ordered, removed, deadline);
                                manager.set_message_key(&other_id, shard_no, new_key);
                            }
                        }
                        let _ = done_tx.send(());
                    }
                    Some(ShardCmd::Release) => {
                        // Entries recovery queued just before may not have popped yet: they
                        // are sorted with the held ones.
                        released = true;
                        let due = drain_due(&mut delay_queue, Vec::new());
                        let due = take_due_with(&manager, shard_no, &mut delay_queue, &mut ordered, due);
                        sort_due(&manager, shard_no, &mut delay_queue, &mut ordered, due, &mut held);
                        // All of them fall due now, together: publish order alone.
                        dispatch_ordered(&manager, std::mem::take(&mut held), true);
                    }
                    None => {
                        // Channel closed — manager dropped, exit.
                        break;
                    }
                }
            }

            // Expired message
            Some(expired) = delay_queue.next() => {
                // Every other entry already due pops with it, and every ordered entry due no
                // later: messages due together are delivered together, in publish order.
                let due = drain_due(&mut delay_queue, vec![expired.into_inner()]);
                let due = take_due_with(&manager, shard_no, &mut delay_queue, &mut ordered, due);
                sort_due(&manager, shard_no, &mut delay_queue, &mut ordered, due, &mut held);
                if released {
                    dispatch_ordered(&manager, std::mem::take(&mut held), false);
                }
            }
        }
    }
}

/// A shard's ordered entries (NATS, Kafka, AMQP) by due second, publish order and id, with
/// their keys in the shard's queue.
type OrderedKeys = BTreeMap<(u64, u64, String), Key>;

/// Where an ordered entry sits in `OrderedKeys`; `None` for MQTT and mq9.
fn ordered_slot(delay_info: &DelayMessageIndexInfo) -> Option<(u64, u64, String)> {
    is_ordered_protocol(&delay_info.protocol).then(|| {
        (
            delay_info.target_timestamp,
            delay_info.seq,
            delay_info.unique_id.clone(),
        )
    })
}

/// Queues an entry, and notes an ordered one in `ordered`.
fn insert_entry(
    delay_queue: &mut DelayQueue<DelayMessageIndexInfo>,
    ordered: &mut OrderedKeys,
    delay_info: DelayMessageIndexInfo,
    deadline: tokio::time::Instant,
) -> Key {
    let slot = ordered_slot(&delay_info);
    let key = delay_queue.insert_at(delay_info, deadline);
    if let Some(slot) = slot {
        ordered.insert(slot, key);
    }
    key
}

/// Takes the popped entries out of `ordered` and adds every ordered entry still queued whose due
/// second is no later than the latest of the popped ordered ones that are due. The queue can
/// yield entries due at the same second in separate polls (its timer lags under load), and the
/// messages of one poll are delivered after those of the poll before: entries due together
/// must leave the queue together to keep their publish order.
fn take_due_with(
    manager: &Arc<DelayMessageManager>,
    shard_no: u32,
    delay_queue: &mut DelayQueue<DelayMessageIndexInfo>,
    ordered: &mut OrderedKeys,
    due: Vec<DelayMessageIndexInfo>,
) -> Vec<DelayMessageIndexInfo> {
    let (due, rekeyed) = take_due_together(delay_queue, ordered, due, now_second());
    for (unique_id, key) in rekeyed {
        manager.set_message_key(&unique_id, shard_no, key);
    }
    due
}

/// `take_due_with` without the manager: also returns the entries put back under a new key.
fn take_due_together(
    delay_queue: &mut DelayQueue<DelayMessageIndexInfo>,
    ordered: &mut OrderedKeys,
    mut due: Vec<DelayMessageIndexInfo>,
    now: u64,
) -> (Vec<DelayMessageIndexInfo>, Vec<(String, Key)>) {
    let mut latest = None;
    for delay_message in &due {
        if let Some(slot) = ordered_slot(delay_message) {
            ordered.remove(&slot);
            if delay_message.target_timestamp <= now.saturating_add(1) {
                latest = latest.max(Some(delay_message.target_timestamp));
            }
        }
    }
    let mut rekeyed = Vec::new();
    let Some(latest) = latest else {
        return (due, rekeyed);
    };
    let later = ordered.split_off(&(latest.saturating_add(1), 0, String::new()));
    let together = std::mem::replace(ordered, later);
    for ((_, _, unique_id), key) in together {
        let Some(entry) = delay_queue.try_remove(&key) else {
            continue;
        };
        if entry.get_ref().unique_id == unique_id {
            due.push(entry.into_inner());
        } else {
            // Not the entry noted: put it back as it was.
            let deadline = entry.deadline();
            let other = entry.into_inner();
            let other_id = other.unique_id.clone();
            let new_key = insert_entry(delay_queue, ordered, other, deadline);
            rekeyed.push((other_id, new_key));
        }
    }
    (due, rekeyed)
}

/// Adds to `due` every entry of the queue whose deadline has passed, without waiting.
fn drain_due(
    delay_queue: &mut DelayQueue<DelayMessageIndexInfo>,
    mut due: Vec<DelayMessageIndexInfo>,
) -> Vec<DelayMessageIndexInfo> {
    while let Some(Some(more)) = delay_queue.next().now_or_never() {
        due.push(more.into_inner());
    }
    due
}

/// Sorts popped entries: one queued at the horizon (`MAX_QUEUE_WAIT`) and not due yet goes back
/// in the queue; an MQTT or mq9 message is delivered on its own task; an ordered one joins
/// `held`, for `dispatch_ordered`.
fn sort_due(
    manager: &Arc<DelayMessageManager>,
    shard_no: u32,
    delay_queue: &mut DelayQueue<DelayMessageIndexInfo>,
    ordered: &mut OrderedKeys,
    due: Vec<DelayMessageIndexInfo>,
    held: &mut Vec<DelayMessageIndexInfo>,
) {
    let now = now_second();
    for delay_message in due {
        if delay_message.target_timestamp > now.saturating_add(1) {
            let deadline = manager.deadline_for(&delay_message);
            let unique_id = delay_message.unique_id.clone();
            let key = insert_entry(delay_queue, ordered, delay_message, deadline);
            manager.set_message_key(&unique_id, shard_no, key);
            continue;
        }
        manager.remove_message_key(&delay_message.unique_id);
        if is_ordered_protocol(&delay_message.protocol) {
            held.push(delay_message);
        } else {
            tokio::spawn(process_expired_delay_message(
                manager.clone(),
                delay_message,
            ));
        }
    }
}

/// Starts the delivery of ordered messages that are due: sorted by due second and publish
/// order (`all_due_now`: by publish order alone, for the messages held while recovery ran,
/// which all fall due together when it ends), each target's messages one after another and
/// after the target's previous run, different targets side by side. Each message keeps its own
/// failure handling.
pub(crate) fn dispatch_ordered(
    manager: &Arc<DelayMessageManager>,
    mut due: Vec<DelayMessageIndexInfo>,
    all_due_now: bool,
) {
    if due.is_empty() {
        return;
    }
    if all_due_now {
        due.sort_by_key(|m| m.seq);
    } else {
        due.sort_by_key(|m| (m.target_timestamp, m.seq));
    }

    let mut runs: Vec<(String, Vec<DelayMessageIndexInfo>)> = Vec::new();
    let mut run_of_target: HashMap<String, usize> = HashMap::new();
    for delay_message in due {
        let target = delivery_target(&delay_message);
        match run_of_target.get(&target) {
            Some(&i) => runs[i].1.push(delay_message),
            None => {
                run_of_target.insert(target.clone(), runs.len());
                runs.push((target, vec![delay_message]));
            }
        }
    }

    for (target, messages) in runs {
        let (run, previous) = manager.begin_delivery(&target);
        let manager = manager.clone();
        tokio::spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            deliver_ordered_run(&manager, messages).await;
            manager.end_delivery(&target, run);
        });
    }
}

/// The most ordered messages to one target delivered by one append.
const ORDERED_BATCH: usize = 500;

/// Delivers one target's due messages in order, a batch at a time. A message its batch could
/// not deliver gets the handling of any other message (`process_expired_delay_message`):
/// delivered on its own, or retried later, or dropped.
async fn deliver_ordered_run(
    manager: &Arc<DelayMessageManager>,
    messages: Vec<DelayMessageIndexInfo>,
) {
    for batch in messages.chunks(ORDERED_BATCH) {
        let undelivered = if batch.len() == 1 {
            batch.to_vec()
        } else {
            deliver_ordered_batch(manager, batch).await
        };
        for delay_message in undelivered {
            process_expired_delay_message(manager.clone(), delay_message).await;
        }
    }
}

/// Delivers messages bound for one target with one read of their stored copies, one append
/// and one delete. Returns the messages it did not deliver.
async fn deliver_ordered_batch(
    manager: &Arc<DelayMessageManager>,
    batch: &[DelayMessageIndexInfo],
) -> Vec<DelayMessageIndexInfo> {
    let storage = &manager.storage_driver_manager;
    let start = Instant::now();
    let ids: Vec<&str> = batch.iter().map(|m| m.unique_id.as_str()).collect();
    let mut stored = match read_delay_messages(storage, &ids).await {
        Ok(stored) => stored,
        Err(e) => {
            warn!(
                "Reading {} delay messages for {} failed, delivering them one by one: {}",
                batch.len(),
                batch[0].target_topic_name,
                e
            );
            return batch.to_vec();
        }
    };

    // A message with no stored copy (cancelled, most likely) is left to the single path.
    let trigger_time = now_second();
    let mut undelivered = Vec::new();
    let mut ready: Vec<&DelayMessageIndexInfo> = Vec::with_capacity(batch.len());
    let mut records = Vec::with_capacity(batch.len());
    for delay_message in batch {
        match stored.remove(delay_message.unique_id.as_bytes()) {
            Some(copies) if copies.len() == 1 => {
                records.push(build_new_record(delay_message, &copies[0], trigger_time));
                ready.push(delay_message);
            }
            _ => undelivered.push(delay_message.clone()),
        }
    }
    let Some(&first) = ready.first() else {
        return undelivered;
    };

    let written = match first.partition {
        Some(partition) => {
            storage
                .write_to_partition(
                    &first.tenant,
                    &first.target_topic_name,
                    partition,
                    &records,
                    1,
                )
                .await
        }
        None => {
            storage
                .write(&first.tenant, &first.target_topic_name, &records, 1)
                .await
        }
    };
    let rows = match written {
        Ok(rows) => rows,
        Err(e) => {
            warn!(
                "Delivering {} delay messages to {} failed, delivering them one by one: {}",
                ready.len(),
                first.target_topic_name,
                e
            );
            undelivered.extend(ready.into_iter().cloned());
            return undelivered;
        }
    };

    let mut delivered: Vec<&str> = Vec::with_capacity(ready.len());
    for (i, delay_message) in ready.into_iter().enumerate() {
        match rows.get(i) {
            Some(row) if !row.is_error() => delivered.push(&delay_message.unique_id),
            _ => undelivered.push(delay_message.clone()),
        }
    }
    if delivered.is_empty() {
        return undelivered;
    }
    for unique_id in &delivered {
        manager.held.release(unique_id);
    }
    let duration_ms = start.elapsed().as_secs_f64() * 1000.0;
    for _ in &delivered {
        record_delay_msg_deliver();
        record_delay_msg_deliver_duration(duration_ms / delivered.len() as f64);
    }
    info!(
        "Delay messages delivered: count={}, target_topic={}, duration_ms={:.2}",
        delivered.len(),
        first.target_topic_name,
        duration_ms
    );

    // Delivered: a failed delete is not retried, as a retry would deliver again.
    if let Err(e) = delete_delay_entries(storage, &delivered).await {
        error!(
            "Deleting {} delivered delay messages failed: {}",
            delivered.len(),
            e
        );
    }
    undelivered
}

/// Delivers an expired message and applies the configured retry policy on failure.
/// This is shared by normal queue expiry and startup recovery of already-expired records.
pub(crate) async fn process_expired_delay_message(
    manager: Arc<DelayMessageManager>,
    delay_message: DelayMessageIndexInfo,
) {
    let storage = manager.storage_driver_manager.clone();
    let config = &manager.delay_message_config;
    if let Err(e) = delay_message_process(&storage, &delay_message, now_second()).await {
        // A message cancelled while it waited (on this node or another) has no index entry any
        // more: it is dropped, not retried.
        if let Ok(None) = read_delay_index_info(&storage, &delay_message.unique_id).await {
            debug!(
                "Delay message was cancelled before delivery: unique_id={}, target={}",
                delay_message.unique_id, delay_message.target_topic_name
            );
            manager.held.release(&delay_message.unique_id);
            let _ = delete_delay_message(&storage, &delay_message.unique_id).await;
            return;
        }
        if delay_message.retry_count < config.max_retries {
            let mut retry = delay_message;
            retry.retry_count += 1;
            let backoff_secs =
                config.initial_retry_delay_sec * 2_u64.pow(retry.retry_count.saturating_sub(1));
            record_delay_msg_retry(false);
            record_delay_msg_retry_count(retry.retry_count);
            warn!(
                "Delay message delivery failed (attempt {}/{}), retrying in {}s: unique_id={}, target={}, error={}",
                retry.retry_count, config.max_retries, backoff_secs,
                retry.unique_id, retry.target_topic_name, e
            );
            if let Err(persist_error) = save_delay_index_info(&storage, &retry, 1).await {
                error!(
                    "Failed to persist delay message retry count; retry not scheduled: unique_id={}, retry_count={}, error={}",
                    retry.unique_id, retry.retry_count, persist_error
                );
                return;
            }
            manager
                .reenqueue_for_retry(retry, Duration::from_secs(backoff_secs))
                .await;
        } else {
            record_delay_msg_retry(false);
            record_delay_msg_retry_count(delay_message.retry_count);
            error!(
                "Delay message delivery failed after {} attempts, dropping: unique_id={}, target={}, error={}",
                delay_message.retry_count, delay_message.unique_id,
                delay_message.target_topic_name, e
            );
            manager.held.release(&delay_message.unique_id);
            let _ = delete_delay_index_info(&storage, &delay_message).await;
            let _ = delete_delay_message(&storage, &delay_message.unique_id).await;
        }
    } else {
        manager.held.release(&delay_message.unique_id);
        if delay_message.retry_count > 0 {
            record_delay_msg_retry(true);
        }
    }
}

pub async fn delay_message_process(
    storage_driver_manager: &Arc<StorageDriverManager>,
    delay_info: &DelayMessageIndexInfo,
    trigger_time: u64,
) -> Result<(), CommonError> {
    let start = Instant::now();

    // Only delete the stored index + message after a *successful* delivery. A transient
    // failure (target shard leader unreachable, metadata not yet synced) must NOT drop the
    // message — the caller re-enqueues it for retry. Deleting on failure here permanently
    // loses the message.
    let offset =
        match send_delay_message_to_shard(storage_driver_manager, delay_info, trigger_time).await {
            Ok(offset) => offset,
            Err(e) => {
                record_delay_msg_deliver_fail();
                return Err(e);
            }
        };

    let duration_ms = start.elapsed().as_secs_f64() * 1000.0;
    record_delay_msg_deliver();
    record_delay_msg_deliver_duration(duration_ms);
    info!(
        "Delay message processed successfully. unique_id={}, target_topic={}, offset={}, duration_ms={:.2}",
        delay_info.unique_id, delay_info.target_topic_name, offset, duration_ms
    );

    delete_delay_index_info(storage_driver_manager, delay_info).await?;
    delete_delay_message(storage_driver_manager, &delay_info.unique_id).await?;

    Ok(())
}

async fn send_delay_message_to_shard(
    storage_driver_manager: &Arc<StorageDriverManager>,
    delay_message: &DelayMessageIndexInfo,
    trigger_time: u64,
) -> Result<u64, CommonError> {
    // read data
    let results = storage_driver_manager
        .read_by_keys(
            DEFAULT_TENANT,
            DELAY_QUEUE_MESSAGE_TOPIC,
            &[delay_message.unique_id.as_bytes()],
        )
        .await?
        .remove(delay_message.unique_id.as_bytes())
        .unwrap_or_default();

    if results.is_empty() {
        return Err(CommonError::CommonError(format!(
            "Delay message not found: unique_id={}, offset={}",
            delay_message.unique_id, delay_message.offset
        )));
    }

    if results.len() > 1 {
        return Err(CommonError::CommonError(format!(
            "Multiple delay messages found for unique_id={}, expected 1 but found {}",
            delay_message.unique_id,
            results.len()
        )));
    }

    let record = if let Some(record) = results.first() {
        record
    } else {
        return Err(CommonError::CommonError(format!(
            "Failed to retrieve delay message record for unique_id={}",
            delay_message.unique_id
        )));
    };

    let send_record = build_new_record(delay_message, record, trigger_time);

    // send to target topic under the original tenant, to its partition when one was named
    let resp = match delay_message.partition {
        Some(partition) => {
            storage_driver_manager
                .write_to_partition(
                    &delay_message.tenant,
                    &delay_message.target_topic_name,
                    partition,
                    &[send_record],
                    1,
                )
                .await?
        }
        None => {
            storage_driver_manager
                .write(
                    &delay_message.tenant,
                    &delay_message.target_topic_name,
                    &[send_record],
                    1,
                )
                .await?
        }
    };

    let write_resp = if let Some(data) = resp.first() {
        data
    } else {
        return Err(CommonError::CommonError(format!(
            "Write response is empty when sending delay message to topic '{}'",
            delay_message.target_topic_name
        )));
    };

    if write_resp.is_error() {
        return Err(CommonError::CommonError(write_resp.error_info()));
    }
    debug!(
        "Expired delay message sent successfully: delay queue -> {} (offset: {})",
        delay_message.target_topic_name, delay_message.offset
    );
    Ok(write_resp.offset)
}

fn build_new_record(
    delay_message: &DelayMessageIndexInfo,
    record: &StorageRecord,
    trigger_time: u64,
) -> AdapterWriteRecord {
    if is_ordered_protocol(&delay_message.protocol) {
        // Delivered as it was published: its own key and headers, nothing added.
        let mut send_record =
            AdapterWriteRecord::new(delay_message.target_topic_name.clone(), record.data.clone())
                .with_protocol_data(record.protocol_data.clone());
        if let Some(header) = record.metadata.header.clone() {
            if !header.is_empty() {
                send_record = send_record.with_header(
                    header
                        .into_iter()
                        .map(|raw| RecordHeader {
                            name: raw.name,
                            value: raw.value,
                        })
                        .collect(),
                );
            }
        }
        if let Some(key) = delay_message.key.clone() {
            send_record = send_record.with_key(key);
        }
        if let Some(tags) = record.metadata.tags.clone() {
            send_record = send_record.with_tags(tags);
        }
        return send_record;
    }

    let trigger_header = RecordHeader {
        name: DELAY_MESSAGE_SAVE_MS.to_string(),
        value: trigger_time.to_string(),
    };

    let mut send_record =
        AdapterWriteRecord::new(delay_message.target_topic_name.clone(), record.data.clone())
            .with_protocol_data(record.protocol_data.clone());

    // header
    let header = if let Some(header) = record.metadata.header.clone() {
        let mut new_header = Vec::new();
        for raw in header {
            new_header.push(RecordHeader {
                name: raw.name,
                value: raw.value,
            });
        }
        new_header.push(trigger_header);
        new_header
    } else {
        vec![trigger_header]
    };
    send_record = send_record.with_header(header);

    // key
    if let Some(key) = record.metadata.key.clone() {
        send_record = send_record.with_key(key);
    }

    // tags
    if let Some(tags) = record.metadata.tags.clone() {
        send_record = send_record.with_tags(tags);
    }

    send_record
}

#[cfg(test)]
mod test {
    use super::*;
    use broker_core::inner_topic::{DELAY_QUEUE_INDEX_TOPIC, DELAY_QUEUE_MESSAGE_TOPIC};
    use bytes::Bytes;
    use common_config::config::DelayMessageConfig;
    use common_config::default::{
        default_delay_message_initial_retry_delay_sec, default_delay_message_max_retries,
    };
    use metadata_struct::adapter::adapter_record::AdapterWriteRecord;
    use metadata_struct::delay_info::DelayMessageIndexInfo;
    use metadata_struct::storage::record::{
        StorageHeader, StorageRecordMetadata, StorageRecordProtocolData,
    };
    use metadata_struct::tenant::DEFAULT_TENANT;
    use std::time::Duration;
    use storage_adapter::storage::{test_add_topic, test_build_storage_driver_manager};

    #[test]
    fn test_delay_message_config_defaults() {
        let config = DelayMessageConfig::default();
        assert_eq!(config.max_retries, default_delay_message_max_retries());
        assert_eq!(config.max_retries, 3);
        assert_eq!(
            config.initial_retry_delay_sec,
            default_delay_message_initial_retry_delay_sec()
        );
        assert_eq!(config.initial_retry_delay_sec, 2);
    }

    #[test]
    fn test_retry_backoff_calculation() {
        let config = DelayMessageConfig::default();
        // backoff = initial_retry_delay_sec * 2^attempt
        // attempt 0 -> 2 * 1 = 2, attempt 1 -> 2 * 2 = 4, attempt 2 -> 2 * 4 = 8
        for attempt in 0..config.max_retries {
            let backoff = config.initial_retry_delay_sec * 2_u64.pow(attempt);
            let expected = match attempt {
                0 => 2,
                1 => 4,
                2 => 8,
                _ => unreachable!(),
            };
            assert_eq!(backoff, expected);
        }
    }

    #[test]
    fn test_build_new_record_preserves_metadata_and_adds_trigger_header() {
        let delay_info = DelayMessageIndexInfo {
            unique_id: "metadata-test".to_string(),
            tenant: DEFAULT_TENANT.to_string(),
            target_topic_name: "target-topic".to_string(),
            offset: 7,
            target_timestamp: 8,
            retry_count: 0,
            ..Default::default()
        };
        let record = StorageRecord {
            metadata: StorageRecordMetadata {
                header: Some(vec![StorageHeader {
                    name: "source".to_string(),
                    value: "mqtt".to_string(),
                }]),
                key: Some(Bytes::from_static(b"message-key")),
                tags: Some(vec!["tag-a".to_string(), "tag-b".to_string()]),
                ..Default::default()
            },
            protocol_data: Some(StorageRecordProtocolData::default()),
            data: Bytes::from_static(b"payload"),
        };

        let result = build_new_record(&delay_info, &record, 1234);
        assert_eq!(result.topic, "target-topic");
        assert_eq!(result.data, Bytes::from_static(b"payload"));
        assert_eq!(result.key(), Some(b"message-key".as_ref()));
        assert_eq!(result.tags(), &["tag-a", "tag-b"]);
        assert_eq!(result.header().len(), 2);
        assert_eq!(result.header()[0].name, "source");
        assert_eq!(result.header()[1].name, DELAY_MESSAGE_SAVE_MS);
        assert_eq!(result.header()[1].value, "1234");
        assert!(result.protocol_data.is_some());
    }

    #[test]
    fn test_build_new_record_adds_trigger_header_without_optional_metadata() {
        let delay_info = DelayMessageIndexInfo {
            unique_id: "metadata-empty".to_string(),
            tenant: DEFAULT_TENANT.to_string(),
            target_topic_name: "target-topic".to_string(),
            offset: 0,
            target_timestamp: 0,
            retry_count: 0,
            ..Default::default()
        };
        let record = StorageRecord {
            metadata: StorageRecordMetadata::default(),
            protocol_data: None,
            data: Bytes::from_static(b"payload"),
        };

        let result = build_new_record(&delay_info, &record, 9);
        assert_eq!(result.header().len(), 1);
        assert_eq!(result.header()[0].name, DELAY_MESSAGE_SAVE_MS);
        assert!(result.key.is_none());
        assert!(result.tags.is_none());
    }

    #[tokio::test]
    async fn test_delay_message_process_returns_err_on_send_failure() {
        // Build a real StorageDriverManager with only the delay queue topics
        // registered, but NOT the target topic — this makes write() fail.
        let storage = test_build_storage_driver_manager().await.unwrap();

        // Register delay queue internal topics so read_by_keys() succeeds
        test_add_topic(&storage, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&storage, DELAY_QUEUE_INDEX_TOPIC);

        let unique_id = "test_fail_unique".to_string();
        let target_topic = "nonexistent_topic_for_failure_test";

        // Persist a dummy message payload so read_by_keys() can find it
        let dummy_record =
            AdapterWriteRecord::new(DELAY_QUEUE_MESSAGE_TOPIC, b"dummy payload".to_vec())
                .with_key(unique_id.clone());
        storage
            .write(
                DEFAULT_TENANT,
                DELAY_QUEUE_MESSAGE_TOPIC,
                &[dummy_record],
                1,
            )
            .await
            .expect("write to delay queue message topic");

        let delay_info = DelayMessageIndexInfo {
            unique_id,
            tenant: DEFAULT_TENANT.to_string(),
            target_topic_name: target_topic.to_string(),
            offset: 0,
            target_timestamp: now_second(),
            retry_count: 0,
            ..Default::default()
        };

        let result = delay_message_process(&storage, &delay_info, now_second()).await;

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("not found"));
    }

    #[tokio::test]
    async fn test_delay_message_process_returns_err_when_payload_is_missing() {
        let storage = test_build_storage_driver_manager().await.unwrap();
        test_add_topic(&storage, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&storage, DELAY_QUEUE_INDEX_TOPIC);
        let delay_info = DelayMessageIndexInfo {
            unique_id: "missing-payload".to_string(),
            tenant: DEFAULT_TENANT.to_string(),
            target_topic_name: "target".to_string(),
            offset: 19,
            target_timestamp: now_second(),
            retry_count: 0,
            ..Default::default()
        };

        let result = delay_message_process(&storage, &delay_info, now_second()).await;
        assert!(result.unwrap_err().to_string().contains("not found"));
    }

    #[test]
    fn test_reenqueue_updates_target_timestamp() {
        let original = DelayMessageIndexInfo {
            unique_id: "re_test".to_string(),
            tenant: "test_tenant".to_string(),
            target_topic_name: "test_topic".to_string(),
            offset: 100,
            target_timestamp: 1000,
            retry_count: 0,
            ..Default::default()
        };

        let mut reenq = original.clone();
        let reenqueue_delay = 60;
        let before = now_second();
        reenq.target_timestamp = before + reenqueue_delay;

        assert_eq!(reenq.unique_id, original.unique_id);
        assert_eq!(reenq.target_topic_name, original.target_topic_name);
        assert_eq!(reenq.tenant, original.tenant);
        assert!(reenq.target_timestamp >= before + reenqueue_delay);
        assert!(reenq.target_timestamp <= before + reenqueue_delay + 1);
    }

    #[tokio::test]
    async fn test_delay_message_retry_integration() {
        // End-to-end integration: enqueue a message, let it expire, verify delivery.
        let storage = test_build_storage_driver_manager().await.unwrap();

        // Register all required topics
        test_add_topic(&storage, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&storage, DELAY_QUEUE_INDEX_TOPIC);

        let target_topic = "integration_target_topic";
        test_add_topic(&storage, target_topic);

        // Create DelayMessageManager with fast retry config for testing
        use grpc_clients::pool::ClientPool;
        let client_pool = Arc::new(ClientPool::new(2));
        let config = DelayMessageConfig {
            max_retries: 2,
            initial_retry_delay_sec: 1,
        };
        let manager = Arc::new(
            DelayMessageManager::new(client_pool, storage.clone(), 1, config, 1)
                .await
                .unwrap(),
        );

        // Start pop thread
        use common_base::task::TaskSupervisor;
        let task_supervisor = Arc::new(TaskSupervisor::new());
        spawn_delay_message_pop_threads(&manager, &task_supervisor, 1);

        // Enqueue a delay message with a short delay
        let unique_id = manager
            .send(
                crate::manager::DELAY_PROTOCOL_MQTT,
                DEFAULT_TENANT,
                target_topic,
                None,
                now_second() + 2,
                AdapterWriteRecord::new(target_topic, b"integration test payload".to_vec()),
            )
            .await
            .expect("send delay message");

        // Wait for processing (2s delay + buffer)
        tokio::time::sleep(Duration::from_secs(5)).await;

        // Verify the message was delivered by reading from target topic
        let results = storage
            .read_by_keys(DEFAULT_TENANT, target_topic, &[unique_id.as_bytes()])
            .await
            .expect("read target topic");
        assert!(
            !results.is_empty(),
            "Message should have been delivered to target topic"
        );
    }

    #[tokio::test]
    async fn test_metrics_record_retry_and_reenqueue() {
        // Verify that retry and reenqueue metric functions execute without panic,
        // and that the metric counters exist in the registry.
        use common_metrics::mqtt::delay::{
            record_delay_msg_dead_letter, record_delay_msg_reenqueued, record_delay_msg_retry,
            record_delay_msg_retry_count,
        };

        // Record some retries and re-enqueues
        record_delay_msg_retry(false);
        record_delay_msg_retry(false);
        record_delay_msg_retry(true);
        record_delay_msg_retry_count(1);
        record_delay_msg_retry_count(2);
        record_delay_msg_retry_count(3);
        record_delay_msg_reenqueued();
        record_delay_msg_reenqueued();
        record_delay_msg_dead_letter();

        // If we get here without panic, the metric functions work correctly
    }

    #[test]
    fn test_delay_message_reenqueued_target_timestamp_forward_in_time() {
        // Ensure re-enqueued message gets a future timestamp
        let delay_info = DelayMessageIndexInfo {
            unique_id: "time_test".to_string(),
            tenant: "t".to_string(),
            target_topic_name: "t".to_string(),
            offset: 1,
            target_timestamp: 100,
            retry_count: 0,
            ..Default::default()
        };

        let reenq_delay = 60u64;
        let mut reenq = delay_info.clone();
        let now = now_second();
        reenq.target_timestamp = now + reenq_delay;

        assert!(reenq.target_timestamp > delay_info.target_timestamp);
        assert!(reenq.target_timestamp >= now + reenq_delay);
        assert!(reenq.target_timestamp <= now + reenq_delay + 1);
    }

    #[tokio::test]
    async fn test_retry_exhaustion_drops_message() {
        // When a delay message fails all retry attempts against a non-existent
        // target topic, it must be dropped (index + data deleted) rather than
        // entering an unbounded retry loop.
        let storage = test_build_storage_driver_manager().await.unwrap();

        test_add_topic(&storage, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&storage, DELAY_QUEUE_INDEX_TOPIC);

        // Target topic intentionally NOT registered → every attempt will fail.

        use grpc_clients::pool::ClientPool;
        let client_pool = Arc::new(ClientPool::new(2));
        let config = DelayMessageConfig {
            max_retries: 2,
            initial_retry_delay_sec: 0,
        };
        let manager = Arc::new(
            DelayMessageManager::new(client_pool, storage, 1, config, 1)
                .await
                .unwrap(),
        );

        use common_base::task::TaskSupervisor;
        let task_supervisor = Arc::new(TaskSupervisor::new());
        spawn_delay_message_pop_threads(&manager, &task_supervisor, 1);

        let unique_id = manager
            .send(
                crate::manager::DELAY_PROTOCOL_MQTT,
                DEFAULT_TENANT,
                "nonexistent_target",
                None,
                now_second() + 1,
                AdapterWriteRecord::new("nonexistent_target", b"payload".to_vec()),
            )
            .await
            .expect("send");

        // Wait for: delay(1s) + fast retries(backoff=0, nearly instant) + drop.
        tokio::time::sleep(Duration::from_secs(3)).await;

        assert!(
            !manager.is_message_in_queue(&unique_id),
            "Message should be dropped from delay queue after retry exhaustion"
        );
    }

    #[test]
    fn test_build_new_record_for_ordered_protocols_keeps_the_published_record() {
        let delay_info = DelayMessageIndexInfo {
            unique_id: "ordered".to_string(),
            tenant: DEFAULT_TENANT.to_string(),
            target_topic_name: "orders".to_string(),
            protocol: crate::manager::DELAY_PROTOCOL_KAFKA.to_string(),
            key: Some(b"own-key".to_vec()),
            ..Default::default()
        };
        let record = StorageRecord {
            metadata: StorageRecordMetadata {
                header: Some(vec![StorageHeader {
                    name: "trace".to_string(),
                    value: "1".to_string(),
                }]),
                key: Some(Bytes::from_static(b"ordered")),
                ..Default::default()
            },
            protocol_data: Some(StorageRecordProtocolData::default()),
            data: Bytes::from_static(b"payload"),
        };
        let result = build_new_record(&delay_info, &record, 9);
        assert_eq!(result.topic, "orders");
        assert_eq!(result.key(), Some(b"own-key".as_ref()));
        assert_eq!(result.header().len(), 1);
        assert_eq!(result.header()[0].name, "trace");
        assert!(result.protocol_data.is_some());

        let bare = StorageRecord {
            metadata: StorageRecordMetadata {
                key: Some(Bytes::from_static(b"ordered")),
                ..Default::default()
            },
            protocol_data: None,
            data: Bytes::from_static(b"x"),
        };
        let mut no_key = delay_info.clone();
        no_key.key = None;
        let result = build_new_record(&no_key, &bare, 9);
        assert!(result.key.is_none());
        assert!(result.header.is_none());
    }

    #[tokio::test]
    async fn test_ordered_messages_due_together_keep_publish_order() {
        use common_base::task::TaskSupervisor;
        use grpc_clients::pool::ClientPool;
        use metadata_struct::adapter::adapter_read_config::AdapterReadConfig;

        let storage = test_build_storage_driver_manager().await.unwrap();
        test_add_topic(&storage, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&storage, DELAY_QUEUE_INDEX_TOPIC);
        let target_topic = "ordered_target_topic";
        test_add_topic(&storage, target_topic);

        let manager = Arc::new(
            DelayMessageManager::new(
                Arc::new(ClientPool::new(2)),
                storage.clone(),
                5,
                DelayMessageConfig::default(),
                1,
            )
            .await
            .unwrap(),
        );
        let task_supervisor = Arc::new(TaskSupervisor::new());
        spawn_delay_message_pop_threads(&manager, &task_supervisor, 5);
        manager.held.set_complete();

        let due = now_second() + 2;
        for i in 0..20 {
            manager
                .send(
                    crate::manager::DELAY_PROTOCOL_NATS,
                    DEFAULT_TENANT,
                    target_topic,
                    None,
                    due,
                    AdapterWriteRecord::new(target_topic, format!("m{:02}", i).into_bytes()),
                )
                .await
                .unwrap();
        }
        tokio::time::sleep(Duration::from_secs(5)).await;

        let records = storage
            .read_by_offset(
                DEFAULT_TENANT,
                target_topic,
                &HashMap::new(),
                &AdapterReadConfig {
                    max_record_num: 100,
                    max_size: 1024 * 1024,
                },
            )
            .await
            .unwrap();
        let got: Vec<String> = records
            .iter()
            .map(|r| String::from_utf8(r.data.to_vec()).unwrap())
            .collect();
        let want: Vec<String> = (0..20).map(|i| format!("m{:02}", i)).collect();
        assert_eq!(got, want);
        // Delivered: no longer held.
        assert_eq!(manager.list_held(None).unwrap().1, 0);
        manager.stop().await.unwrap();
    }

    #[tokio::test]
    async fn test_ordered_batch_skips_a_message_cancelled_while_waiting() {
        use common_base::task::TaskSupervisor;
        use grpc_clients::pool::ClientPool;
        use metadata_struct::adapter::adapter_read_config::AdapterReadConfig;

        let storage = test_build_storage_driver_manager().await.unwrap();
        test_add_topic(&storage, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&storage, DELAY_QUEUE_INDEX_TOPIC);
        let target_topic = "batch_target_topic";
        test_add_topic(&storage, target_topic);

        let manager = Arc::new(
            DelayMessageManager::new(
                Arc::new(ClientPool::new(2)),
                storage.clone(),
                5,
                DelayMessageConfig::default(),
                1,
            )
            .await
            .unwrap(),
        );
        let task_supervisor = Arc::new(TaskSupervisor::new());
        spawn_delay_message_pop_threads(&manager, &task_supervisor, 5);

        let due = now_second() + 2;
        let mut ids = Vec::new();
        for i in 0..6 {
            ids.push(
                manager
                    .send(
                        crate::manager::DELAY_PROTOCOL_AMQP,
                        DEFAULT_TENANT,
                        target_topic,
                        None,
                        due,
                        AdapterWriteRecord::new(target_topic, format!("m{i}").into_bytes()),
                    )
                    .await
                    .unwrap(),
            );
        }
        assert!(manager.cancel_waiting(&ids[2]).await.unwrap());
        tokio::time::sleep(Duration::from_secs(5)).await;

        let records = storage
            .read_by_offset(
                DEFAULT_TENANT,
                target_topic,
                &HashMap::new(),
                &AdapterReadConfig {
                    max_record_num: 100,
                    max_size: 1024 * 1024,
                },
            )
            .await
            .unwrap();
        let got: Vec<String> = records
            .iter()
            .map(|r| String::from_utf8(r.data.to_vec()).unwrap())
            .collect();
        assert_eq!(got, vec!["m0", "m1", "m3", "m4", "m5"]);
        assert!(manager.list_waiting().await.unwrap().is_empty());
        manager.stop().await.unwrap();
    }

    #[tokio::test]
    async fn test_ordered_entries_due_together_leave_the_queue_together() {
        // Two entries due at the same second, the earlier published one queued with the later
        // deadline, as when the timer yields them in separate polls: the one that pops takes
        // the other with it. An entry due a second later stays queued.
        let mut queue: DelayQueue<DelayMessageIndexInfo> = DelayQueue::new();
        let mut ordered = OrderedKeys::new();
        let now = now_second();
        let info = |id: &str, seq: u64, due: u64| DelayMessageIndexInfo {
            unique_id: id.to_string(),
            protocol: crate::manager::DELAY_PROTOCOL_KAFKA.to_string(),
            target_timestamp: due,
            seq,
            ..Default::default()
        };
        let start = tokio::time::Instant::now();
        let later = start + Duration::from_secs(60);
        insert_entry(&mut queue, &mut ordered, info("first", 1, now), later);
        insert_entry(&mut queue, &mut ordered, info("second", 2, now), start);
        insert_entry(&mut queue, &mut ordered, info("next", 3, now + 1), later);

        let popped = queue.next().await.unwrap().into_inner();
        assert_eq!(popped.unique_id, "second");
        let (due, rekeyed) = take_due_together(&mut queue, &mut ordered, vec![popped], now);
        let mut got: Vec<(u64, String)> =
            due.iter().map(|m| (m.seq, m.unique_id.clone())).collect();
        got.sort();
        assert_eq!(
            got,
            vec![(1, "first".to_string()), (2, "second".to_string())]
        );
        assert!(rekeyed.is_empty());
        assert_eq!(queue.len(), 1);
        assert_eq!(ordered.len(), 1);
    }

    #[tokio::test]
    async fn test_ordered_messages_due_during_recovery_wait_for_its_end() {
        use common_base::task::TaskSupervisor;
        use grpc_clients::pool::ClientPool;
        use metadata_struct::adapter::adapter_read_config::AdapterReadConfig;

        let storage = test_build_storage_driver_manager().await.unwrap();
        test_add_topic(&storage, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&storage, DELAY_QUEUE_INDEX_TOPIC);
        let target_topic = "recovering_target_topic";
        test_add_topic(&storage, target_topic);

        let manager = Arc::new(
            DelayMessageManager::new(
                Arc::new(ClientPool::new(2)),
                storage.clone(),
                5,
                DelayMessageConfig::default(),
                1,
            )
            .await
            .unwrap(),
        );
        manager.begin_recovery();
        let task_supervisor = Arc::new(TaskSupervisor::new());
        spawn_delay_message_pop_threads(&manager, &task_supervisor, 5);

        // Already due (as after a restart), in two due seconds that alternate with publish order.
        let now = now_second();
        for i in 0..10u64 {
            manager
                .send(
                    crate::manager::DELAY_PROTOCOL_KAFKA,
                    DEFAULT_TENANT,
                    target_topic,
                    None,
                    now - 1 - (i % 2),
                    AdapterWriteRecord::new(target_topic, format!("m{:02}", i).into_bytes()),
                )
                .await
                .unwrap();
        }

        let read = || async {
            storage
                .read_by_offset(
                    DEFAULT_TENANT,
                    target_topic,
                    &HashMap::new(),
                    &AdapterReadConfig {
                        max_record_num: 100,
                        max_size: 1024 * 1024,
                    },
                )
                .await
                .unwrap()
                .iter()
                .map(|r| String::from_utf8(r.data.to_vec()).unwrap())
                .collect::<Vec<String>>()
        };

        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(read().await.is_empty(), "delivered before recovery ended");

        manager.finish_recovery();
        tokio::time::sleep(Duration::from_secs(2)).await;
        // Due together when recovery ends: in publish order, whatever their due seconds.
        let want: Vec<String> = (0..10).map(|i| format!("m{:02}", i)).collect();
        assert_eq!(read().await, want);
        manager.stop().await.unwrap();
    }
}
