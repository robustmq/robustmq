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

use bytes::Bytes;
use common_base::tools::now_second;
use delay_message::manager::{
    parse_delay_seconds, DelayMessageManager, DELAY_HEADER, DELAY_MESSAGE_FLAG,
    DELAY_MESSAGE_RECV_MS, DELAY_MESSAGE_TARGET_MS, DELAY_PROTOCOL_MQ9,
};
use metadata_struct::storage::adapter_record::{AdapterWriteRecord, RecordHeader};
use std::sync::Arc;

use crate::core::error::NatsBrokerError;

/// A `delay` header taken from an HPUB header block.
#[derive(Debug, PartialEq)]
pub struct NatsDelay {
    pub delay_secs: u64,
    /// The header block without its `delay` lines, byte for byte otherwise; `None` when only
    /// the bare status line would be left.
    pub header: Option<Bytes>,
}

/// Reads the `delay` header of an HPUB header block (`NATS/1.0\r\nName: value\r\n...\r\n`).
/// `Ok(None)`: the block has no `delay` header. `Err`: a `delay` value that is not a whole
/// number of seconds. With two `delay` headers, both must be valid and the first is used.
pub fn take_delay_header(raw: &Bytes) -> Result<Option<NatsDelay>, String> {
    let name = DELAY_HEADER.as_bytes();
    if !raw
        .windows(name.len())
        .any(|w| w.eq_ignore_ascii_case(name))
    {
        return Ok(None);
    }
    let Some(status_end) = find_crlf(raw, 0) else {
        return Ok(None);
    };

    let mut delay_secs = None;
    let mut cut: Vec<(usize, usize)> = Vec::new();
    let mut other_headers = false;
    let mut pos = status_end + 2;
    while pos < raw.len() {
        let end = find_crlf(raw, pos).unwrap_or(raw.len());
        let line = &raw[pos..end];
        if line.is_empty() {
            break;
        }
        let next = (end + 2).min(raw.len());
        match line.iter().position(|b| *b == b':') {
            Some(colon) if line[..colon].trim_ascii() == name => {
                let value = String::from_utf8_lossy(&line[colon + 1..]);
                let secs = parse_delay_seconds(&value)?;
                delay_secs.get_or_insert(secs);
                cut.push((pos, next));
            }
            _ => other_headers = true,
        }
        pos = next;
    }

    let Some(delay_secs) = delay_secs else {
        return Ok(None);
    };
    let status = raw[..status_end].trim_ascii();
    if !other_headers && status == b"NATS/1.0" {
        return Ok(Some(NatsDelay {
            delay_secs,
            header: None,
        }));
    }
    let mut rest = Vec::with_capacity(raw.len());
    let mut from = 0;
    for (start, end) in cut {
        rest.extend_from_slice(&raw[from..start]);
        from = end;
    }
    rest.extend_from_slice(&raw[from..]);
    Ok(Some(NatsDelay {
        delay_secs,
        header: Some(Bytes::from(rest)),
    }))
}

fn find_crlf(raw: &[u8], from: usize) -> Option<usize> {
    raw.get(from..)?
        .windows(2)
        .position(|w| w == b"\r\n")
        .map(|i| from + i)
}

/// Saves a delay message, merging delay metadata into the record's headers.
pub async fn save_delay_message(
    delay_message_manager: &Arc<DelayMessageManager>,
    tenant: &str,
    subject: &str,
    record: &AdapterWriteRecord,
    delay_secs: u64,
) -> Result<Option<String>, NatsBrokerError> {
    let recv_time = now_second();
    let trigger_time = recv_time + delay_secs;

    let mut merged_headers: Vec<RecordHeader> = record.header().to_vec();
    merged_headers.extend([
        RecordHeader {
            name: DELAY_MESSAGE_FLAG.to_string(),
            value: "true".to_string(),
        },
        RecordHeader {
            name: DELAY_MESSAGE_RECV_MS.to_string(),
            value: recv_time.to_string(),
        },
        RecordHeader {
            name: DELAY_MESSAGE_TARGET_MS.to_string(),
            value: trigger_time.to_string(),
        },
    ]);

    let record = record.clone().with_header(merged_headers);

    delay_message_manager
        .send(
            DELAY_PROTOCOL_MQ9,
            tenant,
            subject,
            None,
            trigger_time,
            record,
        )
        .await?;

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(text: &str) -> Bytes {
        Bytes::from(text.to_string())
    }

    #[test]
    fn no_delay_header() {
        assert_eq!(
            take_delay_header(&block("NATS/1.0\r\nx-a: 1\r\n\r\n")),
            Ok(None)
        );
        assert_eq!(
            take_delay_header(&block("NATS/1.0\r\nx-delayed: 1\r\n\r\n")),
            Ok(None)
        );
        assert_eq!(
            take_delay_header(&block("NATS/1.0\r\nmq9-delay: 30\r\n\r\n")),
            Ok(None)
        );
    }

    #[test]
    fn delay_alone_leaves_no_header_block() {
        assert_eq!(
            take_delay_header(&block("NATS/1.0\r\ndelay: 5\r\n\r\n")),
            Ok(Some(NatsDelay {
                delay_secs: 5,
                header: None
            }))
        );
    }

    #[test]
    fn other_headers_are_kept_byte_for_byte() {
        let got = take_delay_header(&block(
            "NATS/1.0\r\nx-a: 1\r\ndelay: 7\r\nX-A: 2\r\nx-a: 3\r\n\r\n",
        ))
        .unwrap()
        .unwrap();
        assert_eq!(got.delay_secs, 7);
        assert_eq!(
            got.header.unwrap(),
            block("NATS/1.0\r\nx-a: 1\r\nX-A: 2\r\nx-a: 3\r\n\r\n")
        );
    }

    #[test]
    fn invalid_values_are_refused() {
        for value in ["abc", "", "5.5", "5s", "-1", "+5"] {
            let raw = block(&format!("NATS/1.0\r\ndelay: {value}\r\n\r\n"));
            assert!(take_delay_header(&raw).is_err(), "{value:?} accepted");
        }
        assert!(take_delay_header(&block("NATS/1.0\r\ndelay: 5\r\ndelay: x\r\n\r\n")).is_err());
    }

    #[test]
    fn two_valid_delay_headers_use_the_first() {
        let got = take_delay_header(&block("NATS/1.0\r\ndelay: 5\r\ndelay: 9\r\n\r\n"))
            .unwrap()
            .unwrap();
        assert_eq!(got.delay_secs, 5);
        assert_eq!(got.header, None);
    }
}
