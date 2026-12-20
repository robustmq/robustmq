# MQTT 5.0 协议教程

> 本页说明 MQTT 5.0 相对 MQTT 3.1.1 的报文变化、逐条控制报文解释以及新特性。3.1.1 的基础报文结构（固定头、可变长剩余长度、Topic 规则、QoS 流程、会话状态）见 [MQTT 3.1.1 协议教程](./MQTT311Protocol)；MQTT 5.0 在 CONNECT 中协议级别为 `5`。

## 1. 与 3.1.1 的主要变化

1. **原因码（Reason Code）**：所有确认类报文都携带原因码，可区分成功、无匹配订阅、未授权、配额超限等细粒度结果。
2. **属性（Properties）**：可变头 / 载荷引入属性集合，扩展会话过期、消息过期、主题别名、订阅标识符、用户属性、请求响应等能力。
3. **会话过期时间**：用 Session Expiry Interval 取代 `Clean Session` 的二元语义（CONNECT 中称为 Clean Start）。
4. **流量控制**：Receive Maximum、Maximum Packet Size、Topic Alias 等协商项。
5. **请求 / 响应模式**：Response Topic + Correlation Data，以及 CONNECT 的 Request Response Information。
6. **共享订阅**：`$share/{group}/{filter}` 标准化。
7. **增强认证**：AUTH 报文 + Authentication Method / Data。

## 2. 报文结构变化

### 2.1 属性（Properties）

属性出现在可变头（或 PUBLISH 的可变头）中，格式为：

```text
Property Length（可变长整数） + 属性列表
每个属性：Property Identifier（可变长整数） + 属性值
```

常用属性标识符：

| ID | 属性 | 适用报文 | 说明 |
|----|------|----------|------|
| 0x01 | Payload Format Indicator | PUBLISH, Will | 0=未指定，1=UTF-8 |
| 0x02 | Message Expiry Interval | PUBLISH, Will | 秒；转发时递减 |
| 0x03 | Content Type | PUBLISH, Will | 如 `application/json` |
| 0x08 | Response Topic | PUBLISH, Will | 请求 / 响应回调主题 |
| 0x09 | Correlation Data | PUBLISH, Will | 关联请求的二进制数据 |
| 0x0B | Subscription Identifier | PUBLISH, SUBSCRIBE | 订阅标识符（1..268435455） |
| 0x11 | Session Expiry Interval | CONNECT, CONNACK, DISCONNECT | 会话过期秒数，0=断开即删 |
| 0x12 | Assigned Client Identifier | CONNACK | 服务端分配的 Client ID |
| 0x13 | Server Keep Alive | CONNACK | 服务端覆盖 Keep Alive |
| 0x15 | Authentication Method | CONNECT, CONNACK, AUTH | 增强认证方法 |
| 0x16 | Authentication Data | CONNECT, CONNACK, AUTH | 认证数据 |
| 0x17 | Request Problem Information | CONNECT | 0 表示不需要 Reason String / User Property |
| 0x18 | Will Delay Interval | Will Properties | 遗嘱延迟发送秒数 |
| 0x19 | Request Response Information | CONNECT | 请求服务端返回 Response Information |
| 0x1A | Response Information | CONNACK | 响应信息，用于构造 Response Topic |
| 0x1C | Server Reference | CONNACK, DISCONNECT | 建议客户端切换的服务器地址 |
| 0x1F | Reason String | 各确认 / DISCONNECT | 人类可读原因 |
| 0x21 | Receive Maximum | CONNECT, CONNACK | 允许的最大未确认 QoS1/2 PUBLISH 数 |
| 0x22 | Topic Alias Maximum | CONNECT, CONNACK | 主题别名最大值 |
| 0x23 | Topic Alias | PUBLISH | 主题别名（非 0） |
| 0x24 | Maximum QoS | CONNACK | 服务端支持的 QoS 上限 |
| 0x25 | Retain Available | CONNACK | 是否支持保留消息 |
| 0x26 | User Property | 多数报文 | 可重复的 UTF-8 键值对 |
| 0x27 | Maximum Packet Size | CONNECT, CONNACK | 可接受的最大报文长度 |
| 0x28 | Wildcard Subscription Available | CONNACK | 是否支持通配符订阅 |
| 0x29 | Subscription Identifier Available | CONNACK | 是否支持订阅标识符 |
| 0x2A | Shared Subscription Available | CONNACK | 是否支持共享订阅 |

