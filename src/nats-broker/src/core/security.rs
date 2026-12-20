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

use common_security::{login::password::password_check_by_login, manager::SecurityManager};
use std::sync::Arc;

/// Check user/password credentials.
///
/// Returns `true` if auth is disabled (`auth_required = false`) or the
/// supplied credentials pass the password check.  Returns `false` if
/// `auth_required` is `true` but no credentials were provided or the
/// password check fails.
pub fn login_check(
    security_manager: &Arc<SecurityManager>,
    tenant: &str,
    auth_required: bool,
    user: Option<&str>,
    pass: Option<&str>,
) -> bool {
    if !auth_required {
        return true;
    }

    match (user, pass) {
        (Some(u), Some(p)) => password_check_by_login(security_manager, tenant, u, p),
        _ => false,
    }
}

/// Returns true when the connecting identity is blocked by the blacklist.
pub fn is_connect_denied(
    security_manager: &Arc<SecurityManager>,
    tenant: &str,
    user: &str,
    client_id: &str,
    source_ip: &str,
) -> bool {
    if !user.is_empty()
        && common_security::auth::blacklist::is_user_blacklisted(security_manager, tenant, user)
    {
        return true;
    }
    if !client_id.is_empty()
        && common_security::auth::blacklist::is_client_id_blacklisted(
            security_manager,
            tenant,
            client_id,
        )
    {
        return true;
    }
    if !source_ip.is_empty() {
        match common_security::auth::blacklist::is_ip_blacklisted(
            security_manager,
            tenant,
            source_ip,
        ) {
            Ok(true) => return true,
            Ok(false) => {}
            Err(e) => {
                // Fail closed: an unverifiable blacklist state denies the connection.
                tracing::error!("NATS blacklist lookup failed for ip {}: {}", source_ip, e);
                return true;
            }
        }
    }
    false
}

/// Returns true when the connection is not allowed to publish to `subject`
/// according to the ACL rules (super users bypass ACL).
pub fn is_publish_denied(
    security_manager: &Arc<SecurityManager>,
    tenant: &str,
    user: &str,
    client_id: &str,
    source_ip: &str,
    subject: &str,
) -> bool {
    if common_security::login::super_user::is_super_user(security_manager, tenant, user) {
        return false;
    }
    let action = metadata_struct::auth::acl::EnumAclAction::Publish;
    if !user.is_empty() {
        match common_security::auth::acl::is_user_acl_deny(
            security_manager,
            subject,
            tenant,
            user,
            source_ip,
            &action,
        ) {
            Ok(true) => return true,
            Ok(false) => {}
            Err(e) => {
                // Fail closed: an unverifiable ACL state denies the publish.
                tracing::error!("NATS ACL lookup failed for user {}: {}", user, e);
                return true;
            }
        }
    }
    if !client_id.is_empty() {
        match common_security::auth::acl::is_client_id_acl_deny(
            security_manager,
            subject,
            tenant,
            client_id,
            source_ip,
            &action,
        ) {
            Ok(true) => return true,
            Ok(false) => {}
            Err(e) => {
                tracing::error!("NATS ACL lookup failed for client {}: {}", client_id, e);
                return true;
            }
        }
    }
    false
}
