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

use crate::core::audit::{
    record_audit, AuditIdentity, AUDIT_ALLOWED, AUDIT_DENIED, AUDIT_RATE_LIMITED,
};
use crate::core::delay::take_delay_header;
use crate::core::error::{NatsBrokerError, NatsProtocolError};
use crate::core::subject::{is_inbox_subject, try_get_or_init_subject};
use crate::core::tenant::get_tenant;
use crate::handler::command::NatsProcessContext;
use crate::mq9::process::mq9_command;
use crate::nats::subscribe::subject_message_tag;
use crate::storage::message::MessageStorage;
use bytes::Bytes;
use common_config::broker::broker_config;
use delay_message::manager::{due_second, DELAY_PROTOCOL_NATS};
use metadata_struct::storage::adapter_record::AdapterWriteRecord;
use metadata_struct::storage::record::{StorageRecordProtocolData, StorageRecordProtocolDataNats};
use mq9_core::command::Mq9Command;
use protocol::nats::packet::NatsPacket;

/// Returns `Ok(None)` for normal commands (verbose handled by caller),
/// `Ok(Some(packet))` for server-initiated replies (e.g. mq9 reply-to MSG),
/// `Err(packet)` for protocol errors.
pub async fn process_pub(
    ctx: &NatsProcessContext,
    subject: &str,
    reply_to: Option<&str>,
    headers: &Option<Bytes>,
    payload: &Bytes,
) -> Result<Option<NatsPacket>, NatsPacket> {
    let connection = ctx.cache_manager.get_connection(ctx.connect_id);

    // A publish requires a resolved CONNECT state: without it there is no
    // identity to evaluate ACLs / tenant scoping against, so fail closed.
    let conn = match connection.as_ref() {
        Some(conn) => conn,
        None => {
            return Err(NatsPacket::Err(
                NatsProtocolError::AuthorizationViolation.message(),
            ));
        }
    };

    if broker_config().nats_runtime.auth_required && !conn.is_login {
        return Err(NatsPacket::Err(
            NatsProtocolError::AuthorizationViolation.message(),
        ));
    }

    let user = conn.login_user.clone().unwrap_or_default();
    let identity = AuditIdentity {
        tenant: &conn.tenant,
        user: &user,
        client_name: &conn.client_name,
        source_ip: &conn.source_ip_addr,
        connect_id: ctx.connect_id,
    };
    let is_mq9 = Mq9Command::is_mq9_subject(subject);
    if crate::core::security::is_publish_denied(
        &ctx.security_manager,
        &conn.tenant,
        &user,
        &conn.client_name,
        &conn.source_ip_addr,
        subject,
    ) {
        record_audit(
            &ctx.rocksdb_engine_handler,
            &identity,
            "PUBLISH",
            subject,
            AUDIT_DENIED,
            "acl deny",
        );
        return Err(NatsPacket::Err(
            NatsProtocolError::AuthorizationViolation.message(),
        ));
    }

    if !ctx.rate_limiter.check_publish(ctx.connect_id) {
        record_audit(
            &ctx.rocksdb_engine_handler,
            &identity,
            "PUBLISH",
            subject,
            AUDIT_RATE_LIMITED,
            "publish rate limit exceeded",
        );
        return Err(NatsPacket::Err(
            "Slow consumer: publish rate limit exceeded".to_string(),
        ));
    }

    if is_inbox_subject(subject) {
        // todo send to client
        //return;
    }

    if is_mq9 {
        // Audit every mq9 command (action + target), never the payload.
        let (action, resource) = mq9_audit_target(subject);
        record_audit(
            &ctx.rocksdb_engine_handler,
            &identity,
            &action,
            &resource,
            AUDIT_ALLOWED,
            "",
        );
        // mq9 commands send their own replies; return as server-initiated packet
        let pkt = mq9_command(ctx, subject, reply_to, headers, payload).await;
        return Ok(pkt);
    }

    process_pub0(ctx, subject, reply_to, payload, headers)
        .await
        .map_err(|e| NatsPacket::Err(e.to_string()))?;

    Ok(None)
}

