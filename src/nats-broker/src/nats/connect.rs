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

use common_config::broker::broker_config;
use protocol::nats::packet::{ClientConnect, NatsPacket};

use crate::core::audit::{record_audit, AuditIdentity, AUDIT_DENIED};
use crate::core::connection::NatsConnection;
use crate::core::error::NatsProtocolError;
use crate::core::security::{is_connect_denied, login_check};
use crate::core::tenant::{is_valid_tenant_name, resolve_tenant_and_user};
use crate::handler::command::NatsProcessContext;

pub fn process_connect(ctx: &NatsProcessContext, req: &ClientConnect) -> Result<(), NatsPacket> {
    let result = process_connect0(ctx, req);
    if let Err(NatsPacket::Err(reason)) = &result {
        let (tenant, user) = resolve_tenant_and_user(req.user.as_deref());
        record_audit(
            &ctx.rocksdb_engine_handler,
            &AuditIdentity {
                tenant: &tenant,
                user: user.as_deref().unwrap_or_default(),
                client_name: &req.name,
                source_ip: &ctx.source_ip,
                connect_id: ctx.connect_id,
            },
            "CONNECT",
            "",
            AUDIT_DENIED,
            reason,
        );
    }
    result
}

fn process_connect0(ctx: &NatsProcessContext, req: &ClientConnect) -> Result<(), NatsPacket> {
    let auth_required = broker_config().nats_runtime.auth_required;

    let (tenant, login_user) = resolve_tenant_and_user(req.user.as_deref());

    // A non-default tenant is a tenant boundary: never accept one merely
    // because the client put `<tenant>@` in the user field. It must be a
    // well-formed tenant name, the tenant must exist, and (only) an
    // authenticated connection whose credentials belong to that tenant may use
    // it (password_check_by_login below is scoped to `tenant`).
    if tenant != metadata_struct::tenant::DEFAULT_TENANT {
        let valid = is_valid_tenant_name(&tenant)
            && auth_required
            && ctx.cache_manager.node_cache.get_tenant(&tenant).is_some();
        if !valid {
            return Err(NatsPacket::Err(
                NatsProtocolError::AuthorizationViolation.message(),
            ));
        }
    }

    let authed = login_check(
        &ctx.security_manager,
        &tenant,
        auth_required,
        login_user.as_deref(),
        req.pass.as_deref(),
    );

    if !authed {
        return Err(NatsPacket::Err(
            NatsProtocolError::AuthorizationViolation.message(),
        ));
    }

    let client_id = req.name.clone();
    if is_connect_denied(
        &ctx.security_manager,
        &tenant,
        login_user.as_deref().unwrap_or_default(),
        &client_id,
        &ctx.source_ip,
    ) {
        return Err(NatsPacket::Err(
            NatsProtocolError::AuthorizationViolation.message(),
        ));
    }

    let mut connection = NatsConnection::new(ctx.connect_id, String::new());
    connection.tenant = tenant;
    connection.source_ip_addr = ctx.source_ip.clone();
    connection.verbose = req.verbose;
    connection.pedantic = req.pedantic;
    connection.echo = req.echo.unwrap_or(true);
    connection.headers = req.headers.unwrap_or(false);
    connection.no_responders = req.no_responders.unwrap_or(false);
    connection.protocol = req.protocol;
    connection.client_name = req.name.clone();
    connection.lang = req.lang.clone();
    connection.version = req.version.clone();

    if auth_required {
        connection.login_success(login_user.unwrap_or_default());
    }

    ctx.cache_manager.add_connection(connection);
    Ok(())
}