除 User Property 外，同一属性在一个报文中只能出现一次；User Property 可重复且保留顺序。

### 2.2 原因码的放置位置

- CONNACK：Reason Code 在 Connect Reason Code 字节。
- PUBACK / PUBREC / PUBREL / PUBCOMP / SUBACK / UNSUBACK / DISCONNECT / AUTH：在报文前半部分紧随 Packet Identifier（或直接作为首字节）。
- 成功且无附加信息时，部分报文允许省略 Reason Code 与属性（剩余长度最小化），接收方按成功处理。

## 3. 控制报文逐条解释

### 3.1 CONNECT

可变头：Protocol Name（`"MQTT"`）、Protocol Level（`5`）、Connect Flags（同 3.1.1 位布局，但 bit1 变为 Clean Start）、Keep Alive、**Properties**；载荷：Client ID、Will Properties（若有 Will）、Will Topic、Will Message、Username、Password。

关键点：

- **Clean Start = 1**：丢弃已有会话（若有），从新会话开始；`Clean Start = 0` 且服务端存在会话时 CONNACK `Session Present = 1`。
- **Session Expiry Interval**：会话在断开后保留的秒数；0 表示断开即删除，`0xFFFFFFFF` 表示永不过期。DISCONNECT 可携带新的会话过期时间，但 0 → 非 0 的修改会被服务端拒绝（Protocol Error）。
- **Receive Maximum**：客户端允许的未确认 PUBLISH（QoS1/2）数量，服务端超过该数量时应暂停投递。
- **Maximum Packet Size**：客户端声明的最大报文大小，服务端不得发送超过该大小的报文。
- **Request Response Information = 1**：服务端可在 CONNACK 返回 Response Information，用于构造请求主题。
- **User Property `tenant`**：RobustMQ 用于租户识别（优先级高于 username / client_id 前缀，低于端口 Advertiser，见 [多租户](./MultiTenant)）。

### 3.2 CONNACK

可变头：Connect Acknowledge Flags（bit0 = Session Present）、Reason Code、Properties（如 Assigned Client Identifier、Server Keep Alive、Receive Maximum 等）。

主要 CONNACK 原因码：

| 原因码 | 名称 | 含义 |
|--------|------|------|
| 0x00 | Success | 连接成功 |
| 0x80 | Unspecified Error | 未指定错误 |
| 0x81 | Malformed Packet | 报文格式错误 |
| 0x82 | Protocol Error | 协议错误 |
| 0x83 | Implementation Specific Error | 实现相关错误 |
| 0x84 | Unsupported Protocol Version | 协议版本不支持 |
| 0x85 | Client Identifier Not Valid | Client ID 不合法 |
| 0x86 | Bad User Name or Password | 用户名或密码错误 |
| 0x87 | Not Authorized | 未授权 |
| 0x88 | Server Unavailable | 服务端不可用 |
| 0x89 | Server Busy | 服务端繁忙 |
| 0x8A | Banned | 客户端被封禁 |
| 0x8C | Bad Authentication Method | 认证方式不支持 |
| 0x90 | Topic Name Invalid | 主题非法 |
| 0x95 | Packet Too Large | 报文过大 |
| 0x97 | Quota Exceeded | 配额超限 |
| 0x99 | Payload Format Invalid | 载荷格式非法 |
| 0x9A | Retain Not Supported | 不支持保留消息 |
| 0x9B | QoS Not Supported | QoS 不支持 |
| 0x9C | Use Another Server | 使用其它服务器（配合 Server Reference） |
| 0x9D | Server Moved | 服务器已迁移 |
| 0x9F | Connection Rate Exceeded | 连接速率超限 |

### 3.3 PUBLISH

可变头：Topic Name（当 Topic Alias 已建立时可为空字符串）、Packet Identifier（QoS>0）、Properties（消息过期、主题别名、响应主题、关联数据、订阅标识符、内容类型、载荷格式、用户属性等），载荷为消息体。

