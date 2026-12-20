# MQTT 3.1.1 Protocol Tutorial

> This page walks through MQTT 3.1.1 (the OASIS standard, CONNECT protocol level `4`): packet structure, every control packet, session state and topic rules, with notes on how RobustMQ implements them. For MQTT 5.0 additions see [MQTT 5.0 Protocol Tutorial](./MQTT5Protocol).

## 1. Protocol Model

MQTT is a publish/subscribe messaging protocol that runs over TCP (or another reliable, ordered transport such as WebSocket):

- **Broker**: the message server — RobustMQ's MQTT protocol implementation.
- **Client**: publisher, subscriber, or both.
- **Topic**: a UTF-8 string organized in `/`-separated levels, e.g. `factory/line3/temperature`.
- **QoS**: delivery guarantee, levels 0 / 1 / 2.

A single TCP connection can carry many application messages. Interactions use control packets; every packet starts with a fixed header that determines the rest of the packet and its length.

## 2. Packet Structure

### 2.1 Fixed Header

Every control packet starts with a fixed header of at least 2 bytes:

```text
bit     7  6  5  4  3  2  1  0
byte 1  |  packet type (4 bit) | flags (4 bit) |
byte 2+ |        Remaining Length (variable-byte encoding) |
```

**Packet types (4 bit)**:

| Value | Name | Direction | Purpose |
|-------|------|-----------|---------|
| 1 | CONNECT | C → S | Client initiates connection |
| 2 | CONNACK | S → C | Connection acknowledgement |
| 3 | PUBLISH | both | Publish a message |
| 4 | PUBACK | both | QoS 1 publish acknowledgement |
| 5 | PUBREC | both | QoS 2 received, enter release phase |
| 6 | PUBREL | both | QoS 2 release request |
| 7 | PUBCOMP | both | QoS 2 complete |
| 8 | SUBSCRIBE | C → S | Subscribe to topics |
| 9 | SUBACK | S → C | Subscribe acknowledgement |
| 10 | UNSUBSCRIBE | C → S | Unsubscribe |
| 11 | UNSUBACK | S → C | Unsubscribe acknowledgement |
| 12 | PINGREQ | C → S | Keep-alive request |
| 13 | PINGRESP | S → C | Keep-alive response |
| 14 | DISCONNECT | C → S | Graceful client disconnect |

**flags (4 bit)**:

- PUBLISH: `DUP(bit3) | QoS(bit2-1) | RETAIN(bit0)`.
- PUBREL, SUBSCRIBE, UNSUBSCRIBE must be `0010`.
- All other packets must be `0000`; a server receiving invalid flags must close the connection.

**Remaining Length**: a variable-byte integer where each byte has 7 data bits (low 7) and a continuation bit (high bit); at most 4 bytes:

```text
length = Σ (byte & 0x7F) << (7 * i)
```

| Bytes | Maximum length |
|-------|----------------|
| 1 | 127 |
| 2 | 16,383 |
| 3 | 2,097,151 |
| 4 | 268,435,455 |

Encoding 128: `128 = 0x80` → low 7 bits `0x00 | 0x80`, next byte `0x01` → bytes `0x80 0x01`.

### 2.2 Variable Header and Payload

The variable header depends on the packet type; the payload typically contains UTF-8 strings, binary data, and a Packet Identifier (2 bytes, used by QoS>0 PUBLISH and packets that need acknowledgements such as SUBSCRIBE/UNSUBSCRIBE).

## 3. Control Packets in Detail

### 3.1 CONNECT

CONNECT fixed-header flags are 0. Variable header fields in order:

| Field | Size | Description |
|-------|------|-------------|
| Protocol Name | 6-byte string | Always `"MQTT"` |
| Protocol Level | 1 byte | `4` for 3.1.1 |
| Connect Flags | 1 byte | See below |
| Keep Alive | 2 bytes | Heartbeat interval in seconds; 0 disables it |
| Payload | variable | Client ID, Will, Username, Password |

