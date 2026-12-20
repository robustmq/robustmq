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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    use crate::kafka::common::bootstrap_servers;
    use crate::mqtt::protocol::{
        common::{
            broker_addr_by_type, build_client_id, connect_server, distinct_conn, publish_data,
        },
        ClientTestProperties,
    };
    use common_base::uuid::unique_id;
    use paho_mqtt::Message;
    use rdkafka::config::ClientConfig;
    use rdkafka::consumer::{BaseConsumer, Consumer};
    use rdkafka::message::Message as KafkaMessage;
    use rdkafka::producer::{BaseProducer, BaseRecord, Producer};
    use rdkafka::{Offset, TopicPartitionList};

    fn new_kafka_consumer() -> BaseConsumer {
        ClientConfig::new()
            .set("bootstrap.servers", bootstrap_servers())
            .set("group.id", format!("it-xproto-{}", unique_id()))
            .set("auto.offset.reset", "earliest")
            .set("enable.auto.commit", "false")
            .create()
            .expect("create kafka consumer")
    }

    /// Read up to `expected` records from every partition of `topic`, starting
    /// at the beginning. Returns `(partition, offset, payload)`.
    fn consume_kafka_topic(
        topic: &str,
        expected: usize,
        timeout: Duration,
    ) -> Vec<(i32, i64, String)> {
        let consumer = new_kafka_consumer();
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

        let start = Instant::now();
        let mut out = Vec::new();
        while out.len() < expected && start.elapsed() < timeout {
            if let Some(Ok(msg)) = consumer.poll(Duration::from_millis(300)) {
                let payload = msg
                    .payload()
                    .map(|b| String::from_utf8_lossy(b).into_owned())
                    .unwrap_or_default();
                out.push((msg.partition(), msg.offset(), payload));
            }
        }
        out
    }

    fn produce_kafka(topic: &str, payloads: &[String]) {
        let producer: BaseProducer = ClientConfig::new()
            .set("bootstrap.servers", bootstrap_servers())
            .create()
            .expect("create kafka producer");
        for (i, payload) in payloads.iter().enumerate() {
            let key = format!("k{i}");
            let record = BaseRecord::to(topic)
                .payload(payload.as_bytes())
                .key(key.as_bytes())
                .partition(0);
            producer.send(record).expect("send kafka record");
        }
        producer.flush(Duration::from_secs(10)).expect("flush");
    }

    fn produce_kafka_partitioned(topic: &str, records: &[(i32, String)]) {
        let producer: BaseProducer = ClientConfig::new()
            .set("bootstrap.servers", bootstrap_servers())
            .create()
            .expect("create kafka producer");
        for (partition, payload) in records {
            let record = BaseRecord::to(topic)
                .payload(payload.as_bytes())
                .key(b"k")
                .partition(*partition);
            producer.send(record).expect("send kafka record");
        }
        producer.flush(Duration::from_secs(10)).expect("flush");
    }

    fn collect_mqtt_messages(
        rx: &paho_mqtt::Receiver<Option<Message>>,
        prefix: &str,
        expected: usize,
        timeout: Duration,
    ) -> Vec<String> {
        let start = Instant::now();
        let mut got = Vec::new();
        while got.len() < expected && start.elapsed() < timeout {
            if let Ok(Some(msg)) = rx.recv_timeout(Duration::from_millis(500)) {
                let payload = String::from_utf8(msg.payload().to_vec()).unwrap_or_default();
                if payload.starts_with(prefix) {
                    got.push(payload);
                }
            }
        }
        got
    }

    #[tokio::test]
    async fn mqtt_published_messages_are_consumable_by_kafka() {
        let topic = format!("robustmq.xproto.mqtt2kafka.{}", unique_id());
        let client_id = build_client_id("xproto_mqtt2kafka");

        let cli = connect_server(&ClientTestProperties {
            mqtt_version: 5,
            client_id: client_id.clone(),
            addr: broker_addr_by_type("tcp"),
            ..Default::default()
        });

        let payloads: Vec<String> = (0..6).map(|i| format!("mqtt-{i}")).collect();
        for payload in &payloads {
            publish_data(&cli, Message::new(topic.clone(), payload.clone(), 1), false);
        }
        distinct_conn(cli);

        let records = consume_kafka_topic(&topic, payloads.len(), Duration::from_secs(20));
        assert_eq!(
            records.len(),
            payloads.len(),
            "kafka consumer should see every MQTT-published record; got {records:?}"
        );

        let mut got_payloads: Vec<String> = records.iter().map(|r| r.2.clone()).collect();
        got_payloads.sort();
        let mut expected_payloads = payloads.clone();
        expected_payloads.sort();
        assert_eq!(got_payloads, expected_payloads);

        // Kafka offsets per partition must be contiguous from 0.
        let mut by_partition: HashMap<i32, Vec<i64>> = HashMap::new();
        for (partition, offset, _) in &records {
            by_partition.entry(*partition).or_default().push(*offset);
        }
        for (partition, mut offsets) in by_partition {
            offsets.sort();
            let expected_offsets: Vec<i64> = (0..offsets.len() as i64).collect();
            assert_eq!(
                offsets, expected_offsets,
                "offsets on partition {partition} must be contiguous from 0"
            );
        }
    }

    #[tokio::test]
    async fn kafka_produced_messages_are_consumable_by_mqtt() {
        let topic = format!("robustmq.xproto.kafka2mqtt.{}", unique_id());

        // Create the topic through an MQTT publish first so the Kafka producer
        // writes into an MQTT-created topic.
        let creator_id = build_client_id("xproto_kafka2mqtt_creator");
        let creator = connect_server(&ClientTestProperties {
            mqtt_version: 5,
            client_id: creator_id.clone(),
            addr: broker_addr_by_type("tcp"),
            ..Default::default()
        });
        publish_data(
            &creator,
            Message::new(topic.clone(), "warmup".to_string(), 1),
            false,
        );
        distinct_conn(creator);

        let client_id = build_client_id("xproto_kafka2mqtt");
        let cli = connect_server(&ClientTestProperties {
            mqtt_version: 5,
            client_id: client_id.clone(),
            addr: broker_addr_by_type("tcp"),
            ..Default::default()
        });
        let rx = cli.start_consuming();
        cli.subscribe(&topic, 1).expect("mqtt subscribe");
        tokio::time::sleep(Duration::from_millis(500)).await;

        let payloads: Vec<String> = (0..3).map(|i| format!("kafka-{i}")).collect();
        produce_kafka(&topic, &payloads);

        let got = collect_mqtt_messages(&rx, "kafka-", payloads.len(), Duration::from_secs(15));
        assert_eq!(
            got, payloads,
            "MQTT subscriber should receive Kafka-produced records in order"
        );
        distinct_conn(cli);
    }

    #[tokio::test]
    async fn kafka_records_on_every_partition_reach_mqtt_subscriber() {
        let topic = format!("robustmq.xproto.multipart.{}", unique_id());
        // MQTT-created topics default to a single partition, so create a
        // 3-partition topic explicitly through the admin API.
        let admin_client = crate::mqtt::protocol::common::create_test_env().await;
        admin_client
            .create_topic::<_, metadata_struct::topic::Topic>(
                &admin_server::cluster::topic::TopicCreateReq {
                    tenant: metadata_struct::tenant::DEFAULT_TENANT.to_string(),
                    topic_name: topic.clone(),
                    storage_type: "EngineRocksDB".to_string(),
                    source: "MQTT".to_string(),
                    partition: Some(3),
                    replication: Some(1),
                },
            )
            .await
            .unwrap();

        let cli = connect_server(&ClientTestProperties {
            mqtt_version: 5,
            client_id: build_client_id("xproto_multipart"),
            addr: broker_addr_by_type("tcp"),
            ..Default::default()
        });
        let rx = cli.start_consuming();
        cli.subscribe(&topic, 1).expect("mqtt subscribe");
        tokio::time::sleep(Duration::from_millis(500)).await;

        // Write one Kafka record to each partition and make sure the MQTT
        // subscriber reads them all.
        let records = vec![
            (0, "part-0".to_string()),
            (1, "part-1".to_string()),
            (2, "part-2".to_string()),
        ];
        produce_kafka_partitioned(&topic, &records);

        let mut got = collect_mqtt_messages(&rx, "part-", 3, Duration::from_secs(15));
        got.sort();
        assert_eq!(
            got,
            vec![
                "part-0".to_string(),
                "part-1".to_string(),
                "part-2".to_string()
            ],
            "MQTT subscriber should receive Kafka records from every partition"
        );
        distinct_conn(cli);
    }
}
