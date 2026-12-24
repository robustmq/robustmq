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

use std::sync::Arc;

use crate::core::cache::{KafkaCacheManager, SequenceCheck};
use crate::handler::tenant::get_tenant;
use common_base::error::common::CommonError;
use common_config::broker::broker_config;
use delay_message::manager::{
    due_second, parse_delay_seconds, DelayMessageManager, DELAY_HEADER, DELAY_PROTOCOL_KAFKA,
};
use futures_util::future::join_all;
use kafka_protocol::error::ResponseError;
use kafka_protocol::messages::produce_request::{PartitionProduceData, TopicProduceData};
use kafka_protocol::messages::produce_response::{PartitionProduceResponse, TopicProduceResponse};
use kafka_protocol::messages::{ProduceRequest, ProduceResponse};
use kafka_protocol::records::{Record, RecordBatchDecoder};
use metadata_struct::adapter::adapter_read_config::AdapterWriteRespRow;
use metadata_struct::adapter::adapter_record::{AdapterWriteRecord, RecordHeader};
use metadata_struct::topic::Topic;
use protocol::kafka::packet::KafkaPacket;
use storage_adapter::driver::{ArcStorageAdapter, StorageDriverManager};
use tracing::warn;

use crate::core::constants::{
    NO_BASE_OFFSET, NO_LOG_APPEND_TIME, NO_PRODUCER_EPOCH, NO_PRODUCER_ID, PRODUCE_ACKS_NONE,
    VALID_ACKS,
};

pub async fn process_produce(
    sdm: &Arc<StorageDriverManager>,
    cache: &Arc<KafkaCacheManager>,
    delay: &Arc<DelayMessageManager>,
    req: &ProduceRequest,
) -> Option<KafkaPacket> {
    let start = std::time::Instant::now();
    if !VALID_ACKS.contains(&req.acks) {
        common_metrics::kafka::record_kafka_request(
            "produce",
            start.elapsed().as_secs_f64() * 1000.0,
            true,
            0,
        );
        return Some(KafkaPacket::ProduceResponse(produce_error_response(
            req,
            ResponseError::InvalidRequiredAcks,
        )));
    }

    // Transactions aren't implemented (only KIP-98 idempotence is): reject a
    // transactional produce rather than accept it with no atomicity guarantee.
    // Idempotent producers send a null transactional_id and are handled below.
    if req.transactional_id.is_some() {
        common_metrics::kafka::record_kafka_request(
            "produce",
            start.elapsed().as_secs_f64() * 1000.0,
            true,
            0,
        );
        return Some(KafkaPacket::ProduceResponse(produce_error_response(
            req,
            ResponseError::TransactionalIdAuthorizationFailed,
        )));
    }

    let topic_responses = join_all(
        req.topic_data
            .iter()
            .map(|topic_data| produce_to_topic(sdm, cache, delay, topic_data, req.acks)),
    )
    .await;

    if req.acks == PRODUCE_ACKS_NONE {
        common_metrics::kafka::record_kafka_request(
            "produce",
            start.elapsed().as_secs_f64() * 1000.0,
            false,
            0,
        );
        return None;
    }

    let has_error = topic_responses
        .iter()
        .flat_map(|t| t.partition_responses.iter())
        .any(|p| p.error_code != 0);
    let bytes: u64 = req
        .topic_data
        .iter()
        .flat_map(|t| t.partition_data.iter())
        .filter_map(|p| p.records.as_ref())
        .map(|r| r.len() as u64)
        .sum();
    common_metrics::kafka::record_kafka_request(
        "produce",
        start.elapsed().as_secs_f64() * 1000.0,
        has_error,
        bytes,
    );

    Some(KafkaPacket::ProduceResponse(
        ProduceResponse::default().with_responses(topic_responses),
    ))
}

fn produce_partition_error(index: i32, err: ResponseError) -> PartitionProduceResponse {
    PartitionProduceResponse::default()
        .with_index(index)
        .with_error_code(err.code())
        .with_base_offset(NO_BASE_OFFSET)
        .with_log_append_time_ms(NO_LOG_APPEND_TIME)
}

fn produce_partition_ok(index: i32, base_offset: i64) -> PartitionProduceResponse {
    PartitionProduceResponse::default()
        .with_index(index)
        .with_error_code(0)
        .with_base_offset(base_offset)
        .with_log_append_time_ms(NO_LOG_APPEND_TIME)
}