async fn process_pub0(
    ctx: &NatsProcessContext,
    subject: &str,
    reply_to: Option<&str>,
    payload: &Bytes,
    header: &Option<Bytes>,
) -> Result<(), NatsBrokerError> {
    let tenant = get_tenant();

    // A `delay` header holds the message back; a bad value refuses it before anything is written.
    let delay = match header {
        Some(raw) => take_delay_header(raw).map_err(NatsBrokerError::CommonError)?,
        None => None,
    };

    try_get_or_init_subject(
        &ctx.cache_manager,
        &ctx.storage_driver_manager,
        &ctx.client_pool,
        &ctx.subscribe_manager,
        &tenant,
        subject,
        false,
    )
    .await?;

    let message = MessageStorage::new(ctx.storage_driver_manager.clone());
    let reply_to_string = reply_to.map(|rt| rt.to_string());
    let header = match &delay {
        Some(delay) => delay.header.clone(),
        None => header.clone(),
    };

    let record = AdapterWriteRecord::new(subject.to_string(), payload.clone())
        .with_tags(vec![subject_message_tag(&tenant, subject)])
        .with_protocol_data(Some(StorageRecordProtocolData {
            nats: Some(StorageRecordProtocolDataNats {
                reply_to: reply_to_string,
                header,
            }),
            ..Default::default()
        }));

    if let Some(delay) = delay {
        ctx.delay_message_manager
            .send(
                DELAY_PROTOCOL_NATS,
                &tenant,
                subject,
                None,
                due_second(delay.delay_secs),
                record,
            )
            .await?;
        return Ok(());
    }

    let _offset = message.write(&tenant, subject, vec![record]).await?;
    Ok(())
}

/// Map an mq9 subject to an audit `(action, resource)` pair.
fn mq9_audit_target(subject: &str) -> (String, String) {
    match Mq9Command::parse(subject) {
        Some(Mq9Command::MailboxCreate) => ("MAILBOX.CREATE".to_string(), String::new()),
        Some(Mq9Command::MsgSend { mail_address }) => ("MSG.SEND".to_string(), mail_address),
        Some(Mq9Command::MsgFetch { mail_address }) => ("MSG.FETCH".to_string(), mail_address),
        Some(Mq9Command::MsgAck { mail_address }) => ("MSG.ACK".to_string(), mail_address),
        Some(Mq9Command::MsgQuery { mail_address }) => ("MSG.QUERY".to_string(), mail_address),
        Some(Mq9Command::MsgDelete { mail_address, .. }) => {
            ("MSG.DELETE".to_string(), mail_address)
        }
        Some(Mq9Command::AgentRegister) => ("AGENT.REGISTER".to_string(), String::new()),
        Some(Mq9Command::AgentUnregister) => ("AGENT.UNREGISTER".to_string(), String::new()),
        Some(Mq9Command::AgentReport) => ("AGENT.REPORT".to_string(), String::new()),
        Some(Mq9Command::AgentDiscover) => ("AGENT.DISCOVER".to_string(), String::new()),
        None => ("UNKNOWN".to_string(), subject.to_string()),
    }
}

#[cfg(test)]
mod audit_tests {
    use super::mq9_audit_target;

    #[test]
    fn mq9_audit_target_maps_subjects() {
        assert_eq!(
            mq9_audit_target("$mq9.AI.MSG.SEND.box1"),
            ("MSG.SEND".to_string(), "box1".to_string())
        );
        assert_eq!(
            mq9_audit_target("$mq9.AI.MAILBOX.CREATE"),
            ("MAILBOX.CREATE".to_string(), String::new())
        );
        assert_eq!(mq9_audit_target("$mq9.AI.BOGUS").0, "UNKNOWN");
    }
}