**Connect Flags bits**:

```text
bit 7  User Name Flag
bit 6  Password Flag
bit 5  Will Retain
bit 4-3 Will QoS (00/01/10; 11 is invalid)
bit 2  Will Flag
bit 1  Clean Session
bit 0  Reserved (must be 0)
```

**Payload fields** (fixed order): Client Identifier, Will Topic, Will Message, User Name, Password.

Rules of thumb:

- Client ID must be 1–23 characters (servers should allow characters outside `[0-9a-zA-Z]`); if empty and `Clean Session = 1`, the server assigns a unique Client ID and `Session Present = 0` in CONNACK (3.1.1 has no way to return the assigned ID).
- If `Will Flag = 1`, `Will QoS` must not be 3 and `Will Retain` is valid.
- If `User Name Flag = 0`, `Password Flag` must be 0.
- The effective Keep Alive timeout is `Keep Alive × 1.5`; if no packet arrives within it, the server disconnects (RobustMQ additionally supports a `default_timeout` consecutive-timeout count).
- RobustMQ resolves the tenant during CONNECT (port Advertiser > MQTT 5 `tenant` user-property > username prefix > client_id prefix > default tenant, see [Multi-Tenancy](./MultiTenant)); 3.1.1 clients can use a `<tenant>@<real>` prefix or a dedicated Advertiser port.

### 3.2 CONNACK

Fixed-header flags are 0; variable header has 2 bytes:

| Byte | Meaning |
|------|---------|
| Connect Acknowledge Flags | bit0 = Session Present; other bits reserved 0 |
| Connect Return Code | Connection result |

| Code | Name | Meaning |
|------|------|---------|
| 0 | Connection Accepted | Accepted |
| 1 | Unacceptable Protocol Version | Unsupported protocol level |
| 2 | Identifier Rejected | Invalid Client ID |
| 3 | Server Unavailable | Server unavailable, retry later |
| 4 | Bad User Name or Password | Bad credentials |
| 5 | Not Authorized | Not authorized |

`Session Present` is 1 only when `Clean Session = 0` and the server already has a session for that Client ID; it must be 0 when the return code is non-zero.

### 3.3 PUBLISH

PUBLISH flags carry `DUP`, `QoS`, `RETAIN`. The variable header is Topic Name (no wildcards `+` / `#`, non-empty) and, for QoS>0, Packet Identifier; payload follows.

- **QoS 0**: at most once, fire and forget, no Packet Identifier.
- **QoS 1**: at least once; sender keeps the message until PUBACK; retransmits with DUP=1.
- **QoS 2**: exactly once; four-way handshake PUBLISH → PUBREC → PUBREL → PUBCOMP.
- **RETAIN**: the server keeps the last retained message per topic and delivers it immediately to new matching subscribers; publishing an empty retained payload clears the retained message.

RobustMQ checks `max_packet_size` and topic validity on publish and supports delayed publishing (`$delay/`), topic rewrite and other extensions — see [Delayed Publishing](./DelayMessage) and [Topic Rewrite](./TopicRewrite).

### 3.4 PUBACK

A QoS 1 receiver replies PUBACK after receiving PUBLISH; it only carries the Packet Identifier of the PUBLISH. A Packet Identifier must not be reused while in flight on the same connection.

### 3.5 QoS 2 Flow: PUBREC / PUBREL / PUBCOMP

```text
sender                         receiver
PUBLISH(qos=2, pkid=N) ───────►
                        ◄───── PUBREC(pkid=N)   // received; sender may release the original
PUBREL(pkid=N, flags=0010) ──►
                        ◄───── PUBCOMP(pkid=N)  // complete; pkid can be reused
```

PUBREC / PUBREL / PUBCOMP carry the same Packet Identifier as the PUBLISH; PUBREL fixed-header flags must be `0010`. RobustMQ tracks in-flight QoS 1/2 packets in a pkid table and retries them within the session.