/// Decoded produce payload plus the idempotence identity carried on the batch
/// (each decoded `Record` inherits the batch's producer id / base sequence).
struct DecodedProduce {
    records: Vec<AdapterWriteRecord>,
    producer_id: i64,
    producer_epoch: i16,
    base_sequence: i32,
}

fn decode_produce_records(topic_name: &str, records: &bytes::Bytes) -> Option<DecodedProduce> {
    let mut buf = records.clone();
    let batches = match RecordBatchDecoder::decode_all(&mut buf) {
        Ok(batches) => batches,
        Err(e) => {
            warn!(
                "Kafka Produce failed to decode record batch for {}: {}",
                topic_name, e
            );
            return None;
        }
    };

    let kafka_records: Vec<Record> = batches
        .into_iter()
        .flat_map(|batch| batch.records)
        .collect();
    let (producer_id, producer_epoch, base_sequence) = kafka_records
        .first()
        .map(|r| (r.producer_id, r.producer_epoch, r.sequence))
        .unwrap_or((NO_PRODUCER_ID, NO_PRODUCER_EPOCH, 0));

    Some(DecodedProduce {
        records: kafka_records
            .into_iter()
            .map(|record| adapter_record_from_kafka(topic_name, record))
            .collect(),
        producer_id,
        producer_epoch,
        base_sequence,
    })
}

fn adapter_record_from_kafka(topic_name: &str, record: Record) -> AdapterWriteRecord {
    let mut adapter_record = AdapterWriteRecord::new(topic_name, record.value.unwrap_or_default());

    if let Some(key) = record.key {
        adapter_record = adapter_record.with_key(key);
    }

    let headers: Vec<RecordHeader> = record
        .headers
        .into_iter()
        .map(|(name, value)| RecordHeader {
            name: name.to_string(),
            value: value
                .map(|v| String::from_utf8_lossy(&v).into_owned())
                .unwrap_or_default(),
        })
        .collect();
    if !headers.is_empty() {
        adapter_record = adapter_record.with_header(headers);
    }

    adapter_record
}

/// Takes the `delay` header off each record. Returns each record's delay (`None`: no header),
/// or the reason the first bad value is refused. A record keeps its other headers; one left
/// with none has none, as if it had been produced without the header.
fn take_record_delays(records: &mut [AdapterWriteRecord]) -> Result<Vec<Option<u64>>, String> {
    let mut delays = Vec::with_capacity(records.len());
    for record in records.iter_mut() {
        let mut delay_secs = None;
        let mut emptied = false;
        if let Some(headers) = record.header.as_mut() {
            if headers.iter().any(|h| h.name == DELAY_HEADER) {
                for header in headers.iter().filter(|h| h.name == DELAY_HEADER) {
                    let secs = parse_delay_seconds(&header.value)?;
                    delay_secs.get_or_insert(secs);
                }
                headers.retain(|h| h.name != DELAY_HEADER);
                emptied = headers.is_empty();
            }
        }
        if emptied {
            record.header = None;
        }
        delays.push(delay_secs);
    }
    Ok(delays)
}

/// Writes a batch some of whose records are delayed: those are saved in the delay store (one
/// write of their copies, one of their index entries), the rest are appended now, and only
/// then are the saved ones queued, to be appended to this partition when due. If any part
/// fails, the saved records are deleted before any of them could be delivered, so the batch
/// fails whole.
#[allow(clippy::too_many_arguments)]
async fn write_with_delays(
    driver: &ArcStorageAdapter,
    delay: &Arc<DelayMessageManager>,
    topic_name: &str,
    partition: u32,
    shard_name: &str,
    records: Vec<AdapterWriteRecord>,
    delays: Vec<Option<u64>>,
    acks: i16,
) -> Result<Vec<AdapterWriteRespRow>, CommonError> {
    let mut now_records = Vec::new();
    let mut delayed = Vec::new();
    for (record, delay_secs) in records.into_iter().zip(delays) {
        match delay_secs {
            Some(delay_secs) => delayed.push((due_second(delay_secs), record)),
            None => now_records.push(record),
        }
    }
    let saved = delay
        .save_batch(
            DELAY_PROTOCOL_KAFKA,
            get_tenant(),
            topic_name,
            Some(partition),
            delayed,
        )
        .await?;

    let result = if now_records.is_empty() {
        Ok(Vec::new())
    } else {
        driver.write(shard_name, &now_records, acks as i8).await
    };
    let failed = match &result {
        Ok(rows) => rows.iter().any(|r| r.is_error()),
        Err(_) => true,
    };
    if failed {
        if let Err(e) = delay.discard_batch(&saved).await {
            warn!(
                "Kafka Produce failed to withdraw the {} delayed records of a refused batch: {}",
                saved.len(),
                e
            );
        }
        return result;
    }

    // Saved, so not lost if this fails: the node's next recovery queues what is missing.
    let count = saved.len();
    if let Err(e) = delay.enqueue_batch(saved) {
        warn!(
            "Kafka Produce saved {} delayed records but could not queue them all: {}",
            count, e
        );
    }
    result
}