- **Topic Alias**：建立别名后，客户端可发送空主题名 + 同一别名，服务端还原为原主题；别名 0 非法，超过 Topic Alias Maximum 非法。
- **Message Expiry Interval**：服务端转发时按已等待时间递减，过期消息不再投递。
- **Subscription Identifier**：服务端把匹配订阅的标识符附加到投递的 PUBLISH 上，客户端可据此区分是哪条订阅触发的消息。
- **Payload Format Indicator = 1**：载荷必须是合法 UTF-8，否则服务端可拒绝。

PUBACK / PUBREC 的可能原因码包括 `0x00 Success`、`0x10 No Matching Subscribers`、`0x80 Unspecified Error`、`0x83 Implementation Specific Error`、`0x87 Not Authorized`、`0x90 Topic Name Invalid`、`0x91 Packet Identifier In Use`、`0x97 Quota Exceeded`、`0x99 Payload Format Invalid` 等；`0x10` 表示消息已接收但当前没有匹配订阅者。

### 3.4 PUBACK / PUBREC / PUBREL / PUBCOMP

除 Situation 中的 3.1.1 握手语义外，MQTT 5.0 在 Packet Identifier 后附加 Reason Code 与 Properties。若 PUBREC / PUBREL 的原因码 ≥ `0x80`，QoS 2 发送方应终止后续 PUBREL 流程并按失败处理。

### 3.5 SUBSCRIBE / SUBACK

SUBSCRIBE 可变头：Packet Identifier、Properties（仅 Subscription Identifier 与 User Property 可用）。载荷每项为 Topic Filter + **Subscription Options**：

```text
bit 7-6  Reserved（必须 0）
bit 5    Retain Handling：0=每次订阅都发送保留消息；1=仅新订阅时发送；2=从不发送
bit 4    Retain As Published：1=保持发布时的 RETAIN 标记；0=投递时清除
bit 3    No Local：1=不接收自己发布的消息（共享订阅中不可为 1）
bit 2    Reserved（必须 0）
bit 1-0  QoS：0 / 1 / 2
```

SUBACK 载荷为逐项原因码：

| 原因码 | 含义 |
|--------|------|
| 0x00 / 0x01 / 0x02 | 成功，授予的 QoS |
| 0x80 | Unspecified Error |
| 0x83 | Implementation Specific Error |
| 0x87 | Not Authorized |
| 0x8F | Topic Filter Invalid |
| 0x91 | Packet Identifier In Use |
| 0x97 | Quota Exceeded |
| 0x9E | Shared Subscriptions Not Supported |
| 0xA1 | Subscription Identifiers Not Supported |
| 0xA2 | Wildcard Subscriptions Not Supported |

**共享订阅**：`$share/{group}/{filter}` 在 MQTT 5.0 中成为标准语法，组内订阅者竞争消费；`$queue/{filter}` 是只有一个组的简写（RobustMQ 扩展）。共享订阅不支持 `No Local`。RobustMQ 的实现见 [共享订阅](./SharedSubscription)。

### 3.6 UNSUBSCRIBE / UNSUBACK

UNSUBSCRIBE 携带 Packet Identifier、Properties（User Property）和 Topic Filter 列表（允许通配符，但不能为空）。UNSUBACK 的载荷是逐个原因码：`0x00`、`0x11 No subscription existed`、`0x80`、`0x83`、`0x87`、`0x8F`、`0x91`。

### 3.7 PINGREQ / PINGRESP

与 3.1.1 相同，只有固定头。服务端可通过 CONNACK 的 Server Keep Alive 覆盖客户端请求的 Keep Alive。

### 3.8 DISCONNECT

客户端或服务端都可发送。可变头：Reason Code、Properties（Session Expiry Interval、Reason String、User Property、Server Reference）。

常见 DISCONNECT 原因码：

