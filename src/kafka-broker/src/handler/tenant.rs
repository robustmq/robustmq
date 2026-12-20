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

use std::future::Future;

use common_config::broker::broker_config;
use metadata_struct::tenant::DEFAULT_TENANT;

tokio::task_local! {
    /// Local listener port of the connection whose Kafka request is currently
    /// being handled. Set for the duration of `KafkaHandlerCommand::apply`.
    static CURRENT_LISTEN_PORT: u32;
}

/// Returns the tenant bound to the current request's listener port when that
/// port is an Advertiser listener (i.e. the connection is tenant-bound), or
/// `None` for ordinary connections / calls outside a request scope.
pub fn current_advertiser_tenant() -> Option<&'static str> {
    let listen_port = CURRENT_LISTEN_PORT.try_with(|port| *port).ok()?;
    if listen_port == 0 {
        return None;
    }
    let conf = broker_config();
    conf.kafka_runtime
        .advertiser
        .iter()
        .find(|item| !item.tenant.is_empty() && item.matches_port(listen_port))
        .map(|item| item.tenant.as_str())
}

/// Kafka requests do not carry a tenant identifier on the wire. The tenant is
/// resolved from the listener port the client connected on (Advertiser): a
/// port bound to a tenant in `kafka_runtime.advertiser` maps every request on
/// that connection to that tenant; any other port uses the default tenant.
///
/// Callers outside a request scope (unit tests, background helpers) get the
/// default tenant, matching the previous single-tenant behavior.
pub fn get_tenant() -> &'static str {
    current_advertiser_tenant().unwrap_or(DEFAULT_TENANT)
}

/// Run `future` with the given listener port bound as the current tenant
/// context so `get_tenant()` resolves the port's bound tenant.
pub async fn with_listen_port<F, T>(listen_port: u32, future: F) -> T
where
    F: Future<Output = T>,
{
    CURRENT_LISTEN_PORT.scope(listen_port, future).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn get_tenant_defaults_without_scope() {
        assert_eq!(get_tenant(), DEFAULT_TENANT);
    }

    #[tokio::test]
    async fn get_tenant_uses_default_for_unbound_port() {
        // Port 0 and unbound ports fall back to the default tenant. broker_config
        // is only read when the port is non-zero, so use 0 to stay config-free.
        let tenant = with_listen_port(0, async { get_tenant() }).await;
        assert_eq!(tenant, DEFAULT_TENANT);
    }
}
