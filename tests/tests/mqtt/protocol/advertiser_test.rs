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
    use std::time::Duration;

    use crate::mqtt::protocol::{
        common::{
            build_client_id, connect_server, create_test_env, distinct_conn, publish_data,
            subscribe_data_by_qos,
        },
        ClientTestProperties,
    };
    use admin_server::client::AdminHttpClient;
    use admin_server::cluster::tenant::{
        CreateTenantReq, DeleteTenantReq, TenantListReq, TenantListRow,
    };
    use admin_server::cluster::user::{CreateUserReq, DeleteUserReq};
    use admin_server::mqtt::client::{ClientListReq, ClientListRow};
    use admin_server::tool::PageReplyData;
    use common_base::uuid::unique_id;
    use paho_mqtt::Message;
    use tokio::time::sleep;

    // Must match the advertiser entry in config/cluster/server-1.toml.
    const ADVERTISER_TENANT: &str = "advertiser_tenant";
    const ADVERTISER_TCP_ADDR: &str = "tcp://localhost:1884";

    #[tokio::test]
    async fn advertiser_port_identifies_tenant() {
        let admin_client = create_test_env().await;
        ensure_tenant(&admin_client, ADVERTISER_TENANT).await;

        let username = format!("adv_user_{}", unique_id());
        let password = unique_id();
        admin_client
            .create_user(&CreateUserReq {
                tenant: ADVERTISER_TENANT.to_string(),
                username: username.clone(),
                password: password.clone(),
                is_superuser: false,
            })
            .await
            .unwrap();
        sleep(Duration::from_millis(2000)).await;

        let topic = format!("/advertiser_test/{}", unique_id());
        let client_id = build_client_id("advertiser_port");
        let message = "advertiser_port_test message".to_string();

        // No tenant prefix in client_id / username and no tenant user-property:
        // the tenant comes solely from the advertiser listener port.
        let cli = connect_server(&ClientTestProperties {
            mqtt_version: 5,
            client_id: client_id.clone(),
            addr: ADVERTISER_TCP_ADDR.to_string(),
            user_name: username.clone(),
            password: password.clone(),
            ..Default::default()
        });

        let msg = Message::new(topic.clone(), message.clone(), 1);
        publish_data(&cli, msg, false);
        let call_fn = |msg: Message| String::from_utf8(msg.payload().to_vec()).unwrap() == message;
        assert!(subscribe_data_by_qos(&cli, &topic, 1, call_fn).is_ok());

        let mut found = false;
        for _ in 0..10 {
            let res: PageReplyData<Vec<ClientListRow>> = admin_client
                .get_client_list(&ClientListReq {
                    tenant: Some(ADVERTISER_TENANT.to_string()),
                    client_id: Some(client_id.clone()),
                    ..Default::default()
                })
                .await
                .unwrap();
            if res.total_count >= 1 {
                found = true;
                break;
            }
            sleep(Duration::from_millis(500)).await;
        }
        assert!(
            found,
            "client {client_id} not found under tenant {ADVERTISER_TENANT}"
        );

        distinct_conn(cli);
        admin_client
            .delete_user(&DeleteUserReq {
                tenant: ADVERTISER_TENANT.to_string(),
                username,
            })
            .await
            .unwrap();
        admin_client
            .delete_mqtt_tenant(&DeleteTenantReq {
                tenant_name: ADVERTISER_TENANT.to_string(),
            })
            .await
            .unwrap();
    }

    async fn ensure_tenant(admin_client: &AdminHttpClient, tenant_name: &str) {
        let res: PageReplyData<Vec<TenantListRow>> = admin_client
            .get_mqtt_tenant_list(&TenantListReq {
                tenant_name: Some(tenant_name.to_string()),
                ..Default::default()
            })
            .await
            .unwrap();
        if res.total_count > 0 {
            return;
        }
        admin_client
            .create_mqtt_tenant(&CreateTenantReq {
                tenant_name: tenant_name.to_string(),
                desc: Some("advertiser integration test tenant".to_string()),
                ..Default::default()
            })
            .await
            .unwrap();
    }
}