async fn produce_to_partition(
    driver: &ArcStorageAdapter,
    cache: &Arc<KafkaCacheManager>,
    delay: &Arc<DelayMessageManager>,
    topic: &Topic,
    topic_name: &str,
    partition_data: &PartitionProduceData,
    acks: i16,
) -> PartitionProduceResponse {
    if partition_data.index < 0 || partition_data.index as u32 >= topic.partition {
        return produce_partition_error(
            partition_data.index,
            ResponseError::UnknownTopicOrPartition,
        );
    }

    let Some(records) = &partition_data.records else {
        return produce_partition_ok(partition_data.index, NO_BASE_OFFSET);
    };

    // Reject an oversized batch before decoding/writing it, matching Kafka's
    // max.message.bytes so a giant record can't exhaust memory or the log.
    let max_message_bytes = broker_config().kafka_runtime.max_message_bytes as usize;
    if records.len() > max_message_bytes {
        return produce_partition_error(partition_data.index, ResponseError::MessageTooLarge);
    }

    let Some(mut decoded) = decode_produce_records(topic_name, records) else {
        return produce_partition_error(partition_data.index, ResponseError::CorruptMessage);
    };

    if decoded.records.is_empty() {
        return produce_partition_ok(partition_data.index, NO_BASE_OFFSET);
    }

    // A `delay` header holds a record back. One bad value refuses the whole batch before
    // anything is appended or the producer's sequence moves.
    let delays = match take_record_delays(&mut decoded.records) {
        Ok(delays) => delays,
        Err(reason) => {
            warn!(
                "Kafka Produce refused for {}[{}]: {}",
                topic_name, partition_data.index, reason
            );
            return produce_partition_error(partition_data.index, ResponseError::InvalidRecord);
        }
    };

    // Shard for this partition was already resolved once at the topic level
    // (see `produce_to_topic`), so no per-partition topic/driver lookup here.
    let Some(shard_name) = topic.storage_name_list.get(&(partition_data.index as u32)) else {
        return produce_partition_error(
            partition_data.index,
            ResponseError::UnknownTopicOrPartition,
        );
    };

    // Idempotent producers (producer_id >= 0) tag each batch with a base
    // sequence; dedup exact retries and reject gaps so a resend can't create
    // duplicate records. Non-idempotent produce (producer_id < 0) skips this.
    let idempotent = decoded.producer_id >= 0;
    if idempotent {
        match cache.check_producer_sequence(
            decoded.producer_id,
            decoded.producer_epoch,
            shard_name,
            decoded.base_sequence,
        ) {
            SequenceCheck::Accept => {}
            SequenceCheck::Duplicate(base_offset) => {
                return produce_partition_ok(partition_data.index, base_offset);
            }
            SequenceCheck::OutOfOrder => {
                return produce_partition_error(
                    partition_data.index,
                    ResponseError::OutOfOrderSequenceNumber,
                );
            }
            SequenceCheck::Fenced => {
                return produce_partition_error(
                    partition_data.index,
                    ResponseError::InvalidProducerEpoch,
                );
            }
        }
    }

    let batch_len = decoded.records.len();
    let result = if delays.iter().all(Option::is_none) {
        driver.write(shard_name, &decoded.records, acks as i8).await
    } else {
        write_with_delays(
            driver,
            delay,
            topic_name,
            partition_data.index as u32,
            shard_name,
            decoded.records,
            delays,
            acks,
        )
        .await
    };

    if idempotent {
        if let Ok(rows) = &result {
            if !rows.iter().any(|r| r.is_error()) {
                // A batch whose records are all delayed appends nothing yet, but its
                // sequence numbers are spent all the same.
                let base_offset = rows.first().map_or(NO_BASE_OFFSET, |r| r.offset as i64);
                let last_seq = decoded.base_sequence + batch_len as i32 - 1;
                cache.record_producer_sequence(
                    decoded.producer_id,
                    decoded.producer_epoch,
                    shard_name,
                    decoded.base_sequence,
                    last_seq,
                    base_offset,
                );
            }
        }
    }

    build_produce_response(topic_name, partition_data.index, result)
}

