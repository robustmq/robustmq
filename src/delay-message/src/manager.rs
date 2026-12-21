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
    delay_index_records, delete_delay_entries, delete_delay_index_info, delete_delay_message,
    read_all_delay_index_info, read_delay_index_info, save_delay_index_info,
    save_delay_index_records, save_delay_message, save_delay_messages,
};
use crate::held::{HeldMessages, HeldView};
use crate::{pop::spawn_delay_message_pop_threads, recover::recover_delay_queue};
use common_base::task::TaskSupervisor;
use common_base::uuid::unique_id;
use common_base::{
    error::common::CommonError,
    tools::{now_millis, now_nanos, now_second},
};
use common_config::config::DelayMessageConfig;
use common_metrics::mqtt::delay::{record_delay_msg_enqueue, record_delay_msg_enqueue_duration};
use dashmap::DashMap;
use futures::future::{FutureExt, Shared};
use grpc_clients::broker::common::call::broker_cancel_delay_message;
use grpc_clients::pool::ClientPool;
use metadata_struct::{
    delay_info::DelayMessageIndexInfo, storage::adapter_record::AdapterWriteRecord,
};
use protocol::broker::broker::CancelDelayMessageRequest;
use std::{
    collections::{hash_map::DefaultHasher, HashMap},
    hash::{Hash, Hasher},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, PoisonError, RwLock,
    },
    time::Duration,
};
use storage_adapter::driver::StorageDriverManager;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::Instant;
use tokio_util::time::delay_queue;
use tracing::{debug, error, warn};

/// Command sent from the manager to the per-shard pop thread.
pub(crate) enum ShardCmd {
    /// Insert a new message at the given instant. Pop thread replies with the queue Key.
    Insert(
        DelayMessageIndexInfo,
        Instant,
        oneshot::Sender<delay_queue::Key>,
    ),
    /// Insert several messages, each at its instant. Pop thread replies with their keys, in order.
    InsertBatch(
        Vec<(DelayMessageIndexInfo, Instant)>,
        oneshot::Sender<Vec<delay_queue::Key>>,
    ),
    /// Remove the message with this unique_id, queued under this key. Pop thread sends () when done.
    Delete(String, delay_queue::Key, oneshot::Sender<()>),
    /// Recovery has ended: deliver the ordered messages held back while it ran.
    Release,
}

/// Sender half kept in the manager; pop thread owns the receiver.
pub(crate) type ShardCmdTx = mpsc::UnboundedSender<ShardCmd>;

/// One shard's part of a batch, in publish order: the messages with their instants.
type ShardBatch = Vec<(DelayMessageIndexInfo, Instant)>;

pub const DELAY_MESSAGE_FLAG: &str = "delay_message_flag";
pub const DELAY_MESSAGE_RECV_MS: &str = "delay_message_recv_ms";
pub const DELAY_MESSAGE_TARGET_MS: &str = "delay_message_target_ms";
pub const DELAY_MESSAGE_SAVE_MS: &str = "delay_message_save_ms";

pub const DELAY_PROTOCOL_MQTT: &str = "mqtt";
pub const DELAY_PROTOCOL_MQ9: &str = "mq9";
pub const DELAY_PROTOCOL_NATS: &str = "nats";
pub const DELAY_PROTOCOL_KAFKA: &str = "kafka";
pub const DELAY_PROTOCOL_AMQP: &str = "amqp";

/// The longest wait handed to a shard's `DelayQueue` at once: its timer wheel refuses (panics on)
/// deadlines about 795 days ahead. A message due later is queued at this horizon and queued
/// again when it pops.
pub(crate) const MAX_QUEUE_WAIT: Duration = Duration::from_secs(30 * 86400);

/// NATS, Kafka and AMQP messages are delivered as they were published (their own key, no delay
/// headers added), and the messages for one target that fall due at the same second are
/// delivered in the order they were published. MQTT and mq9 keep their own delivery.
pub fn is_ordered_protocol(protocol: &str) -> bool {
    matches!(
        protocol,
        DELAY_PROTOCOL_NATS | DELAY_PROTOCOL_KAFKA | DELAY_PROTOCOL_AMQP
    )
}

/// The header NATS, Kafka and AMQP publishers set to delay a message.
pub const DELAY_HEADER: &str = "delay";

/// Reads a `delay` header's value: a whole number of seconds, written in ASCII digits, with
/// surrounding spaces allowed. A sign, a fraction, a unit or an empty value is refused, as is
/// a number past `u64`.
pub fn parse_delay_seconds(value: &str) -> Result<u64, String> {
    let digits = value.trim();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "invalid delay '{}': expected a whole number of seconds",
            value
        ));
    }
    digits
        .parse::<u64>()
        .map_err(|_| format!("invalid delay '{}': too large", value))
}

/// The second (since the epoch) a message published now with this delay falls due: the first
/// whole second at least `delay_secs` from now, so it is never delivered before its delay ends.
pub fn due_second(delay_secs: u64) -> u64 {
    (now_millis() as u64)
        .div_ceil(1000)
        .saturating_add(delay_secs)
}

/// The target a message is delivered to: tenant, topic and partition.
pub(crate) fn delivery_target(delay_info: &DelayMessageIndexInfo) -> String {
    format!(
        "{}\u{0}{}\u{0}{}",
        delay_info.tenant,
        delay_info.target_topic_name,
        delay_info
            .partition
            .map(|p| p.to_string())
            .unwrap_or_default()
    )
}

/// A spawned save's result, its task's failure (a panic) as an error.
#[allow(clippy::result_large_err)]
fn task_result<T>(
    joined: Result<Result<T, CommonError>, tokio::task::JoinError>,
) -> Result<T, CommonError> {
    match joined {
        Ok(result) => result,
        Err(e) => Err(CommonError::CommonError(format!(
            "Saving delay messages stopped: {e}"
        ))),
    }
}

/// Whether two messages go to the same target (`delivery_target`).
fn same_target(a: &DelayMessageIndexInfo, b: &DelayMessageIndexInfo) -> bool {
    a.tenant == b.tenant && a.target_topic_name == b.target_topic_name && a.partition == b.partition
}