### 3.6 SUBSCRIBE / SUBACK

SUBSCRIBE fixed-header flags must be `0010`. Variable header is the Packet Identifier; payload is one or more Topic Filter + Requested QoS (1 byte; upper 6 bits reserved 0, lower 2 bits = QoS).

Topic filter rules:

- `+` matches a single level, e.g. `factory/+/temperature`.
- `#` matches multiple levels and must be last, e.g. `factory/#`.
- A wildcard must occupy an entire level: `factory/line+` and `factory/#/x` are invalid.
- Topics starting with `$` (such as `$SYS/`) are not matched by `#` or `+` by default.

SUBACK payload contains one return code per subscription: `0x00` (QoS 0), `0x01` (QoS 1), `0x02` (QoS 2), `0x80` (failure), in the same order as the filters in SUBSCRIBE.

Duplicate filters in a single SUBSCRIBE are handled in order; re-subscribing to an existing filter replaces it (RobustMQ updates the existing subscription). RobustMQ also supports `$share/{group}/{filter}` shared subscriptions and `$exclusive/` exclusive subscriptions — see [Shared Subscription](./SharedSubscription) and [Exclusive Subscription](./ExclusiveSubscription).

### 3.7 UNSUBSCRIBE / UNSUBACK

UNSUBSCRIBE flags are `0010`; it contains a Packet Identifier and one or more Topic Filters. UNSUBACK only returns the Packet Identifier. Unsubscribing a non-existent subscription is still a success.

### 3.8 PINGREQ / PINGRESP

When a client has no packet to send within the Keep Alive period, it sends PINGREQ and the server replies PINGRESP immediately. Both are fixed-header only (remaining length 0). RobustMQ disconnects after `default_timeout` consecutive missed heartbeats.

### 3.9 DISCONNECT

Flags are 0 and remaining length is 0. The client should close TCP after sending it. On DISCONNECT the server:

- `Clean Session = 1`: discards session state (subscriptions, offline messages, ...);
- `Clean Session = 0`: keeps the session and marks it offline; the Will message is not sent.

Will message timing: sent on abnormal disconnect (no DISCONNECT, Keep Alive timeout, server-initiated close, ...). A normal DISCONNECT suppresses the Will.

## 4. Session and State

| Item | Clean Session = 1 | Clean Session = 0 |
|------|-------------------|-------------------|
| Session lifetime | Only while connected; deleted on disconnect | Kept across disconnects; resumed on reconnect |
| Subscriptions | Not kept | Kept |
| Unfinished QoS 1/2 packets | Not kept | Kept and resent on reconnect with DUP=1 |
| Offline messages | Not buffered | Buffered according to broker policy |

**Message ordering**: for the same Topic and Client, QoS 1/2 messages must be delivered in receive order; retransmissions preserve the original order. See [Session Persistence](./SessionPersistence) for RobustMQ's session expiry rules.

## 5. Examples with RobustMQ

Using the `mosquitto` CLI or MQTTX:

```bash
# Subscribe
mosquitto_sub -h 127.0.0.1 -p 1883 -t 'factory/+/temperature' -q 1

# Publish a QoS 1 message
mosquitto_pub -h 127.0.0.1 -p 1883 -t 'factory/line3/temperature' -m '{"value":36.5}' -q 1

# Retained message
mosquitto_pub -h 127.0.0.1 -p 1883 -t 'factory/line3/status' -m 'online' -r
```

In multi-tenant setups, bind a dedicated port to a tenant via Advertiser (see [MQTT Configuration](../Configuration/MQTTConfig.md)) or use a Client ID of the form `tenant_a@device001`.

## 6. See Also

- [MQTT 5.0 Protocol Tutorial](./MQTT5Protocol)
- [MQTT Core Concepts](./MQTTCoreConcepts)
- [Multi-Tenancy](./MultiTenant)
- [MQTT Configuration](../Configuration/MQTTConfig.md)
