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

use broker_core::inner_topic::{DELAY_QUEUE_INDEX_TOPIC, DELAY_QUEUE_MESSAGE_TOPIC};
use common_base::error::common::CommonError;
use common_base::utils::serialize::{deserialize, serialize};
use metadata_struct::adapter::adapter_read_config::AdapterReadConfig;
use metadata_struct::adapter::adapter_record::AdapterWriteRecord;
use metadata_struct::delay_info::DelayMessageIndexInfo;
use metadata_struct::storage::record::StorageRecord;
use metadata_struct::tenant::DEFAULT_TENANT;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use storage_adapter::driver::StorageDriverManager;
use tracing::{debug, error, warn};

/// The index entry as brokers saved it before it named its protocol and holder.
#[derive(Deserialize)]
struct LegacyDelayMessageIndexInfo {
    unique_id: String,
    tenant: String,
    target_topic_name: String,
    offset: u64,
    target_timestamp: u64,
    retry_count: u32,
}

/// Decodes an index entry, including one saved in the older layout.
#[allow(clippy::result_large_err)]
pub fn decode_delay_index_info(data: &[u8]) -> Result<DelayMessageIndexInfo, CommonError> {
    match deserialize::<DelayMessageIndexInfo>(data) {
        Ok(info) => Ok(info),
        Err(e) => match deserialize::<LegacyDelayMessageIndexInfo>(data) {
            Ok(legacy) => Ok(DelayMessageIndexInfo {
                unique_id: legacy.unique_id,
                tenant: legacy.tenant,
                target_topic_name: legacy.target_topic_name,
                offset: legacy.offset,
                target_timestamp: legacy.target_timestamp,
                retry_count: legacy.retry_count,
                ..Default::default()
            }),
            Err(_) => Err(e),
        },
    }
}

/// The index entry of a waiting message, if there is one.
pub(crate) async fn read_delay_index_info(
    storage_driver_manager: &Arc<StorageDriverManager>,
    unique_id: &str,
) -> Result<Option<DelayMessageIndexInfo>, CommonError> {
    let records = storage_driver_manager
        .read_by_keys(
            DEFAULT_TENANT,
            DELAY_QUEUE_INDEX_TOPIC,
            &[unique_id.as_bytes()],
        )
        .await?
        .remove(unique_id.as_bytes())
        .unwrap_or_default();

    let mut found: Option<DelayMessageIndexInfo> = None;
    for record in records {
        let info = decode_delay_index_info(&record.data)?;
        if found
            .as_ref()
            .is_none_or(|f| info.retry_count > f.retry_count)
        {
            found = Some(info);
        }
    }
    Ok(found)
}

/// How often a read of the whole index is tried before it fails, one second apart: just after
/// a node starts, the index partitions' leaders may not answer yet.
const INDEX_READ_ATTEMPTS: u32 = 3;