/// How long a node waits for another node to answer about the delayed messages it holds.
pub const HOLDER_CALL_TIMEOUT: Duration = Duration::from_secs(3);

/// How far the wall clock may move from the clock anchor before the anchor is taken again.
const MAX_CLOCK_DRIFT_MS: u64 = 1000;

/// Takes an id off `DelayMessageManager::cancelling` when its cancel ends, however it ends.
struct CancellingGuard<'a> {
    cancelling: &'a DashMap<String, ()>,
    unique_id: &'a str,
}

impl Drop for CancellingGuard<'_> {
    fn drop(&mut self) {
        self.cancelling.remove(self.unique_id);
    }
}

/// The end of one run of deliveries to a target; the next run for the target waits for it.
pub(crate) type DeliveryDone = Shared<oneshot::Receiver<()>>;

pub(crate) struct DeliveryRun {
    no: u64,
    done: oneshot::Sender<()>,
}

pub async fn start_delay_message_manager_thread(
    delay_message_manager: &Arc<DelayMessageManager>,
    task_supervisor: &Arc<TaskSupervisor>,
) -> Result<(), CommonError> {
    // Ordered messages that fall due during recovery wait for the recovered ones.
    delay_message_manager.begin_recovery();

    spawn_delay_message_pop_threads(
        delay_message_manager,
        task_supervisor,
        delay_message_manager.delay_queue_num,
    );

    let recover_manager = delay_message_manager.clone();
    tokio::spawn(async move {
        if recover_delay_queue(&recover_manager).await {
            recover_manager.held.set_complete();
        }
        recover_manager.finish_recovery();
    });

    Ok(())
}

pub struct DelayMessageManager {
    pub client_pool: Arc<ClientPool>,
    pub storage_driver_manager: Arc<StorageDriverManager>,
    /// Per-shard command channel senders.
    pub(crate) shard_cmd_tx: DashMap<u32, ShardCmdTx>,
    pub delay_queue_pop_thread: DashMap<u32, broadcast::Sender<bool>>,
    pub delay_queue_num: u32,
    pub incr_no: AtomicU32,
    /// unique_id → (shard_no, queue key).
    message_key_map: DashMap<String, (u32, delay_queue::Key)>,
    pub delay_message_config: DelayMessageConfig,
    /// This node's broker id, written as the holder of every message it queues.
    pub broker_id: u64,
    /// One instant and the wall-clock millisecond it stands for. Ordered messages' deadlines
    /// are taken from it, so messages due at the same second get the same deadline. Taken
    /// again when the wall clock moves away from it (`current_anchor`).
    clock_anchor: RwLock<(Instant, u64)>,
    /// Ids being cancelled by this node now: a second cancel of one id waits for nothing and
    /// finds the message not waiting.
    cancelling: DashMap<String, ()>,
    /// The last publish sequence handed out (nanoseconds since the epoch, kept increasing).
    publish_seq: AtomicU64,
    /// False while recovery runs.
    recovered: AtomicBool,
    /// Per delivery target, the run of deliveries started last.
    delivery_chains: DashMap<String, (u64, DeliveryDone)>,
    delivery_run_no: AtomicU64,
    /// The messages this node holds, in the admin list's order.
    pub(crate) held: HeldMessages,
}

impl DelayMessageManager {
    pub async fn new(
        client_pool: Arc<ClientPool>,
        storage_driver_manager: Arc<StorageDriverManager>,
        delay_queue_num: u32,
        delay_message_config: DelayMessageConfig,
        broker_id: u64,
    ) -> Result<Self, CommonError> {
        let driver = DelayMessageManager {
            client_pool,
            storage_driver_manager,
            shard_cmd_tx: DashMap::with_capacity(8),
            delay_queue_pop_thread: DashMap::with_capacity(8),
            incr_no: AtomicU32::new(0),
            delay_queue_num,
            message_key_map: DashMap::new(),
            delay_message_config,
            broker_id,
            clock_anchor: RwLock::new((Instant::now(), now_millis() as u64)),
            cancelling: DashMap::new(),
            publish_seq: AtomicU64::new(0),
            recovered: AtomicBool::new(true),
            delivery_chains: DashMap::new(),
            delivery_run_no: AtomicU64::new(0),
            held: HeldMessages::default(),
        };
        Ok(driver)
    }

    /// Called by pop.rs to register the command-channel sender for a shard.
    pub(crate) fn register_shard_cmd_tx(&self, shard_no: u32, tx: ShardCmdTx) {
        self.shard_cmd_tx.insert(shard_no, tx);
    }

    pub(crate) fn remove_message_key(&self, unique_id: &str) {
        self.message_key_map.remove(unique_id);
    }

    pub(crate) fn set_message_key(&self, unique_id: &str, shard_no: u32, key: delay_queue::Key) {
        self.message_key_map
            .insert(unique_id.to_string(), (shard_no, key));
    }

    pub(crate) fn is_recovered(&self) -> bool {
        self.recovered.load(Ordering::SeqCst)
    }

    /// Starts recovery: until `finish_recovery`, the shards hold back the ordered messages that
    /// fall due. Called before the shards start.
    pub(crate) fn begin_recovery(&self) {
        self.recovered.store(false, Ordering::SeqCst);
    }

    /// Ends recovery: every shard delivers the ordered messages it held back meanwhile.
    pub(crate) fn finish_recovery(&self) {
        self.recovered.store(true, Ordering::SeqCst);
        for shard in self.shard_cmd_tx.iter() {
            let _ = shard.value().send(ShardCmd::Release);
        }
    }

    /// Saves a message and queues it until `target_timestamp` (seconds since the epoch).
    /// `partition` names the target's partition to deliver to (Kafka); `None` leaves the choice
    /// to the storage adapter. Returns the message's id.
    pub async fn send(
        &self,
        protocol: &str,
        tenant: &str,
        target_topic: &str,
        partition: Option<u32>,
        target_timestamp: u64,
        data: AdapterWriteRecord,
    ) -> Result<String, CommonError> {
        let start = std::time::Instant::now();
        let delay_index_info = self
            .save(
                protocol,
                tenant,
                target_topic,
                partition,
                target_timestamp,
                data,
            )
            .await?;
        self.send_to_delay_queue(&delay_index_info).await?;

        record_delay_msg_enqueue();
        record_delay_msg_enqueue_duration(start.elapsed().as_secs_f64() * 1000.0);

        Ok(delay_index_info.unique_id)
    }