| 原因码 | 名称 | 说明 |
|--------|------|------|
| 0x00 | Normal Disconnection | 正常断开（不发送遗嘱） |
| 0x04 | Disconnect with Will Message | 正常断开但要求发送遗嘱 |
| 0x80 | Unspecified Error | 未指定错误 |
| 0x81 | Malformed Packet | 格式错误 |
| 0x82 | Protocol Error | 协议错误 |
| 0x83 | Implementation Specific Error | 实现相关 |
| 0x87 | Not Authorized | 未授权 |
| 0x89 | Server Busy | 服务端繁忙 |
| 0x8B | Server Shutting Down | 服务端关机 |
| 0x8D | Keep Alive Timeout | 心跳超时 |
| 0x8E | Session Taken Over | 会话被新连接接管 |
| 0x8F | Topic Filter Invalid | 主题过滤器非法 |
| 0x90 | Topic Name Invalid | 主题名非法 |
| 0x93 | Receive Maximum Exceeded | 超过接收配额 |
| 0x94 | Topic Alias Invalid | 主题别名非法 |
| 0x95 | Packet Too Large | 报文过大 |
| 0x96 | Message Rate Too High | 消息速率过高 |
| 0x97 | Quota Exceeded | 配额超限 |
| 0x98 | Administrative Action | 管理操作 |
| 0x99 | Payload Format Invalid | 载荷格式非法 |
| 0x9A | Retain Not Supported | 不支持保留消息 |
| 0x9B | QoS Not Supported | QoS 不支持 |
| 0x9C | Use Another Server | 使用其它服务器 |
| 0x9D | Server Moved | 服务器已迁移 |
| 0x9E | Shared Subscriptions Not Supported | 不支持共享订阅 |
| 0xA0 | Maximum Connect Time | 连接时长超限 |
| 0xA1 | Subscription Identifiers Not Supported | 不支持订阅标识符 |
| 0xA2 | Wildcard Subscriptions Not Supported | 不支持通配符订阅 |

服务端可发送 DISCONNECT 告知客户端断开原因（例如会话被接管时发送 `0x8E`，RobustMQ 即按此实现）。

### 3.9 AUTH

用于增强认证：客户端在成功 CONNECT 后（或期间）发送 AUTH 报文，携带 Authentication Method 与 Authentication Data，服务端返回 AUTH 继续挑战；原因码包括 `0x00 Success`、`0x18 Continue Authentication`、`0x19 Re-authenticate`。

## 4. 流量控制与限制

| 机制 | 说明 |
|------|------|
| Receive Maximum | 限制单向并发未确认 QoS1/2 报文数，超出可能触发 Protocol Error 或 DISCONNECT 0x93 |
| Maximum Packet Size | 双向协商，超过对方声明大小的报文不可发送 |
| Topic Alias | 用 2 字节别名替换长主题名，需提前或同报文建立别名 |
| Message Expiry Interval | 消息过期时间随转发递减；过期后丢弃 |
| Server Keep Alive | 服务端可在 CONNACK 修改 Keep Alive |
| Request Problem Information | 置 0 时服务端应尽量避免在原因码之外附加 Reason String / User Property |

## 5. 请求 / 响应模式

1. 请求方 CONNECT 时设置 `Request Response Information = 1`，服务端可在 CONNACK 返回 Response Information。
2. 请求方发布消息时携带 `Response Topic` 和 `Correlation Data`。
3. 响应方订阅 `Response Topic`，回复时在 PUBLISH 中携带相同的 `Correlation Data`。
4. 请求方根据 Correlation Data 关联请求与响应。

RobustMQ 支持上述属性透传与订阅 / 投递，见 [请求/响应示例](../RobustMQ-MQTT/MQTTCoreConcepts)。

## 6. 与 RobustMQ 相关的实现说明

- 协议级别：RobustMQ 同时支持 MQTT 3.1、3.1.1（level 4）与 5.0（level 5）。
- 租户识别：端口 Advertiser > `tenant` user-property > username 前缀 > client_id 前缀 > 默认租户。
- 会话过期：支持 Session Expiry Interval，断开后会话按配置保留并在重连（Clean Start=0）后恢复。
- 特性支持：Topic Alias、Subscription Identifier、User Property、Message Expiry、Maximum Packet Size、Shared Subscription、保留消息、遗嘱消息、No Local、Retain As Published、Retain Handling 均已支持；详细配置见 [MQTT 配置说明](../Configuration/MQTTConfig.md)。
- 吞吐与延迟基线可用 [MQTT Bench](../Bench/MQTT-Bench.md) 与 [长稳测试](../Bench/MQTT-Soak.md) 复现。

## 7. 延伸阅读

- [MQTT 3.1.1 协议教程](./MQTT311Protocol)
- [MQTT 核心概念](./MQTTCoreConcepts)
- [共享订阅](./SharedSubscription)
- [会话持久化](./SessionPersistence)
- [多租户](./MultiTenant)
