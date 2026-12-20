# MQTT 5.0 Protocol Tutorial

> This page explains MQTT 5.0's packet changes, each control packet, and the new features compared with MQTT 3.1.1. For the shared basics (fixed header, variable-byte Remaining Length, topic rules, QoS flows, session state) see [MQTT 3.1.1 Protocol Tutorial](./MQTT311Protocol). MQTT 5.0 uses protocol level `5` in CONNECT.

## 1. Key Changes from 3.1.1

1. **Reason Codes**: every acknowledgement carries a reason code, distinguishing success, no matching subscribers, not authorized, quota exceeded, etc.
2. **Properties**: variable headers/payloads gain property sets for session expiry, message expiry, topic alias, subscription identifier, user properties, request/response, etc.
3. **Session Expiry**: Session Expiry Interval replaces the binary `Clean Session` semantics (CONNECT's bit is renamed Clean Start).
4. **Flow control**: Receive Maximum, Maximum Packet Size, Topic Alias and other negotiated limits.
5. **Request/Response**: Response Topic + Correlation Data, plus CONNECT's Request Response Information.
6. **Shared Subscriptions**: standardized as `$share/{group}/{filter}`.
7. **Enhanced authentication**: AUTH packet with Authentication Method / Data.

## 2. Packet Structure Changes

### 2.1 Properties

Properties appear in variable headers (PUBLISH included) as:

```text
Property Length (variable-byte integer) + property list
Each property: Property Identifier (variable-byte integer) + value
```

Common property identifiers:

| ID | Property | Packets | Description |
|----|----------|---------|-------------|
| 0x01 | Payload Format Indicator | PUBLISH, Will | 0=unspecified, 1=UTF-8 |
| 0x02 | Message Expiry Interval | PUBLISH, Will | Seconds; decremented on forward |
| 0x03 | Content Type | PUBLISH, Will | e.g. `application/json` |
| 0x08 | Response Topic | PUBLISH, Will | Request/response topic |
| 0x09 | Correlation Data | PUBLISH, Will | Binary correlation data |
| 0x0B | Subscription Identifier | PUBLISH, SUBSCRIBE | Subscription ID (1..268435455) |
| 0x11 | Session Expiry Interval | CONNECT, CONNACK, DISCONNECT | Seconds; 0 = delete on disconnect |
| 0x12 | Assigned Client Identifier | CONNACK | Server-assigned Client ID |
| 0x13 | Server Keep Alive | CONNACK | Server overrides Keep Alive |
| 0x15 | Authentication Method | CONNECT, CONNACK, AUTH | Enhanced auth method |
| 0x16 | Authentication Data | CONNECT, CONNACK, AUTH | Auth data |
| 0x17 | Request Problem Information | CONNECT | 0 = omit Reason String / User Property |
| 0x18 | Will Delay Interval | Will Properties | Delay before sending Will (seconds) |
| 0x19 | Request Response Information | CONNECT | Ask server for Response Information |
| 0x1A | Response Information | CONNACK | Information to build Response Topic |
| 0x1C | Server Reference | CONNACK, DISCONNECT | Suggested server to redirect to |
| 0x1F | Reason String | acknowledgements, DISCONNECT | Human-readable reason |
| 0x21 | Receive Maximum | CONNECT, CONNACK | Maximum concurrent unacked QoS1/2 PUBLISH |
| 0x22 | Topic Alias Maximum | CONNECT, CONNACK | Maximum topic alias value |
| 0x23 | Topic Alias | PUBLISH | Topic alias (non-zero) |
| 0x24 | Maximum QoS | CONNACK | Server QoS ceiling |
| 0x25 | Retain Available | CONNACK | Whether retained messages are supported |
| 0x26 | User Property | most packets | Repeatable UTF-8 key/value pairs |
| 0x27 | Maximum Packet Size | CONNECT, CONNACK | Maximum accepted packet size |
| 0x28 | Wildcard Subscription Available | CONNACK | Whether wildcard subscriptions are supported |
| 0x29 | Subscription Identifier Available | CONNACK | Whether subscription identifiers are supported |
| 0x2A | Shared Subscription Available | CONNACK | Whether shared subscriptions are supported |

Except for User Property, each property may appear at most once per packet; User Property may repeat and order is preserved.

### 2.2 Where Reason Codes Appear

- CONNACK: the Connect Reason Code byte.
- PUBACK / PUBREC / PUBREL / PUBCOMP / SUBACK / UNSUBACK / DISCONNECT / AUTH: after the Packet Identifier (or as the first byte) in the variable header.
- For success with no extra information, some packets may omit Reason Code and Properties (minimal remaining length); the receiver treats the missing code as success.

## 3. Control Packets in Detail

### 3.1 CONNECT

Variable header: Protocol Name (`"MQTT"`), Protocol Level (`5`), Connect Flags (same bit layout as 3.1.1, but bit1 is Clean Start), Keep Alive, **Properties**; payload: Client ID, Will Properties (if Will), Will Topic, Will Message, Username, Password.

Key points:

- **Clean Start = 1**: discard any existing session and start fresh; with Clean Start = 0 and an existing session, CONNACK returns `Session Present = 1`.
- **Session Expiry Interval**: how many seconds the session is kept after disconnect; 0 deletes it immediately, `0xFFFFFFFF` means never expire. DISCONNECT may carry a new Session Expiry Interval, but changing 0 → non-zero is rejected by the server (Protocol Error).
- **Receive Maximum**: how many unacknowledged QoS1/2 PUBLISH packets the client accepts; the server must pause delivery when exceeded.
- **Maximum Packet Size**: the largest packet the client accepts; the server must not send larger packets.
- **Request Response Information = 1**: the server may return Response Information in CONNACK for building request topics.
- **User Property `tenant`**: RobustMQ uses it for tenant resolution (higher priority than username / client_id prefixes, lower than port Advertiser — see [Multi-Tenancy](./MultiTenant)).

### 3.2 CONNACK

Variable header: Connect Acknowledge Flags (bit0 = Session Present), Reason Code, Properties (e.g. Assigned Client Identifier, Server Keep Alive, Receive Maximum, ...).

Main CONNACK reason codes:

| Code | Name | Meaning |
|------|------|---------|
| 0x00 | Success | Connected |
| 0x80 | Unspecified Error | Unspecified error |
| 0x81 | Malformed Packet | Malformed packet |
| 0x82 | Protocol Error | Protocol error |
| 0x83 | Implementation Specific Error | Implementation-specific error |
| 0x84 | Unsupported Protocol Version | Unsupported protocol level |
| 0x85 | Client Identifier Not Valid | Invalid Client ID |
| 0x86 | Bad User Name or Password | Bad credentials |
| 0x87 | Not Authorized | Not authorized |
| 0x88 | Server Unavailable | Server unavailable |
| 0x89 | Server Busy | Server busy |
| 0x8A | Banned | Client banned |
| 0x8C | Bad Authentication Method | Unsupported auth method |
| 0x90 | Topic Name Invalid | Invalid topic |
| 0x95 | Packet Too Large | Packet too large |
| 0x97 | Quota Exceeded | Quota exceeded |
| 0x99 | Payload Format Invalid | Invalid payload format |
| 0x9A | Retain Not Supported | Retain not supported |
| 0x9B | QoS Not Supported | QoS not supported |
| 0x9C | Use Another Server | Use another server (with Server Reference) |
| 0x9D | Server Moved | Server moved |
| 0x9F | Connection Rate Exceeded | Connection rate exceeded |

### 3.3 PUBLISH

Variable header: Topic Name (may be empty when a Topic Alias is established), Packet Identifier (QoS>0), Properties (message expiry, topic alias, response topic, correlation data, subscription identifier, content type, payload format, user properties), then payload.

- **Topic Alias**: after establishing an alias, the client may send an empty topic with the same alias and the server restores the original topic; alias 0 or exceeding Topic Alias Maximum is invalid.
- **Message Expiry Interval**: decremented by the time spent waiting as the server forwards it; expired messages are not delivered.
- **Subscription Identifier**: delivered PUBLISH packets carry the identifiers of matching subscriptions so clients can tell which subscription triggered the message.
- **Payload Format Indicator = 1**: the payload must be valid UTF-8; the server may reject otherwise.

PUBACK / PUBREC reason codes include `0x00 Success`, `0x10 No Matching Subscribers`, `0x80 Unspecified Error`, `0x83 Implementation Specific Error`, `0x87 Not Authorized`, `0x90 Topic Name Invalid`, `0x91 Packet Identifier In Use`, `0x97 Quota Exceeded`, `0x99 Payload Format Invalid`; `0x10` means the message was accepted but there are currently no matching subscribers.

### 3.4 PUBACK / PUBREC / PUBREL / PUBCOMP

In addition to the 3.1.1 handshake semantics, MQTT 5.0 adds a Reason Code and Properties after the Packet Identifier. If a PUBREC / PUBREL reason code is ≥ `0x80`, the QoS 2 sender should stop the PUBREL flow and treat it as a failure.

### 3.5 SUBSCRIBE / SUBACK

SUBSCRIBE variable header: Packet Identifier, Properties (only Subscription Identifier and User Property are allowed). Each payload entry is Topic Filter + **Subscription Options**:

```text
bit 7-6  Reserved (must be 0)
bit 5    Retain Handling: 0=send retained on every subscribe; 1=only on new subscription; 2=never
bit 4    Retain As Published: 1=keep the RETAIN flag; 0=clear it when delivering
bit 3    No Local: 1=do not receive messages published by yourself (must be 0 for shared subscriptions)
bit 2    Reserved (must be 0)
bit 1-0  QoS: 0 / 1 / 2
```

SUBACK payload contains one reason code per entry:

| Code | Meaning |
|------|---------|
| 0x00 / 0x01 / 0x02 | Success with granted QoS |
| 0x80 | Unspecified Error |
| 0x83 | Implementation Specific Error |
| 0x87 | Not Authorized |
| 0x8F | Topic Filter Invalid |
| 0x91 | Packet Identifier In Use |
| 0x97 | Quota Exceeded |
| 0x9E | Shared Subscriptions Not Supported |
| 0xA1 | Subscription Identifiers Not Supported |
| 0xA2 | Wildcard Subscriptions Not Supported |

**Shared subscriptions**: `$share/{group}/{filter}` is standardized in MQTT 5.0; subscribers in a group share messages. `$queue/{filter}` is the single-group shorthand (a RobustMQ extension). `No Local` is not allowed in shared subscriptions. See [Shared Subscription](./SharedSubscription).

### 3.6 UNSUBSCRIBE / UNSUBACK

UNSUBSCRIBE carries Packet Identifier, Properties (User Property), and a list of Topic Filters (wildcards allowed, non-empty). UNSUBACK payload contains per-filter reason codes: `0x00`, `0x11 No subscription existed`, `0x80`, `0x83`, `0x87`, `0x8F`, `0x91`.

### 3.7 PINGREQ / PINGRESP

Same as 3.1.1 — fixed header only. The server may override the requested Keep Alive with Server Keep Alive in CONNACK.

### 3.8 DISCONNECT

May be sent by either client or server. Variable header: Reason Code, Properties (Session Expiry Interval, Reason String, User Property, Server Reference).

Common DISCONNECT reason codes:

| Code | Name | Meaning |
|------|------|---------|
| 0x00 | Normal Disconnection | Normal disconnect (no Will) |
| 0x04 | Disconnect with Will Message | Normal disconnect but send Will |
| 0x80 | Unspecified Error | Unspecified error |
| 0x81 | Malformed Packet | Malformed packet |
| 0x82 | Protocol Error | Protocol error |
| 0x83 | Implementation Specific Error | Implementation-specific error |
| 0x87 | Not Authorized | Not authorized |
| 0x89 | Server Busy | Server busy |
| 0x8B | Server Shutting Down | Server shutting down |
| 0x8D | Keep Alive Timeout | Keep-alive timeout |
| 0x8E | Session Taken Over | Session taken over by a new connection |
| 0x8F | Topic Filter Invalid | Invalid topic filter |
| 0x90 | Topic Name Invalid | Invalid topic name |
| 0x93 | Receive Maximum Exceeded | Receive quota exceeded |
| 0x94 | Topic Alias Invalid | Invalid topic alias |
| 0x95 | Packet Too Large | Packet too large |
| 0x96 | Message Rate Too High | Message rate too high |
| 0x97 | Quota Exceeded | Quota exceeded |
| 0x98 | Administrative Action | Administrative action |
| 0x99 | Payload Format Invalid | Invalid payload format |
| 0x9A | Retain Not Supported | Retain not supported |
| 0x9B | QoS Not Supported | QoS not supported |
| 0x9C | Use Another Server | Use another server |
| 0x9D | Server Moved | Server moved |
| 0x9E | Shared Subscriptions Not Supported | Shared subscriptions not supported |
| 0xA0 | Maximum Connect Time | Maximum connect time reached |
| 0xA1 | Subscription Identifiers Not Supported | Subscription identifiers not supported |
| 0xA2 | Wildcard Subscriptions Not Supported | Wildcard subscriptions not supported |

The server may send DISCONNECT to report why it closes a connection (for example `0x8E` on session takeover, which RobustMQ implements).

### 3.9 AUTH

Used for enhanced authentication: after (or during) CONNECT the client sends AUTH with Authentication Method and Authentication Data, and the server replies with AUTH to continue the challenge; reason codes include `0x00 Success`, `0x18 Continue Authentication`, `0x19 Re-authenticate`.

## 4. Flow Control and Limits

| Mechanism | Description |
|-----------|-------------|
| Receive Maximum | Limits concurrent unacknowledged QoS1/2 packets per direction; exceeding it may trigger Protocol Error or DISCONNECT 0x93 |
| Maximum Packet Size | Negotiated both ways; packets larger than the peer's limit must not be sent |
| Topic Alias | 2-byte alias replaces long topic names; establish it ahead of time or in the same PUBLISH |
| Message Expiry Interval | Decremented while forwarded; expired messages are dropped |
| Server Keep Alive | Server may override Keep Alive in CONNACK |
| Request Problem Information | When 0, the server should avoid extra Reason String / User Property beyond the reason code |

## 5. Request/Response Pattern

1. The requester sets `Request Response Information = 1` in CONNECT; the server may return Response Information in CONNACK.
2. The requester publishes with `Response Topic` and `Correlation Data`.
3. The responder subscribes to the Response Topic and replies with the same `Correlation Data`.
4. The requester correlates responses with requests via Correlation Data.

RobustMQ passes these properties through on publish and delivery — see [Core Concepts](./MQTTCoreConcepts).

## 6. RobustMQ Implementation Notes

- Protocol levels: RobustMQ supports MQTT 3.1, 3.1.1 (level 4) and 5.0 (level 5).
- Tenant resolution: port Advertiser > `tenant` user-property > username prefix > client_id prefix > default tenant.
- Session expiry: Session Expiry Interval is supported; sessions are kept after disconnect per configuration and resumed on reconnect (Clean Start=0).
- Supported features: Topic Alias, Subscription Identifier, User Property, Message Expiry, Maximum Packet Size, Shared Subscription, retained messages, Will messages, No Local, Retain As Published, Retain Handling. See [MQTT Configuration](../Configuration/MQTTConfig.md) for settings.
- Throughput and latency baselines are reproducible with [MQTT Bench](../Bench/MQTT-Bench.md) and the [soak test](../Bench/MQTT-Soak.md).

## 7. See Also

- [MQTT 3.1.1 Protocol Tutorial](./MQTT311Protocol)
- [MQTT Core Concepts](./MQTTCoreConcepts)
- [Shared Subscription](./SharedSubscription)
- [Session Persistence](./SessionPersistence)
- [Multi-Tenancy](./MultiTenant)