    /// The first half of `send`: saves the message and its index entry without queueing it.
    /// Saved and never queued (`enqueue`), it is queued by this node's next recovery.
    pub async fn save(
        &self,
        protocol: &str,
        tenant: &str,
        target_topic: &str,
        partition: Option<u32>,
        target_timestamp: u64,
        data: AdapterWriteRecord,
    ) -> Result<DelayMessageIndexInfo, CommonError> {
        // The stored copy is keyed by the message's id; an ordered message gets its own key back
        // when it is delivered.
        let key = if is_ordered_protocol(protocol) {
            data.key.as_ref().map(|k| k.to_vec())
        } else {
            None
        };
        let seq = self.next_publish_seq();

        let delay_message_id = unique_id();
        let offset =
            save_delay_message(&self.storage_driver_manager, &delay_message_id, data, 1).await?;

        let delay_index_info = DelayMessageIndexInfo {
            unique_id: delay_message_id,
            tenant: tenant.to_string(),
            target_topic_name: target_topic.to_string(),
            offset,
            target_timestamp,
            retry_count: 0,
            protocol: protocol.to_string(),
            holder: Some(self.broker_id),
            partition,
            key,
            seq,
        };

        if let Err(e) =
            save_delay_index_info(&self.storage_driver_manager, &delay_index_info, 1).await
        {
            let _ = delete_delay_message(&self.storage_driver_manager, &delay_index_info.unique_id)
                .await;
            return Err(e);
        }
        Ok(delay_index_info)
    }

    /// `save` for several messages to one target, with one write of their copies and one of
    /// their index entries, made side by side: `(due second, record)` each, in publish order.
    /// All are saved or none. The index entries do not carry their copies' offsets, which are
    /// not known yet: a copy is read by its message's id, and its offset only shows in logs.
    pub async fn save_batch(
        &self,
        protocol: &str,
        tenant: &str,
        target_topic: &str,
        partition: Option<u32>,
        messages: Vec<(u64, AdapterWriteRecord)>,
    ) -> Result<Vec<DelayMessageIndexInfo>, CommonError> {
        let mut infos = Vec::with_capacity(messages.len());
        let mut copies = Vec::with_capacity(messages.len());
        for (target_timestamp, data) in messages {
            let key = if is_ordered_protocol(protocol) {
                data.key.as_ref().map(|k| k.to_vec())
            } else {
                None
            };
            let delay_message_id = unique_id();
            infos.push(DelayMessageIndexInfo {
                unique_id: delay_message_id.clone(),
                tenant: tenant.to_string(),
                target_topic_name: target_topic.to_string(),
                offset: 0,
                target_timestamp,
                retry_count: 0,
                protocol: protocol.to_string(),
                holder: Some(self.broker_id),
                partition,
                key,
                seq: self.next_publish_seq(),
            });
            copies.push((delay_message_id, data));
        }

        // Where this node leads the delay topics, each write is synchronous RocksDB work: each
        // runs on a task of its own, so the two run at once. One task holds both and the
        // cleanup, so a request dropped half-way still has a failed save cleaned up.
        let index_records = delay_index_records(&infos)?;
        let ids: Vec<String> = infos.iter().map(|info| info.unique_id.clone()).collect();
        let storage = self.storage_driver_manager.clone();
        let saved = tokio::spawn(async move {
            let copies_write = tokio::spawn({
                let storage = storage.clone();
                async move { save_delay_messages(&storage, copies, 1).await }
            });
            let index_write = tokio::spawn({
                let storage = storage.clone();
                async move { save_delay_index_records(&storage, index_records, 1).await }
            });
            let copies_saved = task_result(copies_write.await);
            let index_saved = task_result(index_write.await);
            if let Err(e) = copies_saved.and(index_saved) {
                let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                let _ = delete_delay_entries(&storage, &ids).await;
                return Err(e);
            }
            Ok(())
        })
        .await;
        task_result(saved)?;
        Ok(infos)
    }

    /// Deletes messages `save` or `save_batch` stored and nobody queued.
    pub async fn discard_batch(
        &self,
        delay_infos: &[DelayMessageIndexInfo],
    ) -> Result<(), CommonError> {
        let ids: Vec<&str> = delay_infos
            .iter()
            .map(|info| info.unique_id.as_str())
            .collect();
        delete_delay_entries(&self.storage_driver_manager, &ids).await
    }

    /// The second half of `send`: queues a message `save` stored.
    pub async fn enqueue(&self, delay_info: &DelayMessageIndexInfo) -> Result<(), CommonError> {
        self.send_to_delay_queue(delay_info).await?;
        record_delay_msg_enqueue();
        Ok(())
    }

