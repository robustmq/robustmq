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
    use std::time::{Duration, Instant};

    use async_nats::Client;
    use bytes::Bytes;
    use common_base::uuid::unique_id;
    use metadata_struct::mq9::forward_rule::{
        ForkFailureStrategy, Mq9ForwardMatcher, Mq9ForwardRule, Mq9ForwardTarget,
    };
    use metadata_struct::tenant::DEFAULT_TENANT;
    use mq9_core::command::Mq9Command;
    use mq9_core::protocol::{MailboxCreateReply, MailboxCreateReq, MsgSendReply};
    use rdkafka::config::ClientConfig;
    use rdkafka::consumer::{BaseConsumer, Consumer};
    use rdkafka::message::{Headers, Message as KafkaMessage};
    use rdkafka::{Offset, TopicPartitionList};
    use tokio::time::sleep;

    use crate::kafka::common::bootstrap_servers;
    use crate::nats::common::nats_connect;

    const ADMIN_URL: &str = "http://127.0.0.1:58080";

    async fn request<T: serde::de::DeserializeOwned>(
        client: &Client,
        subject: String,
        payload: Bytes,
    ) -> T {
        let msg = client.request(subject, payload).await.unwrap();
        serde_json::from_slice::<T>(&msg.payload).unwrap_or_else(|_| {
            panic!(
                "failed to parse reply, raw: {}",
                String::from_utf8_lossy(&msg.payload)
            )
        })
    }

    async fn wait_rule_listed(http: &reqwest::Client, rule_name: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let resp = http
                .get(format!("{ADMIN_URL}/api/mq9/forward-rule/list"))
                .query(&[("tenant", DEFAULT_TENANT), ("rule_name", rule_name)])
                .send()
                .await
                .unwrap();
            if resp.status() == 200 {
                if let Ok(body) = resp.json::<serde_json::Value>().await {
                    if body["data"]["total_count"].as_u64().unwrap_or(0) >= 1 {
                        return;
                    }
                }
            }
            sleep(Duration::from_millis(300)).await;
        }
        panic!("forward rule {rule_name} not visible in broker cache in time");
    }

    fn consume_kafka(
        topic: &str,
        expected: usize,
        timeout: Duration,
    ) -> Vec<(String, Vec<(String, String)>)> {
        let consumer: BaseConsumer = ClientConfig::new()
            .set("bootstrap.servers", bootstrap_servers())
            .set("group.id", format!("it-mq9-fork-{}", unique_id()))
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
            "target topic {topic} has no partitions in Kafka metadata"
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
                let mut headers = Vec::new();
                if let Some(hs) = msg.headers() {
                    for i in 0..hs.count() {
                        let h = hs.get(i);
                        headers.push((
                            h.key.to_string(),
                            h.value
                                .map(|v| String::from_utf8_lossy(v).into_owned())
                                .unwrap_or_default(),
                        ));
                    }
                }
                out.push((payload, headers));
            }
        }
        out
    }

    #[tokio::test]
    async fn mq9_forward_rule_forks_message_to_kafka_consumable_topic() {
        let client = nats_connect().await;
        let http = reqwest::Client::new();

        // 1. Create a mailbox.
        let req = MailboxCreateReq {
            name: Some(format!("fork{}", unique_id().to_lowercase())),
            ttl: None,
            desc: None,
        };
        let reply: MailboxCreateReply = request(
            &client,
            Mq9Command::MailboxCreate.to_subject(),
            Bytes::from(serde_json::to_string(&req).unwrap()),
        )
        .await;
        assert!(reply.error.is_empty(), "create mail error: {}", reply.error);
        let mail_address = reply.mail_address;
        sleep(Duration::from_secs(3)).await;

        // 2. Create the fork target topic.
        let topic = format!("robustmq.mq9.fork.{}", unique_id());
        let admin_client = crate::mqtt::protocol::common::create_test_env().await;
        admin_client
            .create_topic::<_, metadata_struct::topic::Topic>(
                &admin_server::cluster::topic::TopicCreateReq {
                    tenant: DEFAULT_TENANT.to_string(),
                    topic_name: topic.clone(),
                    storage_type: "EngineRocksDB".to_string(),
                    source: "MQ9".to_string(),
                    partition: Some(1),
                    replication: Some(1),
                },
            )
            .await
            .unwrap();

        // 3. Register a prefix forward rule via admin API.
        let rule_name = format!("fork_rule_{}", unique_id());
        let rule = Mq9ForwardRule {
            tenant: DEFAULT_TENANT.to_string(),
            rule_name: rule_name.clone(),
            matcher: Mq9ForwardMatcher {
                mail_address_prefixes: vec![mail_address.clone()],
                ..Default::default()
            },
            target: Mq9ForwardTarget {
                topic_name: topic.clone(),
                keep_headers: true,
                on_failure: ForkFailureStrategy::DropAndLog,
            },
            etl_rule: None,
            enabled: true,
            create_time: 0,
            update_time: 0,
        };
        let resp = http
            .post(format!("{ADMIN_URL}/api/mq9/forward-rule/create"))
            .json(&rule)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["code"], 0, "create rule failed: {body}");
        wait_rule_listed(&http, &rule_name).await;

        // 4. Send a message to the mailbox; it should be forked to the topic.
        let payload = format!("fork-e2e-{}", unique_id());
        let send_subject = Mq9Command::MsgSend {
            mail_address: mail_address.clone(),
        }
        .to_subject();
        let send_reply: MsgSendReply =
            request(&client, send_subject, Bytes::from(payload.clone())).await;
        assert!(
            send_reply.error.is_empty(),
            "send error: {}",
            send_reply.error
        );

        // 5. Consume the target topic over Kafka and verify payload + provenance headers.
        let records = consume_kafka(&topic, 1, Duration::from_secs(15));
        assert_eq!(records.len(), 1, "expected one forked record on {topic}");
        let (got_payload, headers) = &records[0];
        assert_eq!(got_payload, &payload);
        let header = |name: &str| {
            headers
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(header("mq9-source"), Some(mail_address.as_str()));
        assert_eq!(header("mq9-fork-rule"), Some(rule_name.as_str()));

        // 6. Clean up the rule.
        let resp = http
            .post(format!("{ADMIN_URL}/api/mq9/forward-rule/delete"))
            .json(&serde_json::json!({"tenant": DEFAULT_TENANT, "rule_name": rule_name}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["code"], 0, "delete rule failed: {body}");
    }
}
