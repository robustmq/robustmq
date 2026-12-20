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

//! High-concurrency MQTT write + concurrent Kafka consume load test.
//!
//! Creates a multi-partition topic, drives several paho MQTT publishers
//! concurrently (QoS 1) while a Kafka consumer reads every partition from the
//! beginning, samples broker RSS throughout, and asserts that every MQTT
//! message is observed by Kafka exactly once.
//!
//! Marked `#[ignore]` (load test): run it via
//! `scripts/mqtt-kafka-load.sh` or
//! `cargo test -p robustmq-test --test mod kafka::cross_protocol_load -- --ignored --nocapture`.
//!
//! Tunables (environment variables):
//! - `CROSS_LOAD_PUBLISHERS` (default 4)
//! - `CROSS_LOAD_MESSAGES_PER_PUBLISHER` (default 200)
//! - `CROSS_LOAD_PARTITIONS` (default 3)
//! - `CROSS_LOAD_OUT_DIR` (default `./data/cross-load`)

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use crate::kafka::common::bootstrap_servers;
    use crate::mqtt::protocol::{
        common::{broker_addr_by_type, connect_server, distinct_conn, publish_data},
        ClientTestProperties,
    };
    use common_base::uuid::unique_id;
    use paho_mqtt::Message;
    use rdkafka::config::ClientConfig;
    use rdkafka::consumer::{BaseConsumer, Consumer};
    use rdkafka::message::Message as KafkaMessage;
    use rdkafka::{Offset, TopicPartitionList};

    fn env_usize(key: &str, default: usize) -> usize {
        std::env::var(key)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    }

    fn assign_all_partitions(topic: &str) -> BaseConsumer {
        let consumer: BaseConsumer = ClientConfig::new()
            .set("bootstrap.servers", bootstrap_servers())
            .set("group.id", format!("it-cross-load-{}", unique_id()))
            .set("auto.offset.reset", "earliest")
            .set("enable.auto.commit", "false")
            .create()
            .expect("create kafka consumer");
        let md = consumer
            .fetch_metadata(Some(topic), Duration::from_secs(10))
            .expect("fetch metadata");
        let mut tpl = TopicPartitionList::new();
        for t in md.topics() {
            if t.name() == topic {
                for p in t.partitions() {
                    tpl.add_partition_offset(topic, p.id(), Offset::Beginning)
                        .expect("add partition offset");
                }
            }
        }
        assert!(
            !tpl.elements().is_empty(),
            "topic {topic} has no partitions in Kafka metadata"
        );
        consumer.assign(&tpl).expect("assign partitions");
        consumer
    }

    fn broker_rss_kb() -> u64 {
        let Ok(out) = std::process::Command::new("ps")
            .args(["-axo", "rss=,command="])
            .output()
        else {
            return 0;
        };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|line| line.contains("broker-server"))
            .filter_map(|line| line.split_whitespace().next()?.parse::<u64>().ok())
            .sum()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "load test: run via scripts/mqtt-kafka-load.sh"]
    async fn high_concurrency_mqtt_write_with_kafka_consume() {
        let publishers = env_usize("CROSS_LOAD_PUBLISHERS", 4);
        let messages_per_publisher = env_usize("CROSS_LOAD_MESSAGES_PER_PUBLISHER", 200);
        let partitions = env_usize("CROSS_LOAD_PARTITIONS", 3).max(1) as u32;
        let out_dir =
            std::env::var("CROSS_LOAD_OUT_DIR").unwrap_or_else(|_| "./data/cross-load".to_string());

        let topic = format!("robustmq.crossload.{}", unique_id());
        let admin_client = crate::mqtt::protocol::common::create_test_env().await;
        admin_client
            .create_topic::<_, metadata_struct::topic::Topic>(
                &admin_server::cluster::topic::TopicCreateReq {
                    tenant: metadata_struct::tenant::DEFAULT_TENANT.to_string(),
                    topic_name: topic.clone(),
                    storage_type: "EngineRocksDB".to_string(),
                    source: "MQTT".to_string(),
                    partition: Some(partitions),
                    replication: Some(1),
                },
            )
            .await
            .unwrap();

        std::fs::create_dir_all(&out_dir).ok();
        let csv_path = format!("{out_dir}/sample.csv");
        let mut csv = String::from("ts_ms,elapsed_ms,broker_rss_kb\n");

        let stop = Arc::new(AtomicBool::new(false));
        let start = Instant::now();

        // Consumer runs concurrently with the MQTT publishers.
        let consumer_stop = stop.clone();
        let consumer_topic = topic.clone();
        let consumer_handle = std::thread::spawn(move || {
            let consumer = assign_all_partitions(&consumer_topic);
            let mut payloads: Vec<String> = Vec::new();
            let mut idle_since: Option<Instant> = None;
            loop {
                if let Some(Ok(msg)) = consumer.poll(Duration::from_millis(100)) {
                    let payload = msg
                        .payload()
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .unwrap_or_default();
                    payloads.push(payload);
                    idle_since = None;
                } else {
                    let now = Instant::now();
                    let idle = *idle_since.get_or_insert(now);
                    // Once publishers are done, drain for up to 3 seconds of quiet.
                    if consumer_stop.load(Ordering::Relaxed)
                        && now.duration_since(idle) > Duration::from_secs(3)
                    {
                        break;
                    }
                }
            }
            payloads
        });

        // Periodic broker RSS sampler.
        let sampler_stop = stop.clone();
        let sample_tmp_path = format!("{out_dir}/sample_tmp.csv");
        let sample_tmp_for_sampler = sample_tmp_path.clone();
        let sampler_handle = std::thread::spawn(move || {
            let begin = Instant::now();
            loop {
                let elapsed = begin.elapsed().as_millis();
                let rss = broker_rss_kb();
                let line = format!("{elapsed},{rss}\n");
                // Append under a mutex-free file open; sampling interval is >= 200ms.
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&sample_tmp_for_sampler)
                {
                    let _ = f.write_all(line.as_bytes());
                }
                if sampler_stop.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });

        // MQTT publishers: one blocking thread per publisher.
        let mut publisher_handles = Vec::new();
        for p in 0..publishers {
            let topic = topic.clone();
            let handle = std::thread::spawn(move || {
                let client_id = format!("xload-pub-{p}-{}", unique_id());
                let cli = connect_server(&ClientTestProperties {
                    mqtt_version: 5,
                    client_id,
                    addr: broker_addr_by_type("tcp"),
                    ..Default::default()
                });
                for seq in 0..messages_per_publisher {
                    let payload = format!("p{p}-{seq}");
                    publish_data(&cli, Message::new(topic.clone(), payload, 1), false);
                }
                distinct_conn(cli);
            });
            publisher_handles.push(handle);
        }
        for h in publisher_handles {
            h.join().expect("publisher thread");
        }
        stop.store(true, Ordering::Relaxed);
        let payloads = consumer_handle.join().expect("consumer thread");
        sampler_handle.join().expect("sampler thread");

        let elapsed = start.elapsed();
        let sent = publishers * messages_per_publisher;
        let received = payloads.len();
        let unique: HashSet<&String> = payloads.iter().collect();
        let duplicates = received.saturating_sub(unique.len());
        let missing = sent.saturating_sub(unique.len());
        let rate = sent as f64 / elapsed.as_secs_f64().max(f64::EPSILON);

        let tmp_csv = sample_tmp_path;
        if let Ok(rows) = std::fs::read_to_string(&tmp_csv) {
            csv.push_str(&rows);
            let _ = std::fs::remove_file(&tmp_csv);
        }
        std::fs::write(&csv_path, csv).ok();

        println!(
            "[cross-load] topic={topic} partitions={partitions} publishers={publishers} \
             sent={sent} received={received} unique={} duplicates={duplicates} missing={missing} \
             elapsed_ms={} publish_rate={rate:.1}/s rss_samples={csv_path}",
            unique.len(),
            elapsed.as_millis()
        );

        assert_eq!(
            received, sent,
            "Kafka consumer must observe every MQTT-published message"
        );
        assert_eq!(duplicates, 0, "no duplicate messages expected");
        assert_eq!(missing, 0, "no missing messages expected");
        assert!(
            elapsed < Duration::from_secs(120),
            "load run took unexpectedly long: {elapsed:?}"
        );
    }
}