    /// `enqueue` for the messages `save_batch` stored, without waiting for the shards: returns
    /// once each shard they go to has been handed its part, in one command (a shard takes its
    /// commands in order, so a later batch for the same target queues after this one). Their
    /// queue keys, by which a cancel takes a message out of the queue early, are noted as the
    /// shards send them; a message cancelled before that stays queued until it falls due, then
    /// finds neither its copy nor its index entry and is dropped. Returns the first shard that
    /// could not be handed its part.
    #[allow(clippy::result_large_err)]
    pub fn enqueue_batch(
        self: &Arc<Self>,
        delay_infos: Vec<DelayMessageIndexInfo>,
    ) -> Result<(), CommonError> {
        self.held.hold_batch(&delay_infos);

        let mut by_shard: HashMap<u32, ShardBatch> = HashMap::new();
        // The messages of one Kafka batch share a target: its shard is worked out once.
        let mut last_ordered: Option<(u32, DelayMessageIndexInfo)> = None;
        for delay_info in delay_infos {
            let ordered = is_ordered_protocol(&delay_info.protocol);
            let shard_no = match &last_ordered {
                Some((shard_no, last)) if ordered && same_target(last, &delay_info) => *shard_no,
                _ => {
                    let shard_no = self.shard_for(&delay_info);
                    if ordered {
                        let target = DelayMessageIndexInfo {
                            tenant: delay_info.tenant.clone(),
                            target_topic_name: delay_info.target_topic_name.clone(),
                            partition: delay_info.partition,
                            ..Default::default()
                        };
                        last_ordered = Some((shard_no, target));
                    }
                    shard_no
                }
            };
            let deadline = self.deadline_for(&delay_info);
            by_shard
                .entry(shard_no)
                .or_default()
                .push((delay_info, deadline));
        }

        let mut first_error = None;
        let mut pending = Vec::with_capacity(by_shard.len());
        for (shard_no, entries) in by_shard {
            let ids: Vec<String> = entries.iter().map(|(i, _)| i.unique_id.clone()).collect();
            let tx = self.shard_cmd_tx.get(&shard_no).map(|r| r.clone());
            let (keys_tx, keys_rx) = oneshot::channel();
            let sent =
                tx.is_some_and(|tx| tx.send(ShardCmd::InsertBatch(entries, keys_tx)).is_ok());
            if sent {
                pending.push((shard_no, ids, keys_rx));
            } else {
                for unique_id in &ids {
                    self.held.release(unique_id);
                }
                first_error.get_or_insert(CommonError::CommonError(format!(
                    "Delay message shard {} cmd channel not found or closed: {} messages not queued",
                    shard_no,
                    ids.len()
                )));
            }
        }

        let manager = self.clone();
        tokio::spawn(async move {
            for (shard_no, ids, keys_rx) in pending {
                match keys_rx.await {
                    Ok(keys) => {
                        for (unique_id, key) in ids.into_iter().zip(keys) {
                            manager.message_key_map.insert(unique_id, (shard_no, key));
                            record_delay_msg_enqueue();
                        }
                    }
                    Err(_) => {
                        error!(
                            "Delay message shard {} stopped before queueing {} messages",
                            shard_no,
                            ids.len()
                        );
                        for unique_id in &ids {
                            manager.held.release(unique_id);
                        }
                    }
                }
            }
        });
        first_error.map_or(Ok(()), Err)
    }

    /// Cancel a previously scheduled delay message by its unique_id.
    /// Removes the entry from the in-memory queue and deletes it from persistent storage.
    pub async fn cancel(&self, unique_id: &str) -> Result<(), CommonError> {
        if !self.remove_from_queue(unique_id).await? {
            debug!(
                "Delay message not found when cancelling, may have already been delivered: unique_id={}",
                unique_id
            );
            return Ok(());
        }

        self.held.release(unique_id);
        // Clean up persistent storage.
        let delay_info = DelayMessageIndexInfo {
            unique_id: unique_id.to_string(),
            ..Default::default()
        };
        delete_delay_index_info(&self.storage_driver_manager, &delay_info).await?;
        delete_delay_message(&self.storage_driver_manager, unique_id).await?;

        debug!("Delay message cancelled: unique_id={}", unique_id);
        Ok(())
    }

    /// Cancels a waiting message, whichever node's queue holds it. The shared index decides
    /// whether it is waiting: returns `Ok(false)` when no message with this id is (never issued,
    /// already delivered, dropped or cancelled).
    ///
    /// The index entry goes first, so the list stops showing the message at once; then the
    /// stored copy. A holder that pops the message later finds neither and drops it.
    pub async fn cancel_waiting(&self, unique_id: &str) -> Result<bool, CommonError> {
        if self.cancelling.insert(unique_id.to_string(), ()).is_some() {
            return Ok(false);
        }
        let _cancelling = CancellingGuard {
            cancelling: &self.cancelling,
            unique_id,
        };
        let Some(delay_info) =
            read_delay_index_info(&self.storage_driver_manager, unique_id).await?
        else {
            return Ok(false);
        };
        delete_delay_index_info(&self.storage_driver_manager, &delay_info).await?;
        self.held.release(unique_id);
        delete_delay_message(&self.storage_driver_manager, unique_id).await?;
        self.remove_from_queue(unique_id).await?;
        debug!(
            "Delay message cancelled: unique_id={}, holder={:?}",
            unique_id, delay_info.holder
        );
        Ok(true)
    }

    /// Cancels a waiting message through the node whose queue holds it, so it leaves that
    /// node's queue and list at once (`cancel_waiting` there). When the holder is this node, or
    /// cannot be reached, the message is cancelled here: a holder that pops it later finds
    /// neither its copy nor its index entry and drops it.
    pub async fn cancel_on_holder(&self, unique_id: &str) -> Result<bool, CommonError> {
        let Some(delay_info) =
            read_delay_index_info(&self.storage_driver_manager, unique_id).await?
        else {
            return Ok(false);
        };
        let holder_addr = delay_info
            .holder
            .filter(|holder| *holder != self.broker_id)
            .and_then(|holder| {
                self.storage_driver_manager
                    .broker_cache
                    .node_lists
                    .get(&holder)
                    .map(|node| node.grpc_addr.clone())
            });
        if let Some(addr) = holder_addr {
            let request = CancelDelayMessageRequest {
                unique_id: unique_id.to_string(),
            };
            match tokio::time::timeout(
                HOLDER_CALL_TIMEOUT,
                broker_cancel_delay_message(&self.client_pool, &[addr.as_str()], request),
            )
            .await
            {
                Ok(Ok(reply)) => return Ok(reply.cancelled),
                Ok(Err(e)) => warn!(
                    "Cancelling delay message {} through its holder {} failed, cancelling it here: {}",
                    unique_id, addr, e
                ),
                Err(_) => warn!(
                    "Cancelling delay message {} through its holder {} timed out, cancelling it here",
                    unique_id, addr
                ),
            }
        }
        self.cancel_waiting(unique_id).await
    }

    /// Every waiting message on every node, read from the shared index.
    pub async fn list_waiting(&self) -> Result<Vec<DelayMessageIndexInfo>, CommonError> {
        read_all_delay_index_info(&self.storage_driver_manager).await
    }

    /// The first `first` messages this node holds in the list's order (all with `None`), and
    /// how many it holds; `None` while this node cannot tell (`HeldMessages::list`).
    pub fn list_held(&self, first: Option<usize>) -> Option<(Vec<DelayMessageIndexInfo>, usize)> {
        self.held.list(first)
    }