fn build_produce_response(
    topic_name: &str,
    index: i32,
    result: Result<Vec<AdapterWriteRespRow>, CommonError>,
) -> PartitionProduceResponse {
    match result {
        Ok(rows) => {
            if let Some(failed) = rows.iter().find(|r| r.is_error()) {
                let error_info = failed.error_info();
                warn!(
                    "Kafka Produce partial write failure for {}[{}]: {}",
                    topic_name, index, error_info
                );
                return produce_partition_error(
                    index,
                    classify_write_error(&CommonError::CommonError(error_info)),
                );
            }
            let base_offset = rows.first().map_or(NO_BASE_OFFSET, |r| r.offset as i64);
            produce_partition_ok(index, base_offset)
        }
        Err(e) => {
            warn!(
                "Kafka Produce write failed for {}[{}]: {}",
                topic_name, index, e
            );
            produce_partition_error(index, classify_write_error(&e))
        }
    }
}

/// `resolve_topic_driver` above already confirmed the topic exists in this
/// broker's cache, but the underlying shard/segment is populated by a
/// *separate* async cache-update broadcast that can lag behind it on a
/// freshly created topic — a Produce landing on this broker can race ahead
/// of that broadcast and hit `ShardNotExist`/`SegmentNotExist`/
/// `NotAvailableSegments` even though the topic is genuinely about to be (or
/// already is) ready. That's a transient condition, not a real failure, so
/// it must map to a *retriable* Kafka error — real Kafka clients only retry
/// automatically (respecting `retries`/`delivery.timeout.ms`) for error codes
/// marked retriable in the protocol; `UnknownServerError` is not one of
/// those, so misclassifying this as `UnknownServerError` turns a
/// self-resolving race into a hard failure the producer never recovers from.
fn classify_write_error(e: &CommonError) -> ResponseError {
    let msg = e.to_string();
    if msg.contains("does not exist") || msg.contains("No Segment is available") {
        ResponseError::UnknownTopicOrPartition
    } else {
        ResponseError::UnknownServerError
    }
}

async fn produce_to_topic(
    sdm: &Arc<StorageDriverManager>,
    cache: &Arc<KafkaCacheManager>,
    delay: &Arc<DelayMessageManager>,
    topic_data: &TopicProduceData,
    acks: i16,
) -> TopicProduceResponse {
    let topic_name = topic_data.name.to_string();

    // Resolve the topic and its storage driver once per topic (not once per
    // partition): both `get_topic_by_name` (clones the whole `Topic`,
    // including its per-partition shard-name map) and driver lookup are not
    // free, and every partition in this request shares the same topic.
    let Ok((topic, driver)) = sdm.resolve_topic_driver(get_tenant(), &topic_name).await else {
        let partitions = topic_data
            .partition_data
            .iter()
            .map(|p| produce_partition_error(p.index, ResponseError::UnknownTopicOrPartition))
            .collect();
        return TopicProduceResponse::default()
            .with_name(topic_data.name.clone())
            .with_partition_responses(partitions);
    };

    // Partitions are independent shards, so write them concurrently instead
    // of one at a time.
    let partitions = join_all(
        topic_data
            .partition_data
            .iter()
            .map(|p| produce_to_partition(&driver, cache, delay, &topic, &topic_name, p, acks)),
    )
    .await;

    TopicProduceResponse::default()
        .with_name(topic_data.name.clone())
        .with_partition_responses(partitions)
}

