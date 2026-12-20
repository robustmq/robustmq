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

use metadata_struct::tenant::DEFAULT_TENANT;

tokio::task_local! {
    /// Tenant of the NATS/mq9 connection whose request is being handled.
    static CURRENT_TENANT: String;
}

/// Resolve the tenant and real username from a NATS CONNECT `user` field.
///
/// Convention: `<tenant>@<real_user>` (same as MQTT's username prefix).
/// Values without a non-empty prefix belong to the default tenant and are
/// returned unchanged as the username.
pub fn resolve_tenant_and_user(user: Option<&str>) -> (String, Option<String>) {
    if let Some(user) = user {
        if let Some((prefix, suffix)) = user.split_once('@') {
            if !prefix.is_empty() {
                return (prefix.to_string(), Some(suffix.to_string()));
            }
        }
        return (DEFAULT_TENANT.to_string(), Some(user.to_string()));
    }
    (DEFAULT_TENANT.to_string(), None)
}

/// Tenant names accepted from the `<tenant>@` CONNECT prefix.
///
/// Restricted to a safe identifier charset so the tenant cannot inject path
/// separators into tenant-scoped keys (e.g. `"{tenant}/{mail_address}"`).
pub fn is_valid_tenant_name(tenant: &str) -> bool {
    !tenant.is_empty()
        && tenant.len() <= 64
        && tenant
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Tenant for the current request. Requests handled on a connection that
/// resolved a custom tenant at CONNECT time run inside `with_tenant`; all
/// other callers (background tasks, unit tests) fall back to the default.
pub fn get_tenant() -> String {
    CURRENT_TENANT
        .try_with(|t| t.clone())
        .unwrap_or_else(|_| DEFAULT_TENANT.to_string())
}

pub async fn with_tenant<F, T>(tenant: String, future: F) -> T
where
    F: Future<Output = T>,
{
    CURRENT_TENANT.scope(tenant, future).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_tenant_and_user_supports_prefix() {
        assert_eq!(
            resolve_tenant_and_user(Some("acme@alice")),
            ("acme".to_string(), Some("alice".to_string()))
        );
        assert_eq!(
            resolve_tenant_and_user(Some("alice")),
            (DEFAULT_TENANT.to_string(), Some("alice".to_string()))
        );
        assert_eq!(
            resolve_tenant_and_user(Some("@alice")),
            (DEFAULT_TENANT.to_string(), Some("@alice".to_string()))
        );
        assert_eq!(
            resolve_tenant_and_user(None),
            (DEFAULT_TENANT.to_string(), None)
        );
    }

    #[test]
    fn is_valid_tenant_name_rejects_unsafe_names() {
        assert!(is_valid_tenant_name("acme"));
        assert!(is_valid_tenant_name("tenant_1-a"));
        assert!(!is_valid_tenant_name(""));
        assert!(!is_valid_tenant_name("a/b"));
        assert!(!is_valid_tenant_name("a b"));
        assert!(!is_valid_tenant_name("a#b"));
        assert!(!is_valid_tenant_name(&"a".repeat(65)));
    }

    #[tokio::test]
    async fn get_tenant_uses_task_local_scope() {
        assert_eq!(get_tenant(), DEFAULT_TENANT);
        let t = with_tenant("acme".to_string(), async { get_tenant() }).await;
        assert_eq!(t, "acme");
        assert_eq!(get_tenant(), DEFAULT_TENANT);
    }
}