    /// As `list_held`, by due second as text, the latest first with `descending`
    /// (`HeldMessages::list_by_due`).
    pub fn list_held_by_due(
        &self,
        first: Option<usize>,
        descending: bool,
    ) -> Option<(Vec<DelayMessageIndexInfo>, usize)> {
        self.held.list_by_due(first, descending)
    }

    /// As `list_held`, in `order`, reading the held set in place (`HeldMessages::list_by`).
    pub fn list_held_by(
        &self,
        first: Option<usize>,
        order: impl Fn(&HeldView, &HeldView) -> std::cmp::Ordering,
    ) -> Option<(Vec<DelayMessageIndexInfo>, usize)> {
        self.held.list_by(first, order)
    }

    /// Removes a message from this node's queue. Returns false when this node does not hold it.
    async fn remove_from_queue(&self, unique_id: &str) -> Result<bool, CommonError> {
        let Some((_, (shard_no, key))) = self.message_key_map.remove(unique_id) else {
            return Ok(false);
        };

        let tx = self
            .shard_cmd_tx
            .get(&shard_no)
            .map(|r| r.clone())
            .ok_or_else(|| {
                CommonError::CommonError(format!(
                    "Delay message shard {} cmd channel not found when cancelling unique_id={}",
                    shard_no, unique_id
                ))
            })?;

        let (done_tx, done_rx) = oneshot::channel();
        tx.send(ShardCmd::Delete(unique_id.to_string(), key, done_tx))
            .map_err(|e| CommonError::CommonError(format!("shard cmd send error: {}", e)))?;

        // Wait until pop thread has actually removed the entry from the DelayQueue.
        let _ = done_rx.await;
        Ok(true)
    }