/// Every waiting message's index entry, on every node: the index topic is shared by the
/// cluster. A retry saves the entry again, possibly in another partition, so one id can be
/// read twice for a moment; the entry with the most retries is kept. Sorted by due second,
/// then publish order, then id, so the same index always gives the same order.
pub(crate) async fn read_all_delay_index_info(
    storage_driver_manager: &Arc<StorageDriverManager>,
) -> Result<Vec<DelayMessageIndexInfo>, CommonError> {
    let read_config = AdapterReadConfig {
        max_record_num: 1000,
        max_size: 10 * 1024 * 1024,
    };
    let mut offsets: HashMap<String, u64> = HashMap::new();
    let mut entries: HashMap<String, DelayMessageIndexInfo> = HashMap::new();
    loop {
        let mut attempt = 1;
        let records = loop {
            match storage_driver_manager
                .read_by_offset(
                    DEFAULT_TENANT,
                    DELAY_QUEUE_INDEX_TOPIC,
                    &offsets,
                    &read_config,
                )
                .await
            {
                Ok(records) => break records,
                Err(e) if attempt < INDEX_READ_ATTEMPTS => {
                    warn!(
                        "Reading {} failed (attempt {}/{}): {}",
                        DELAY_QUEUE_INDEX_TOPIC, attempt, INDEX_READ_ATTEMPTS, e
                    );
                    attempt += 1;
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                Err(e) => return Err(e),
            }
        };
        if records.is_empty() {
            break;
        }
        for record in &records {
            let next = offsets
                .get(&record.metadata.shard)
                .copied()
                .unwrap_or(0)
                .max(record.metadata.offset + 1);
            offsets.insert(record.metadata.shard.clone(), next);

            let info = match decode_delay_index_info(&record.data) {
                Ok(info) => info,
                Err(e) => {
                    error!(
                        "Failed to decode delay index at shard={}, offset={}: {}",
                        record.metadata.shard, record.metadata.offset, e
                    );
                    continue;
                }
            };
            match entries.get(&info.unique_id) {
                Some(kept) if kept.retry_count >= info.retry_count => {}
                _ => {
                    entries.insert(info.unique_id.clone(), info);
                }
            }
        }
    }
    let mut entries: Vec<DelayMessageIndexInfo> = entries.into_values().collect();
    entries.sort_by(|a, b| {
        (a.target_timestamp, a.seq, &a.unique_id).cmp(&(b.target_timestamp, b.seq, &b.unique_id))
    });
    Ok(entries)
}

pub(crate) async fn save_delay_message(
    storage_driver_manager: &Arc<StorageDriverManager>,
    delay_message_id: &str,
    mut data: AdapterWriteRecord,
    acks: i8,
) -> Result<u64, CommonError> {
    data.key = Some(delay_message_id.to_string().into());
    let result = storage_driver_manager
        .write(DEFAULT_TENANT, DELAY_QUEUE_MESSAGE_TOPIC, &[data], acks)
        .await?;

    let resp = if let Some(row) = result.first() {
        row
    } else {
        return Err(CommonError::CommonError(format!(
            "Write response is empty when saving delay message to topic '{}'",
            DELAY_QUEUE_MESSAGE_TOPIC
        )));
    };

    if resp.is_error() {
        return Err(CommonError::CommonError(resp.error_info()));
    }

    debug!(
        "Delay message persisted to shard {} at offset {}",
        DELAY_QUEUE_MESSAGE_TOPIC, resp.offset
    );

    Ok(resp.offset)
}

/// Saves several messages' copies with one write, keyed by their ids (in the same order).
/// Returns each copy's offset.
pub(crate) async fn save_delay_messages(
    storage_driver_manager: &Arc<StorageDriverManager>,
    records: Vec<(String, AdapterWriteRecord)>,
    acks: i8,
) -> Result<Vec<u64>, CommonError> {
    let count = records.len();
    let data: Vec<AdapterWriteRecord> = records
        .into_iter()
        .map(|(id, mut data)| {
            data.key = Some(id.into());
            data
        })
        .collect();
    let rows = storage_driver_manager
        .write(DEFAULT_TENANT, DELAY_QUEUE_MESSAGE_TOPIC, &data, acks)
        .await?;
    if rows.len() != count {
        return Err(CommonError::CommonError(format!(
            "Saving {} delay messages to topic '{}' answered {} rows",
            count,
            DELAY_QUEUE_MESSAGE_TOPIC,
            rows.len()
        )));
    }
    let mut offsets = Vec::with_capacity(count);
    for row in &rows {
        if row.is_error() {
            return Err(CommonError::CommonError(row.error_info()));
        }
        offsets.push(row.offset);
    }
    Ok(offsets)
}

/// The index entries of several messages, as records for `save_delay_index_records`.
#[allow(clippy::result_large_err)]
pub(crate) fn delay_index_records(
    delay_infos: &[DelayMessageIndexInfo],
) -> Result<Vec<AdapterWriteRecord>, CommonError> {
    let mut records = Vec::with_capacity(delay_infos.len());
    for delay_info in delay_infos {
        records.push(
            AdapterWriteRecord::new(DELAY_QUEUE_INDEX_TOPIC, serialize(delay_info)?)
                .with_key(delay_info.unique_id.clone()),
        );
    }
    Ok(records)
}

/// Saves several index entries (`delay_index_records`) with one write.
pub(crate) async fn save_delay_index_records(
    storage_driver_manager: &Arc<StorageDriverManager>,
    records: Vec<AdapterWriteRecord>,
    acks: i8,
) -> Result<(), CommonError> {
    let rows = storage_driver_manager
        .write(DEFAULT_TENANT, DELAY_QUEUE_INDEX_TOPIC, &records, acks)
        .await?;
    if rows.len() != records.len() {
        return Err(CommonError::CommonError(format!(
            "Saving {} delay index entries answered {} rows",
            records.len(),
            rows.len()
        )));
    }
    if let Some(row) = rows.iter().find(|row| row.is_error()) {
        return Err(CommonError::CommonError(row.error_info()));
    }
    Ok(())
}

pub(crate) async fn delete_delay_message(
    storage_driver_manager: &Arc<StorageDriverManager>,
    unique_id: &str,
) -> Result<(), CommonError> {
    storage_driver_manager
        .delete_by_keys(
            DEFAULT_TENANT,
            DELAY_QUEUE_MESSAGE_TOPIC,
            &[unique_id.as_bytes()],
        )
        .await?;
    debug!(
        "Deleted delay message: shard={}, unique_id={}",
        DELAY_QUEUE_MESSAGE_TOPIC, unique_id
    );
    Ok(())
}

pub async fn save_delay_index_info(
    storage_driver_manager: &Arc<StorageDriverManager>,
    delay_info: &DelayMessageIndexInfo,
    acks: i8,
) -> Result<(), CommonError> {
    let data = serialize(&delay_info)?;
    let record = AdapterWriteRecord::new(DELAY_QUEUE_INDEX_TOPIC, data)
        .with_key(delay_info.unique_id.clone());

    let result = storage_driver_manager
        .write(DEFAULT_TENANT, DELAY_QUEUE_INDEX_TOPIC, &[record], acks)
        .await?;

    let resp = if let Some(row) = result.first() {
        row
    } else {
        return Err(CommonError::CommonError(format!(
            "Write response is empty when saving delay index info (unique_id={}) to topic '{}'",
            delay_info.unique_id, DELAY_QUEUE_INDEX_TOPIC
        )));
    };

    if resp.is_error() {
        return Err(CommonError::CommonError(resp.error_info()));
    }
    Ok(())
}

/// The stored copies of several waiting messages, by id.
pub(crate) async fn read_delay_messages(
    storage_driver_manager: &Arc<StorageDriverManager>,
    unique_ids: &[&str],
) -> Result<HashMap<Vec<u8>, Vec<StorageRecord>>, CommonError> {
    let keys: Vec<&[u8]> = unique_ids.iter().map(|id| id.as_bytes()).collect();
    storage_driver_manager
        .read_by_keys(DEFAULT_TENANT, DELAY_QUEUE_MESSAGE_TOPIC, &keys)
        .await
}

/// Deletes delivered messages: their index entries first, then their stored copies.
pub(crate) async fn delete_delay_entries(
    storage_driver_manager: &Arc<StorageDriverManager>,
    unique_ids: &[&str],
) -> Result<(), CommonError> {
    let keys: Vec<&[u8]> = unique_ids.iter().map(|id| id.as_bytes()).collect();
    storage_driver_manager
        .delete_by_keys(DEFAULT_TENANT, DELAY_QUEUE_INDEX_TOPIC, &keys)
        .await?;
    storage_driver_manager
        .delete_by_keys(DEFAULT_TENANT, DELAY_QUEUE_MESSAGE_TOPIC, &keys)
        .await?;
    debug!("Deleted {} delivered delay messages", unique_ids.len());
    Ok(())
}

pub(crate) async fn delete_delay_index_info(
    storage_driver_manager: &Arc<StorageDriverManager>,
    delay_info: &DelayMessageIndexInfo,
) -> Result<(), CommonError> {
    storage_driver_manager
        .delete_by_keys(
            DEFAULT_TENANT,
            DELAY_QUEUE_INDEX_TOPIC,
            &[delay_info.unique_id.as_bytes()],
        )
        .await?;
    debug!(
        "Deleted delay index info: unique_id={}",
        delay_info.unique_id
    );
    Ok(())
}

#[cfg(test)]
mod test {
    use super::*;
    use broker_core::inner_topic::{DELAY_QUEUE_INDEX_TOPIC, DELAY_QUEUE_MESSAGE_TOPIC};
    use metadata_struct::adapter::adapter_record::AdapterWriteRecord;
    use storage_adapter::storage::{test_add_topic, test_build_storage_driver_manager};

    fn delay_info(unique_id: &str) -> DelayMessageIndexInfo {
        DelayMessageIndexInfo {
            unique_id: unique_id.to_string(),
            tenant: DEFAULT_TENANT.to_string(),
            target_topic_name: "target".to_string(),
            offset: 0,
            target_timestamp: 42,
            retry_count: 0,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn reads_the_whole_index_in_due_then_publish_order() {
        let storage = test_build_storage_driver_manager().await.unwrap();
        test_add_topic(&storage, DELAY_QUEUE_INDEX_TOPIC);

        for (id, due, seq) in [("c", 50, 1), ("a", 40, 9), ("d", 50, 0), ("b", 40, 9)] {
            let info = DelayMessageIndexInfo {
                target_timestamp: due,
                seq,
                ..delay_info(id)
            };
            save_delay_index_info(&storage, &info, 1).await.unwrap();
        }
        for _ in 0..3 {
            let ids: Vec<String> = read_all_delay_index_info(&storage)
                .await
                .unwrap()
                .into_iter()
                .map(|info| info.unique_id)
                .collect();
            assert_eq!(ids, vec!["a", "b", "d", "c"]);
        }
    }

    #[tokio::test]
    async fn saves_and_deletes_delay_message_and_index() {
        let storage = test_build_storage_driver_manager().await.unwrap();
        test_add_topic(&storage, DELAY_QUEUE_MESSAGE_TOPIC);
        test_add_topic(&storage, DELAY_QUEUE_INDEX_TOPIC);

        let unique_id = "delay-storage-roundtrip";
        let _offset = save_delay_message(
            &storage,
            unique_id,
            AdapterWriteRecord::new("source", b"payload".to_vec()),
            1,
        )
        .await
        .unwrap();

        let info = delay_info(unique_id);
        save_delay_index_info(&storage, &info, 1).await.unwrap();

        let message = storage
            .read_by_keys(
                DEFAULT_TENANT,
                DELAY_QUEUE_MESSAGE_TOPIC,
                &[unique_id.as_bytes()],
            )
            .await
            .unwrap();
        assert_eq!(message.get(unique_id.as_bytes()).unwrap().len(), 1);
        let index = storage
            .read_by_keys(
                DEFAULT_TENANT,
                DELAY_QUEUE_INDEX_TOPIC,
                &[unique_id.as_bytes()],
            )
            .await
            .unwrap();
        assert_eq!(index.get(unique_id.as_bytes()).unwrap().len(), 1);

        delete_delay_index_info(&storage, &info).await.unwrap();
        delete_delay_message(&storage, unique_id).await.unwrap();
        let after_message = storage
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
        let after_index = storage
            .read_by_keys(
                DEFAULT_TENANT,
                DELAY_QUEUE_INDEX_TOPIC,
                &[unique_id.as_bytes()],
            )
            .await
            .unwrap();
        assert!(after_index
            .get(unique_id.as_bytes())
            .is_none_or(Vec::is_empty));
    }

    #[test]
    fn decodes_index_entries_saved_in_the_older_layout() {
        #[derive(serde::Serialize)]
        struct OlderLayout {
            unique_id: String,
            tenant: String,
            target_topic_name: String,
            offset: u64,
            target_timestamp: u64,
            retry_count: u32,
        }
        let older = serialize(&OlderLayout {
            unique_id: "older".to_string(),
            tenant: DEFAULT_TENANT.to_string(),
            target_topic_name: "/x/y".to_string(),
            offset: 5,
            target_timestamp: 42,
            retry_count: 1,
        })
        .unwrap();
        let info = decode_delay_index_info(&older).unwrap();
        assert_eq!(info.unique_id, "older");
        assert_eq!(info.target_topic_name, "/x/y");
        assert_eq!(info.target_timestamp, 42);
        assert_eq!(info.retry_count, 1);
        assert!(info.holder.is_none());
        assert!(info.protocol.is_empty());

        let current = DelayMessageIndexInfo {
            unique_id: "current".to_string(),
            protocol: "nats".to_string(),
            holder: Some(3),
            partition: Some(2),
            key: Some(b"k".to_vec()),
            seq: 9,
            ..Default::default()
        };
        let back = decode_delay_index_info(&serialize(&current).unwrap()).unwrap();
        assert_eq!(back.protocol, "nats");
        assert_eq!(back.holder, Some(3));
        assert_eq!(back.partition, Some(2));
        assert_eq!(back.key.as_deref(), Some(b"k".as_ref()));
        assert_eq!(back.seq, 9);
        assert!(decode_delay_index_info(&[1, 2, 3]).is_err());
    }

    #[tokio::test]
    async fn saving_delay_message_requires_registered_topic() {
        let storage = test_build_storage_driver_manager().await.unwrap();
        let result = save_delay_message(
            &storage,
            "missing-topic",
            AdapterWriteRecord::new("source", b"payload".to_vec()),
            1,
        )
        .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn saving_delay_index_requires_registered_topic() {
        let storage = test_build_storage_driver_manager().await.unwrap();
        let result = save_delay_index_info(&storage, &delay_info("missing-index-topic"), 1).await;
        assert!(result.is_err());
    }
}
