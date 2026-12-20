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
    use std::collections::HashSet;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use async_nats::Client;
    use bytes::Bytes;
    use common_base::uuid::unique_id;
    use mq9_core::command::Mq9Command;
    use mq9_core::protocol::{
        DeliverPolicy, MailboxCreateReply, MailboxCreateReq, MsgFetchConfig, MsgFetchReply,
        MsgFetchReq, MsgSendReply,
    };
    use tokio::time::sleep;

    use crate::nats::common::nats_connect;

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

    async fn create_mailbox(client: &Client) -> String {
        let req = MailboxCreateReq {
            name: Some(format!("shared{}", unique_id().to_lowercase())),
            ttl: None,
            desc: None,
        };
        let reply: MailboxCreateReply = request(
            client,
            Mq9Command::MailboxCreate.to_subject(),
            Bytes::from(serde_json::to_string(&req).unwrap()),
        )
        .await;
        assert!(reply.error.is_empty(), "create mail error: {}", reply.error);
        sleep(Duration::from_secs(3)).await;
        reply.mail_address
    }

    async fn send_msg(client: &Client, mail_address: &str, payload: &str) -> MsgSendReply {
        let subject = Mq9Command::MsgSend {
            mail_address: mail_address.to_string(),
        }
        .to_subject();
        let reply: MsgSendReply = request(client, subject, Bytes::from(payload.to_string())).await;
        assert!(reply.error.is_empty(), "send error: {}", reply.error);
        reply
    }

    async fn shared_fetch(
        client: &Client,
        mail_address: &str,
        group_name: &str,
        num_msgs: u32,
    ) -> MsgFetchReply {
        let req = MsgFetchReq {
            group_name: Some(group_name.to_string()),
            deliver: DeliverPolicy::Earliest,
            from_time: None,
            from_id: None,
            force_deliver: None,
            config: Some(MsgFetchConfig {
                num_msgs: Some(num_msgs),
                max_wait_ms: Some(50),
            }),
            shared: Some(true),
        };
        let subject = Mq9Command::MsgFetch {
            mail_address: mail_address.to_string(),
        }
        .to_subject();
        let reply: MsgFetchReply = request(
            client,
            subject,
            Bytes::from(serde_json::to_string(&req).unwrap()),
        )
        .await;
        assert!(reply.error.is_empty(), "fetch error: {}", reply.error);
        reply
    }

    #[tokio::test]
    async fn shared_fetch_delivers_each_message_to_exactly_one_consumer() {
        let client = nats_connect().await;
        let mail_address = create_mailbox(&client).await;

        let total = 24usize;
        for i in 0..total {
            send_msg(&client, &mail_address, &format!("shared-{i}")).await;
        }

        let group = format!("shared_group_{}", unique_id());
        let client = Arc::new(client);
        let mailbox = Arc::new(mail_address);

        // Two competing pull consumers in the same shared group.
        let mut handles = Vec::new();
        for _ in 0..2 {
            let client = client.clone();
            let mailbox = mailbox.clone();
            let group = group.clone();
            handles.push(tokio::spawn(async move {
                let mut got: Vec<u64> = Vec::new();
                let deadline = Instant::now() + Duration::from_secs(15);
                let mut empty_rounds = 0;
                while Instant::now() < deadline && empty_rounds < 5 {
                    let reply = shared_fetch(&client, &mailbox, &group, 3).await;
                    if reply.messages.is_empty() {
                        empty_rounds += 1;
                    } else {
                        empty_rounds = 0;
                        got.extend(reply.messages.iter().map(|m| m.msg_id));
                    }
                    if got.len() >= total {
                        break;
                    }
                }
                got
            }));
        }

        let mut all_ids = Vec::new();
        for handle in handles {
            all_ids.extend(handle.await.unwrap());
        }
        let unique: HashSet<u64> = all_ids.iter().copied().collect();
        assert_eq!(
            all_ids.len(),
            unique.len(),
            "shared fetch must not deliver the same message twice: {all_ids:?}"
        );
        assert_eq!(
            unique.len(),
            total,
            "all messages must be delivered to exactly one consumer in the group: got {all_ids:?}"
        );
    }
}