    /// Hands out publish sequences in increasing order, across restarts too.
    fn next_publish_seq(&self) -> u64 {
        let now = now_nanos() as u64;
        let previous = self
            .publish_seq
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |last| {
                Some(now.max(last + 1))
            })
            .unwrap_or(0);
        now.max(previous + 1)
    }

    /// The shard that queues a message. All ordered messages for one target share a shard, so
    /// the shard sees ties among them together; MQTT and mq9 messages take turns.
    fn shard_for(&self, delay_info: &DelayMessageIndexInfo) -> u32 {
        if is_ordered_protocol(&delay_info.protocol) {
            let mut hasher = DefaultHasher::new();
            delivery_target(delay_info).hash(&mut hasher);
            (hasher.finish() % self.delay_queue_num as u64) as u32
        } else {
            self.incr_no.fetch_add(1, Ordering::Relaxed) % self.delay_queue_num
        }
    }

    /// The clock anchor, taken again if the wall clock has moved more than
    /// `MAX_CLOCK_DRIFT_MS` from it (a step of the system clock), so deadlines follow the wall
    /// clock that due seconds are counted in.
    fn current_anchor(&self) -> (Instant, u64) {
        let (anchor, anchor_ms) = *self
            .clock_anchor
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let expected_ms = anchor_ms.saturating_add(anchor.elapsed().as_millis() as u64);
        if expected_ms.abs_diff(now_millis() as u64) <= MAX_CLOCK_DRIFT_MS {
            return (anchor, anchor_ms);
        }
        let fresh = (Instant::now(), now_millis() as u64);
        *self
            .clock_anchor
            .write()
            .unwrap_or_else(PoisonError::into_inner) = fresh;
        fresh
    }

    /// The instant a message pops, no further ahead than `MAX_QUEUE_WAIT`.
    pub(crate) fn deadline_for(&self, delay_info: &DelayMessageIndexInfo) -> Instant {
        let now = Instant::now();
        let deadline = if is_ordered_protocol(&delay_info.protocol) {
            // From the anchor, so equal due seconds give the same instant.
            let (anchor, anchor_ms) = self.current_anchor();
            let due_ms = delay_info.target_timestamp.saturating_mul(1000);
            if due_ms <= anchor_ms {
                anchor
            } else {
                anchor
                    .checked_add(Duration::from_millis(due_ms - anchor_ms))
                    .unwrap_or(now + MAX_QUEUE_WAIT)
            }
        } else {
            let current_time = now_second();
            let delay_duration = if delay_info.target_timestamp > current_time {
                Duration::from_secs(delay_info.target_timestamp - current_time)
            } else {
                Duration::from_secs(0)
            };
            now.checked_add(delay_duration)
                .unwrap_or(now + MAX_QUEUE_WAIT)
        };
        deadline.min(now + MAX_QUEUE_WAIT)
    }

    /// Starts a run of deliveries to `target`. Returns the run, to be ended with
    /// `end_delivery`, and the end of the target's previous run, which this one waits for.
    pub(crate) fn begin_delivery(&self, target: &str) -> (DeliveryRun, Option<DeliveryDone>) {
        let no = self.delivery_run_no.fetch_add(1, Ordering::Relaxed);
        let (done, done_rx) = oneshot::channel();
        let previous = self
            .delivery_chains
            .insert(target.to_string(), (no, done_rx.shared()))
            .map(|(_, previous)| previous);
        (DeliveryRun { no, done }, previous)
    }

    pub(crate) fn end_delivery(&self, target: &str, run: DeliveryRun) {
        let _ = run.done.send(());
        self.delivery_chains
            .remove_if(target, |_, (no, _)| *no == run.no);
    }

    pub async fn stop(&self) -> Result<(), CommonError> {
        for shard_no in 0..self.delay_queue_num {
            if let Some(stop_send) = self.delay_queue_pop_thread.get(&shard_no) {
                stop_send.send(true)?;
            }
        }

        tokio::time::sleep(Duration::from_millis(100)).await;

        Ok(())
    }

    /// Send delay message to appropriate queue shard via channel — non-blocking, no Mutex.
    /// Awaits the queue Key reply so that a subsequent cancel() will never miss the entry.
    pub async fn send_to_delay_queue(
        &self,
        delay_info: &DelayMessageIndexInfo,
    ) -> Result<(), CommonError> {
        // Held before it is queued: a message already due may be delivered, and released,
        // before the shard answers.
        self.held.hold(delay_info);
        let queued = self.insert_into_shard(delay_info).await;
        if queued.is_err() {
            self.held.release(&delay_info.unique_id);
        }
        queued
    }

    async fn insert_into_shard(
        &self,
        delay_info: &DelayMessageIndexInfo,
    ) -> Result<(), CommonError> {
        let (shard_no, key_rx) = self.send_insert(delay_info)?;
        match key_rx.await {
            Ok(key) => {
                self.message_key_map
                    .insert(delay_info.unique_id.clone(), (shard_no, key));
                Ok(())
            }
            Err(_) => Err(CommonError::CommonError(format!(
                "Pop thread dropped before replying with key: unique_id={}",
                delay_info.unique_id
            ))),
        }
    }

    /// Hands a message to its shard. Returns the shard and where its queue key will come.
    #[allow(clippy::result_large_err)]
    fn send_insert(
        &self,
        delay_info: &DelayMessageIndexInfo,
    ) -> Result<(u32, oneshot::Receiver<delay_queue::Key>), CommonError> {
        let shard_no = self.shard_for(delay_info);

        let tx = self
            .shard_cmd_tx
            .get(&shard_no)
            .map(|r| r.clone())
            .ok_or_else(|| {
                CommonError::CommonError(format!(
                    "Delay message shard {} cmd channel not found: unique_id={}",
                    shard_no, delay_info.unique_id
                ))
            })?;

        let target_instant = self.deadline_for(delay_info);

        let (key_tx, key_rx) = oneshot::channel();
        tx.send(ShardCmd::Insert(delay_info.clone(), target_instant, key_tx))
            .map_err(|e| {
                CommonError::CommonError(format!(
                    "Failed to send Insert cmd to delay message shard {}: unique_id={}, error={}",
                    shard_no, delay_info.unique_id, e
                ))
            })?;
        Ok((shard_no, key_rx))
    }

    /// Re-enqueue a delay message for a retry after a transient delivery failure.
    /// Unlike `send_to_delay_queue`, the delay is the explicit `interval` (the original
    /// target_timestamp is already in the past), and the key is re-registered so the
    /// message stays cancellable.
    pub async fn reenqueue_for_retry(&self, delay_info: DelayMessageIndexInfo, interval: Duration) {
        let shard_no = self.shard_for(&delay_info);

        let Some(tx) = self.shard_cmd_tx.get(&shard_no).map(|r| r.clone()) else {
            error!(
                "Delay retry failed: shard {} cmd channel not found, unique_id={}",
                shard_no, delay_info.unique_id
            );
            return;
        };

        let target_instant = Instant::now() + interval;
        let unique_id = delay_info.unique_id.clone();
        let (key_tx, key_rx) = oneshot::channel();
        if tx
            .send(ShardCmd::Insert(delay_info, target_instant, key_tx))
            .is_err()
        {
            error!(
                "Delay retry failed: shard {} cmd channel closed, unique_id={}",
                shard_no, unique_id
            );
            return;
        }
        if let Ok(key) = key_rx.await {
            self.message_key_map.insert(unique_id, (shard_no, key));
        }
    }

    pub fn add_delay_queue_pop_thread(&self, shard_no: u32, stop_send: broadcast::Sender<bool>) {
        self.delay_queue_pop_thread.insert(shard_no, stop_send);
    }

    #[allow(dead_code)]
    pub(crate) fn is_message_in_queue(&self, unique_id: &str) -> bool {
        self.message_key_map.contains_key(unique_id)
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use common_base::tools::{now_millis, now_second};
    use common_config::config::DelayMessageConfig;
    use grpc_clients::pool::ClientPool;
    use metadata_struct::tenant::DEFAULT_TENANT;
    use storage_adapter::storage::{test_add_topic, test_build_storage_driver_manager};

    fn create_test_delay_info(unique_id: &str, target_timestamp: u64) -> DelayMessageIndexInfo {
        DelayMessageIndexInfo {
            unique_id: unique_id.to_string(),
            tenant: "test_tenant".to_string(),
            target_topic_name: "test_topic".to_string(),
            offset: 12345,
            target_timestamp,
            retry_count: 0,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn test_delay_queue_basic_operations() {
        use tokio_util::time::DelayQueue;
        let mut delay_queue: DelayQueue<DelayMessageIndexInfo> = DelayQueue::new();

        let delay_info = create_test_delay_info("test_1", now_second() + 3600);
        delay_queue.insert_at(delay_info, Instant::now() + Duration::from_secs(3600));

        assert_eq!(delay_queue.len(), 1);
    }

    #[tokio::test]
    async fn test_delay_queue_expired_message() {
        use tokio_util::time::DelayQueue;
        let mut delay_queue: DelayQueue<DelayMessageIndexInfo> = DelayQueue::new();

        let delay_info = create_test_delay_info("expired_test", now_second() - 10);
        delay_queue.insert_at(delay_info, Instant::now());

        assert_eq!(delay_queue.len(), 1);
    }

    #[tokio::test]
    async fn test_delay_queue_multiple_messages() {
        use tokio_util::time::DelayQueue;
        let mut delay_queue: DelayQueue<DelayMessageIndexInfo> = DelayQueue::new();

        for i in 0..5 {
            let delay_info = create_test_delay_info(&format!("test_{}", i), now_second() + 3600);
            delay_queue.insert_at(delay_info, Instant::now() + Duration::from_secs(3600));
        }

        assert_eq!(delay_queue.len(), 5);
    }

    async fn test_manager() -> Arc<DelayMessageManager> {
        let storage = test_build_storage_driver_manager().await.unwrap();
        Arc::new(
            DelayMessageManager::new(
                Arc::new(ClientPool::new(1)),
                storage,
                1,
                DelayMessageConfig::default(),
                1,
            )
            .await
            .unwrap(),
        )
    }

    #[test]
    fn test_parse_delay_seconds() {
        assert_eq!(parse_delay_seconds("5"), Ok(5));
        assert_eq!(parse_delay_seconds("0"), Ok(0));
        assert_eq!(parse_delay_seconds(" 30 "), Ok(30));
        assert_eq!(parse_delay_seconds("18446744073709551615"), Ok(u64::MAX));
        for bad in [
            "",
            " ",
            "abc",
            "5.5",
            "5s",
            "-1",
            "+5",
            "1e3",
            "18446744073709551616",
        ] {
            assert!(parse_delay_seconds(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn test_due_second_is_never_before_the_delay_ends() {
        for delay in [0, 1, 2, 30] {
            let before_ms = now_millis() as u64;
            let due = due_second(delay);
            let after_ms = now_millis() as u64;
            assert!(
                due * 1000 >= before_ms + delay * 1000,
                "delay {delay}: due {due}, published at {before_ms} ms"
            );
            assert!(
                due * 1000 < after_ms + delay * 1000 + 1000,
                "delay {delay}: due {due}, published by {after_ms} ms"
            );
        }
    }

    #[tokio::test]
    async fn test_ordered_deadlines_are_equal_for_equal_due_seconds() {
        let manager = test_manager().await;
        let due = now_second() + 30;
        let mut first = create_test_delay_info("tie-1", due);
        first.protocol = DELAY_PROTOCOL_KAFKA.to_string();
        let first_deadline = manager.deadline_for(&first);
        tokio::time::sleep(Duration::from_millis(20)).await;
        let mut second = create_test_delay_info("tie-2", due);
        second.protocol = DELAY_PROTOCOL_KAFKA.to_string();
        assert_eq!(first_deadline, manager.deadline_for(&second));
        assert_eq!(manager.shard_for(&first), manager.shard_for(&second));
    }

    #[tokio::test]
    async fn test_far_deadlines_are_capped() {
        let manager = test_manager().await;
        let mut far = create_test_delay_info("far", u64::MAX);
        far.protocol = DELAY_PROTOCOL_NATS.to_string();
        assert!(manager.deadline_for(&far) <= Instant::now() + MAX_QUEUE_WAIT);
        let mqtt_far = create_test_delay_info("mqtt-far", now_second() + 400 * 86400);
        assert!(manager.deadline_for(&mqtt_far) <= Instant::now() + MAX_QUEUE_WAIT);
    }

    #[tokio::test]
    async fn test_publish_seq_increases() {
        let manager = test_manager().await;
        let mut last = 0;
        for _ in 0..1000 {
            let seq = manager.next_publish_seq();
            assert!(seq > last);
            last = seq;
        }
    }

    #[tokio::test]
    async fn test_list_and_cancel_waiting() {
        use crate::pop::spawn_delay_message_pop_threads;
        use broker_core::inner_topic::{DELAY_QUEUE_INDEX_TOPIC, DELAY_QUEUE_MESSAGE_TOPIC};
        use common_base::task::TaskSupervisor;

        let manager = test_manager().await;
        test_add_topic(&manager.storage_driver_manager, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&manager.storage_driver_manager, DELAY_QUEUE_INDEX_TOPIC);
        let supervisor = Arc::new(TaskSupervisor::new());
        spawn_delay_message_pop_threads(&manager, &supervisor, 1);

        let due = now_second() + 3600;
        let unique_id = manager
            .send(
                DELAY_PROTOCOL_KAFKA,
                DEFAULT_TENANT,
                "orders",
                Some(2),
                due,
                AdapterWriteRecord::new("orders", b"payload".to_vec()).with_key("k1"),
            )
            .await
            .unwrap();

        let listed = manager.list_waiting().await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].unique_id, unique_id);
        assert_eq!(listed[0].protocol, DELAY_PROTOCOL_KAFKA);
        assert_eq!(listed[0].target_topic_name, "orders");
        assert_eq!(listed[0].partition, Some(2));
        assert_eq!(listed[0].target_timestamp, due);
        assert_eq!(listed[0].holder, Some(1));
        assert_eq!(listed[0].key.as_deref(), Some(b"k1".as_ref()));

        // Held in memory from the publish; listed from memory once recovery has ended.
        assert!(manager.list_held(None).is_none());
        manager.held.set_complete();
        let (held, total) = manager.list_held(Some(10)).unwrap();
        assert_eq!(total, 1);
        assert_eq!(held[0].unique_id, unique_id);
        assert_eq!(held[0].protocol, DELAY_PROTOCOL_KAFKA);
        assert_eq!(held[0].target_topic_name, "orders");
        assert_eq!(held[0].partition, Some(2));
        assert_eq!(held[0].target_timestamp, due);
        assert_eq!(held[0].seq, listed[0].seq);

        // The holder is this node: the cancel is made here.
        assert!(manager.cancel_on_holder(&unique_id).await.unwrap());
        assert!(!manager.is_message_in_queue(&unique_id));
        assert!(manager.list_waiting().await.unwrap().is_empty());
        assert_eq!(manager.list_held(None).unwrap().1, 0);
        assert!(!manager.cancel_on_holder(&unique_id).await.unwrap());
        assert!(!manager.cancel_waiting(&unique_id).await.unwrap());
        assert!(!manager.cancel_waiting("never-issued").await.unwrap());
        manager.stop().await.unwrap();
    }

    #[tokio::test]
    async fn test_save_batch_then_discard_batch() {
        use broker_core::inner_topic::{DELAY_QUEUE_INDEX_TOPIC, DELAY_QUEUE_MESSAGE_TOPIC};

        let manager = test_manager().await;
        test_add_topic(&manager.storage_driver_manager, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&manager.storage_driver_manager, DELAY_QUEUE_INDEX_TOPIC);

        let due = now_second() + 3600;
        let saved = manager
            .save_batch(
                DELAY_PROTOCOL_KAFKA,
                DEFAULT_TENANT,
                "orders",
                Some(0),
                (0..3)
                    .map(|i| {
                        (
                            due,
                            AdapterWriteRecord::new("orders", format!("v{i}").into_bytes())
                                .with_key(format!("k{i}")),
                        )
                    })
                    .collect(),
            )
            .await
            .unwrap();
        assert_eq!(saved.len(), 3);
        assert!(saved.windows(2).all(|w| w[0].seq < w[1].seq));
        assert_eq!(saved[1].key.as_deref(), Some(b"k1".as_ref()));

        let listed: Vec<String> = manager
            .list_waiting()
            .await
            .unwrap()
            .into_iter()
            .map(|info| info.unique_id)
            .collect();
        let ids: Vec<String> = saved.iter().map(|info| info.unique_id.clone()).collect();
        assert_eq!(listed, ids);
        // Saved, not queued.
        assert!(ids.iter().all(|id| !manager.is_message_in_queue(id)));

        manager.discard_batch(&saved).await.unwrap();
        assert!(manager.list_waiting().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_enqueue_batch_queues_and_holds_every_message() {
        use crate::pop::spawn_delay_message_pop_threads;
        use broker_core::inner_topic::{DELAY_QUEUE_INDEX_TOPIC, DELAY_QUEUE_MESSAGE_TOPIC};
        use common_base::task::TaskSupervisor;

        let manager = test_manager().await;
        test_add_topic(&manager.storage_driver_manager, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&manager.storage_driver_manager, DELAY_QUEUE_INDEX_TOPIC);
        let supervisor = Arc::new(TaskSupervisor::new());
        spawn_delay_message_pop_threads(&manager, &supervisor, 1);
        manager.held.set_complete();

        let due = now_second() + 3600;
        let saved = manager
            .save_batch(
                DELAY_PROTOCOL_KAFKA,
                DEFAULT_TENANT,
                "orders",
                Some(1),
                (0..50)
                    .map(|i| {
                        (
                            due + (i % 3),
                            AdapterWriteRecord::new("orders", format!("v{i}").into_bytes()),
                        )
                    })
                    .collect(),
            )
            .await
            .unwrap();
        manager.enqueue_batch(saved.clone()).unwrap();

        // Held at once; in the queue (cancellable by key) once the shard answers.
        assert_eq!(manager.list_held(None).unwrap().1, 50);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !saved
            .iter()
            .all(|info| manager.is_message_in_queue(&info.unique_id))
        {
            assert!(Instant::now() < deadline, "not all queued");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let (held, total) = manager.list_held(Some(5)).unwrap();
        assert_eq!(total, 50);
        let mut expected = saved.clone();
        expected.sort_by_key(|info| (info.target_timestamp, info.seq));
        let expected: Vec<&str> = expected[..5].iter().map(|i| i.unique_id.as_str()).collect();
        let held: Vec<&str> = held.iter().map(|i| i.unique_id.as_str()).collect();
        assert_eq!(held, expected);
        manager.stop().await.unwrap();
    }

    #[tokio::test]
    async fn test_concurrent_cancels_of_one_message_succeed_once() {
        use crate::pop::spawn_delay_message_pop_threads;
        use broker_core::inner_topic::{DELAY_QUEUE_INDEX_TOPIC, DELAY_QUEUE_MESSAGE_TOPIC};
        use common_base::task::TaskSupervisor;

        let manager = test_manager().await;
        test_add_topic(&manager.storage_driver_manager, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&manager.storage_driver_manager, DELAY_QUEUE_INDEX_TOPIC);
        let supervisor = Arc::new(TaskSupervisor::new());
        spawn_delay_message_pop_threads(&manager, &supervisor, 1);

        let unique_id = manager
            .send(
                DELAY_PROTOCOL_NATS,
                DEFAULT_TENANT,
                "subject",
                None,
                now_second() + 3600,
                AdapterWriteRecord::new("subject", b"payload".to_vec()),
            )
            .await
            .unwrap();

        let (first, second) = tokio::join!(
            manager.cancel_waiting(&unique_id),
            manager.cancel_waiting(&unique_id)
        );
        assert_eq!(
            [first.unwrap(), second.unwrap()]
                .iter()
                .filter(|cancelled| **cancelled)
                .count(),
            1
        );
        assert!(manager.list_waiting().await.unwrap().is_empty());
        manager.stop().await.unwrap();
    }

    #[tokio::test]
    async fn test_send_to_delay_queue_requires_shard_channel() {
        let manager = test_manager().await;
        let result = manager
            .send_to_delay_queue(&create_test_delay_info("missing-shard", now_second()))
            .await;
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("cmd channel not found"));
    }

    #[tokio::test]
    async fn test_send_to_delay_queue_reports_dropped_pop_thread() {
        let manager = test_manager().await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        manager.register_shard_cmd_tx(0, tx);
        tokio::spawn(async move {
            if let Some(ShardCmd::Insert(_, _, key_tx)) = rx.recv().await {
                drop(key_tx);
            }
        });
        tokio::task::yield_now().await;

        let result = manager
            .send_to_delay_queue(&create_test_delay_info("dropped-pop", now_second()))
            .await;
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("dropped before replying"));
    }

    #[tokio::test]
    async fn test_cancel_is_idempotent_for_missing_message() {
        let manager = test_manager().await;
        manager.cancel("already-delivered").await.unwrap();
    }

    #[tokio::test]
    async fn test_cancel_removes_queue_and_persistent_records() {
        use crate::pop::spawn_delay_message_pop_threads;
        use broker_core::inner_topic::{DELAY_QUEUE_INDEX_TOPIC, DELAY_QUEUE_MESSAGE_TOPIC};
        use common_base::task::TaskSupervisor;

        let manager = test_manager().await;
        test_add_topic(&manager.storage_driver_manager, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&manager.storage_driver_manager, DELAY_QUEUE_INDEX_TOPIC);
        let supervisor = Arc::new(TaskSupervisor::new());
        spawn_delay_message_pop_threads(&manager, &supervisor, 1);

        let unique_id = manager
            .send(
                DELAY_PROTOCOL_MQTT,
                DEFAULT_TENANT,
                "target",
                None,
                now_second() + 3600,
                AdapterWriteRecord::new("source", b"payload".to_vec()),
            )
            .await
            .unwrap();
        assert!(manager.is_message_in_queue(&unique_id));

        manager.cancel(&unique_id).await.unwrap();
        assert!(!manager.is_message_in_queue(&unique_id));
        let after_message = manager
            .storage_driver_manager
            .read_by_keys(
                DEFAULT_TENANT,
                DELAY_QUEUE_MESSAGE_TOPIC,
                &[unique_id.as_bytes()],
            )
            .await
            .unwrap();
        assert!(after_message
            .get(unique_id.as_bytes())
            .is_none_or(Vec::is_empty));
        manager.stop().await.unwrap();
    }
}