/// Reject every partition in the request with the same error, without
/// touching storage (used for request-level validation failures like a bad
/// `acks` value or an unsupported transactional produce).
fn produce_error_response(req: &ProduceRequest, err: ResponseError) -> ProduceResponse {
    let topic_responses = req
        .topic_data
        .iter()
        .map(|topic_data| {
            let partitions = topic_data
                .partition_data
                .iter()
                .map(|p| produce_partition_error(p.index, err))
                .collect();
            TopicProduceResponse::default()
                .with_name(topic_data.name.clone())
                .with_partition_responses(partitions)
        })
        .collect();
    ProduceResponse::default().with_responses(topic_responses)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::constants::{NO_PRODUCER_EPOCH, NO_PRODUCER_ID};
    use kafka_protocol::records::{
        Compression, RecordBatchEncoder, RecordEncodeOptions, TimestampType,
    };

    #[test]
    fn build_produce_response_uses_first_row_as_base_offset() {
        let rows = vec![
            AdapterWriteRespRow {
                offset: 10,
                ..Default::default()
            },
            AdapterWriteRespRow {
                offset: 11,
                ..Default::default()
            },
        ];
        let resp = build_produce_response("t", 0, Ok(rows));
        assert_eq!(resp.error_code, 0);
        assert_eq!(resp.base_offset, 10);
        assert_eq!(resp.log_append_time_ms, NO_LOG_APPEND_TIME);
    }

    #[test]
    fn build_produce_response_reports_error_when_any_row_failed() {
        let rows = vec![
            AdapterWriteRespRow {
                offset: 10,
                ..Default::default()
            },
            AdapterWriteRespRow {
                offset: 11,
                error: Some("boom".to_string()),
                ..Default::default()
            },
        ];
        let resp = build_produce_response("t", 0, Ok(rows));
        assert_eq!(resp.error_code, ResponseError::UnknownServerError.code());
        assert_eq!(resp.base_offset, NO_BASE_OFFSET);
    }

    #[test]
    fn build_produce_response_reports_error_on_write_failure() {
        let resp = build_produce_response(
            "t",
            0,
            Err(CommonError::CommonError("write failed".to_string())),
        );
        assert_eq!(resp.error_code, ResponseError::UnknownServerError.code());
        assert_eq!(resp.base_offset, NO_BASE_OFFSET);
    }

    fn produce_request_with_one_partition(acks: i16) -> ProduceRequest {
        use kafka_protocol::messages::TopicName;
        use kafka_protocol::protocol::StrBytes;

        ProduceRequest::default()
            .with_acks(acks)
            .with_topic_data(vec![TopicProduceData::default()
                .with_name(TopicName(StrBytes::from_static_str("t")))
                .with_partition_data(
                    vec![PartitionProduceData::default().with_index(0)],
                )])
    }

    #[test]
    fn produce_error_response_applies_error_to_every_partition() {
        let req = produce_request_with_one_partition(2);
        let resp = produce_error_response(&req, ResponseError::InvalidRequiredAcks);
        assert_eq!(resp.responses.len(), 1);
        let partition = &resp.responses[0].partition_responses[0];
        assert_eq!(
            partition.error_code,
            ResponseError::InvalidRequiredAcks.code()
        );
    }

    #[test]
    fn adapter_record_from_kafka_carries_key_value_and_headers() {
        use kafka_protocol::indexmap::IndexMap;
        use kafka_protocol::protocol::StrBytes;

        let mut headers = IndexMap::new();
        headers.insert(
            StrBytes::from_static_str("x-trace"),
            Some(bytes::Bytes::from_static(b"abc")),
        );

        let record = Record {
            transactional: false,
            control: false,
            partition_leader_epoch: 0,
            producer_id: NO_PRODUCER_ID,
            producer_epoch: NO_PRODUCER_EPOCH,
            timestamp_type: TimestampType::Creation,
            offset: 0,
            sequence: 0,
            timestamp: 0,
            key: Some(bytes::Bytes::from_static(b"\xff\x00binary-key")),
            value: Some(bytes::Bytes::from_static(b"payload")),
            headers,
        };

        let adapter_record = adapter_record_from_kafka("my-topic", record);
        assert_eq!(adapter_record.topic, "my-topic");
        assert_eq!(adapter_record.data.as_ref(), b"payload");
        assert_eq!(
            adapter_record.key(),
            Some(b"\xff\x00binary-key".as_ref()),
            "binary keys must round-trip losslessly"
        );
        assert_eq!(adapter_record.header().len(), 1);
        assert_eq!(adapter_record.header()[0].name, "x-trace");
        assert_eq!(adapter_record.header()[0].value, "abc");
    }

    #[test]
    fn decode_produce_records_round_trips_a_batch() {
        let records = [
            Record {
                transactional: false,
                control: false,
                partition_leader_epoch: 0,
                producer_id: NO_PRODUCER_ID,
                producer_epoch: NO_PRODUCER_EPOCH,
                timestamp_type: TimestampType::Creation,
                offset: 0,
                sequence: 0,
                timestamp: 0,
                key: None,
                value: Some(bytes::Bytes::from_static(b"one")),
                headers: Default::default(),
            },
            Record {
                transactional: false,
                control: false,
                partition_leader_epoch: 0,
                producer_id: NO_PRODUCER_ID,
                producer_epoch: NO_PRODUCER_EPOCH,
                timestamp_type: TimestampType::Creation,
                offset: 1,
                sequence: 1,
                timestamp: 0,
                key: Some(bytes::Bytes::from_static(b"k")),
                value: Some(bytes::Bytes::from_static(b"two")),
                headers: Default::default(),
            },
        ];

        let mut buf = bytes::BytesMut::new();
        let opts = RecordEncodeOptions {
            version: 2,
            compression: Compression::None,
        };
        RecordBatchEncoder::encode(&mut buf, records.iter(), &opts).unwrap();

        let decoded = decode_produce_records("my-topic", &buf.freeze()).unwrap();
        assert_eq!(decoded.records.len(), 2);
        assert_eq!(decoded.records[0].data.as_ref(), b"one");
        assert_eq!(decoded.records[0].key(), None);
        assert_eq!(decoded.records[1].data.as_ref(), b"two");
        assert_eq!(decoded.records[1].key(), Some(b"k".as_ref()));
    }

    #[test]
    fn decode_produce_records_decompresses_every_codec() {
        let records = [
            Record {
                transactional: false,
                control: false,
                partition_leader_epoch: 0,
                producer_id: NO_PRODUCER_ID,
                producer_epoch: NO_PRODUCER_EPOCH,
                timestamp_type: TimestampType::Creation,
                offset: 0,
                sequence: 0,
                timestamp: 0,
                key: None,
                value: Some(bytes::Bytes::from_static(b"one")),
                headers: Default::default(),
            },
            Record {
                transactional: false,
                control: false,
                partition_leader_epoch: 0,
                producer_id: NO_PRODUCER_ID,
                producer_epoch: NO_PRODUCER_EPOCH,
                timestamp_type: TimestampType::Creation,
                offset: 1,
                sequence: 1,
                timestamp: 0,
                key: None,
                value: Some(bytes::Bytes::from_static(b"two")),
                headers: Default::default(),
            },
        ];

        for codec in [
            Compression::Gzip,
            Compression::Snappy,
            Compression::Lz4,
            Compression::Zstd,
        ] {
            let mut buf = bytes::BytesMut::new();
            let opts = RecordEncodeOptions {
                version: 2,
                compression: codec,
            };
            RecordBatchEncoder::encode(&mut buf, records.iter(), &opts).unwrap();

            let decoded = decode_produce_records("my-topic", &buf.freeze())
                .unwrap_or_else(|| panic!("failed to decode {codec:?} batch"));
            assert_eq!(decoded.records.len(), 2, "{codec:?}");
            assert_eq!(decoded.records[0].data.as_ref(), b"one", "{codec:?}");
            assert_eq!(decoded.records[1].data.as_ref(), b"two", "{codec:?}");
        }
    }

    #[test]
    fn decode_produce_records_rejects_garbage() {
        let garbage = bytes::Bytes::from_static(b"not a valid record batch");
        assert!(decode_produce_records("my-topic", &garbage).is_none());
    }

    fn record_with_headers(headers: &[(&str, &str)]) -> AdapterWriteRecord {
        let record = AdapterWriteRecord::new("t", b"v".to_vec());
        if headers.is_empty() {
            return record;
        }
        record.with_header(
            headers
                .iter()
                .map(|(name, value)| RecordHeader {
                    name: name.to_string(),
                    value: value.to_string(),
                })
                .collect(),
        )
    }

    #[test]
    fn take_record_delays_strips_the_header_and_reads_each_record() {
        let mut records = vec![
            record_with_headers(&[("delay", "5")]),
            record_with_headers(&[("trace", "a")]),
            record_with_headers(&[("trace", "b"), ("delay", "0"), ("x", "")]),
            record_with_headers(&[]),
        ];
        let delays = take_record_delays(&mut records).unwrap();
        assert_eq!(delays, vec![Some(5), None, Some(0), None]);
        assert!(records[0].header.is_none());
        assert_eq!(records[1].header().len(), 1);
        let names: Vec<&str> = records[2]
            .header()
            .iter()
            .map(|h| h.name.as_str())
            .collect();
        assert_eq!(names, vec!["trace", "x"]);
        assert!(records[3].header.is_none());
    }

    #[test]
    fn take_record_delays_refuses_a_batch_with_one_bad_value() {
        for bad in ["abc", "", "5.5", "5s", "-1"] {
            let mut records = vec![
                record_with_headers(&[("delay", "5")]),
                record_with_headers(&[("delay", bad)]),
            ];
            assert!(
                take_record_delays(&mut records).is_err(),
                "{bad:?} accepted"
            );
        }
    }
}
