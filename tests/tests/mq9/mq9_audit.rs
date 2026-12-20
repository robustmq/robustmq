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

    use bytes::Bytes;
    use common_base::uuid::unique_id;
    use mq9_core::command::Mq9Command;
    use mq9_core::protocol::{MailboxCreateReply, MailboxCreateReq, MsgSendReply};
    use tokio::time::sleep;

    use crate::nats::common::nats_connect;

    const ADMIN_URL: &str = "http://127.0.0.1:58080";

    #[tokio::test]
    async fn mq9_commands_are_recorded_in_audit_log() {
        let client = nats_connect().await;
        let req = MailboxCreateReq {
            name: Some(format!("audit{}", unique_id().to_lowercase())),
            ttl: None,
            desc: None,
        };
        let msg = client
            .request(
                Mq9Command::MailboxCreate.to_subject(),
                Bytes::from(serde_json::to_string(&req).unwrap()),
            )
            .await
            .unwrap();
        let reply: MailboxCreateReply = serde_json::from_slice(&msg.payload).unwrap();
        assert!(reply.error.is_empty(), "create mail error: {}", reply.error);
        let mail_address = reply.mail_address;
        sleep(Duration::from_secs(3)).await;

        let send_subject = Mq9Command::MsgSend {
            mail_address: mail_address.clone(),
        }
        .to_subject();
        let msg = client
            .request(send_subject, Bytes::from_static(b"audit-payload"))
            .await
            .unwrap();
        let send: MsgSendReply = serde_json::from_slice(&msg.payload).unwrap();
        assert!(send.error.is_empty(), "send error: {}", send.error);

        // The NATS connection may land on any node; the audit log is node-local,
        // so query every node's admin API until the MSG.SEND record is found.
        let http = reqwest::Client::new();
        let admin_urls = [
            ADMIN_URL,
            "http://127.0.0.1:58082",
            "http://127.0.0.1:58083",
        ];
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut found = false;
        while Instant::now() < deadline && !found {
            for url in admin_urls {
                let Ok(resp) = http
                    .get(format!("{url}/api/mq9/audit-log/list"))
                    .query(&[
                        ("tenant", "default"),
                        ("action", "MSG.SEND"),
                        ("resource", mail_address.as_str()),
                    ])
                    .send()
                    .await
                else {
                    continue;
                };
                let body: serde_json::Value = resp.json().await.unwrap_or_default();
                let rows = body["data"]["data"].as_array().cloned().unwrap_or_default();
                if let Some(row) = rows.first() {
                    assert_eq!(row["result"], "allowed");
                    assert_eq!(row["tenant"], "default");
                    // The payload itself must never be persisted in the audit log.
                    assert!(!row.to_string().contains("audit-payload"));
                    found = true;
                    break;
                }
            }
            if !found {
                sleep(Duration::from_millis(300)).await;
            }
        }
        assert!(found, "MSG.SEND audit record not found for {mail_address}");

        // Listing without a tenant must be rejected.
        let body: serde_json::Value = http
            .get(format!("{ADMIN_URL}/api/mq9/audit-log/list"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_ne!(body["code"], 0, "listing without tenant must fail");
    }
}
