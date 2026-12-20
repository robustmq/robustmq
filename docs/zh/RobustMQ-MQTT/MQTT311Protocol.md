# MQTT 3.1.1 协议教程

> 本页按"报文结构 → 控制报文逐条解释 → 会话与状态 → 主题规则"的顺序讲解 MQTT 3.1.1（OASIS 标准，CONNECT 协议级别为 `4`），并结合 RobustMQ 的实现说明需要注意的细节。MQTT 5.0 的新增内容见 [MQTT 5.0 协议教程](./MQTT5Protocol)。

## 1. 协议模型

MQTT 是发布 / 订阅模型的消息协议，运行在 TCP（或 WebSocket 等可靠有序传输）之上：

- **Broker**：消息服务器，RobustMQ 的 MQTT 协议实现。
- **Client**：发布者、订阅者或两者兼具。
- **Topic**：用 `/` 分层组织的 UTF-8 字符串，例如 `factory/line3/temperature`。
- **QoS**：消息投递保证，0 / 1 / 2 三级。

一个 TCP 连接上可以承载多条应用消息；协议通过控制报文（Control Packet）交互，每个报文都以固定头开始，由固定头决定后续格式与长度。

## 2. 报文结构

### 2.1 固定头（Fixed Header）

所有控制报文都以固定头开始，最少 2 字节：

```text
bit     7  6  5  4  3  2  1  0
byte 1  |  报文类型 (4 bit)  | flags (4 bit) |
byte 2+ |       剩余长度（Remaining Length，变长编码） |
```

**报文类型（4 bit）**：

| 值 | 名称 | 方向 | 作用 |
|----|------|------|------|
| 1 | CONNECT | C → S | 客户端发起连接 |
| 2 | CONNACK | S → C | 连接确认 |
| 3 | PUBLISH | 双向 | 发布消息 |
| 4 | PUBACK | 双向 | QoS 1 发布确认 |
| 5 | PUBREC | 双向 | QoS 2 收到，进入释放阶段 |
| 6 | PUBREL | 双向 | QoS 2 释放请求 |
| 7 | PUBCOMP | 双向 | QoS 2 完成 |
| 8 | SUBSCRIBE | C → S | 订阅主题 |
| 9 | SUBACK | S → C | 订阅确认 |
| 10 | UNSUBSCRIBE | C → S | 取消订阅 |
| 11 | UNSUBACK | S → C | 取消订阅确认 |
| 12 | PINGREQ | C → S | 心跳请求 |
| 13 | PINGRESP | S → C | 心跳响应 |
| 14 | DISCONNECT | C → S | 客户端主动断开 |

**flags（4 bit）**：

- PUBLISH 报文：`DUP(bit3) | QoS(bit2-1) | RETAIN(bit0)`。
- PUBREL、SUBSCRIBE、UNSUBSCRIBE 必须为 `0010`。
- 其余报文必须为 `0000`。服务端收到非法 flags 时应断开连接。

**剩余长度（Remaining Length）**：可变长编码，每个字节低 7 位有效、最高位表示是否还有后续字节，最多 4 字节：

```text
长度 = Σ (byte & 0x7F) << (7 * i)
```

| 字节数 | 最大表示长度 |
|--------|--------------|
| 1 | 127 |
| 2 | 16,383 |
| 3 | 2,097,151 |
| 4 | 268,435,455 |

要编码 128：`128 = 0x80` → 低 7 位 `0x00 | 0x80`，下一个字节 `0x01` → 字节序列 `0x80 0x01`。

### 2.2 可变头（Variable Header）与载荷（Payload）

可变头内容随报文类型变化；载荷通常由 UTF-8 字符串、二进制数据和报文标识符（Packet Identifier，2 字节，仅 QoS>0 的 PUBLISH 及 SUBSCRIBE/UNSUBSCRIBE 等需要确认的报文使用）组成。

## 3. 控制报文逐条解释

### 3.1 CONNECT

CONNECT 的固定头 flags 固定为 0。可变头依次为：

| 字段 | 长度 | 说明 |
|------|------|------|
| Protocol Name | 6 字节字符串 | 固定为 `"MQTT"` |
| Protocol Level | 1 字节 | 3.1.1 为 `4` |
| Connect Flags | 1 字节 | 见下 |
| Keep Alive | 2 字节 | 心跳间隔（秒），0 表示关闭心跳 |
| Payload | 变长 | Client ID、Will、Username、Password |

**Connect Flags 位定义**：

```text
bit 7  User Name Flag
bit 6  Password Flag
bit 5  Will Retain
bit 4-3 Will QoS（00/01/10；11 非法）
bit 2  Will Flag
bit 1  Clean Session
bit 0  Reserved（必须为 0）
```

**载荷字段**（存在顺序固定）：Client Identifier、Will Topic、Will Message、User Name、Password。

要点：

- Client ID 必须是 1~23 个字符（[0-9a-zA-Z] 以外的字符服务端应允许）；若为空且 `Clean Session = 1`，服务端分配唯一 Client ID，并在 CONNACK `session present = 0` 返回（3.1.1 不返回分配的 ID，消费方需自行确定）。
- 若 `Will Flag = 1`，`Will QoS` 不能为 3，`Will Retain` 合法。
- 若 `User Name Flag = 0`，`Password Flag` 必须为 0。
- Keep Alive 的实际超时时间为 `Keep Alive × 1.5`；超过该时间没有任何报文，服务端断开连接（RobustMQ 还支持 `default_timeout` 连续超时次数配置）。
- RobustMQ 会在 CONNECT 阶段完成租户识别（端口 Advertiser > MQTT 5 `tenant` user-property > username 前缀 > client_id 前缀 > 默认租户，见 [多租户](./MultiTenant)），3.1.1 客户端可通过 `<tenant>@<real>` 前缀或 Advertiser 专用端口进入自定义租户。

### 3.2 CONNACK

固定头 flags 为 0，可变头 2 字节：

| 字节 | 含义 |
|------|------|
| Connect Acknowledge Flags | bit0 = Session Present，其余保留为 0 |
| Connect Return Code | 连接结果 |

| 返回码 | 名称 | 说明 |
|--------|------|------|
| 0 | Connection Accepted | 接受连接 |
| 1 | Unacceptable Protocol Version | 协议级别不支持 |
| 2 | Identifier Rejected | Client ID 不合法 |
| 3 | Server Unavailable | 服务不可用，可稍后重试 |
| 4 | Bad User Name or Password | 用户名或密码错误 |
| 5 | Not Authorized | 未授权 |

`Session Present` 只在 `Clean Session = 0` 且服务端已有该 Client ID 的会话时为 1；返回码非 0 时该位必须为 0。

### 3.3 PUBLISH

PUBLISH 的 flags 携带 `DUP`、`QoS`、`RETAIN`。可变头为 Topic Name（不允许通配符 `+` / `#`，不能为空）和（QoS>0 时的）Packet Identifier；其后为载荷字节。

- **QoS 0**：最多一次，发送即丢弃，无 Packet Identifier。
- **QoS 1**：至少一次，发送方保存报文直到收到 PUBACK；重发时 DUP=1。
- **QoS 2**：恰好一次，使用 PUBLISH → PUBREC → PUBREL → PUBCOMP 四步握手。
- **RETAIN**：服务端为每个主题保存最后一条保留消息，新订阅者订阅匹配主题时立即收到；发布空载荷的保留消息表示清除该主题的保留消息。

RobustMQ 在发布时会检查 `max_packet_size`、主题是否合法，并处理延迟发布（`$delay/`）、主题重写等扩展能力，见 [延迟发布](./DelayMessage)、[主题重写](./TopicRewrite)。

### 3.4 PUBACK

QoS 1 接收方收到 PUBLISH 后回复 PUBACK，仅含 Packet Identifier（对应 PUBLISH 的 ID）。同一时刻同一连接的 Packet Identifier 不能复用。

### 3.5 QoS 2 流程：PUBREC / PUBREL / PUBCOMP

```text
发送方                         接收方
PUBLISH(qos=2, pkid=N) ───────►
                        ◄───── PUBREC(pkid=N)   // 已收到，发布方可以释放原报文
PUBREL(pkid=N, flags=0010) ──►
                        ◄───── PUBCOMP(pkid=N)  // 完成，双方可复用 pkid
```

PUBREC / PUBREL / PUBCOMP 的 Packet Identifier 与 PUBLISH 相同；PUBREL 的固定头 flags 必须为 `0010`。RobustMQ 使用 pkid 状态表管理 QoS 1/2 的在途报文，并在会话内进行重试。

### 3.6 SUBSCRIBE / SUBACK

SUBSCRIBE 的固定头 flags 必须为 `0010`。可变头只有 Packet Identifier；载荷是至少一个 Topic Filter 与其 Requested QoS（1 字节，高 6 位保留必须为 0，低 2 位即 QoS）。

主题过滤器规则：

- `+` 匹配单层，如 `factory/+/temperature`。
- `#` 匹配多层且必须在末尾，如 `factory/#`。
- 通配符必须独占一层：`factory/line+`、`factory/#/x` 均非法。
- `$SYS/` 等以 `$` 开头的主题不被 `#` 和 `+` 默认匹配。

SUBACK 载荷是每个订阅对应的返回码：`0x00`（QoS 0）、`0x01`（QoS 1）、`0x02`（QoS 2）、`0x80`（失败）。返回码顺序与 SUBSCRIBE 中各 Topic Filter 的顺序一致。

同一次 SUBSCRIBE 中重复的 Topic Filter 按顺序分别处理；重复订阅同一过滤器时，以最后一次为准（RobustMQ 会更新已有订阅）。RobustMQ 额外支持 `$share/{group}/{filter}` 共享订阅与 `$exclusive/` 排他订阅，见 [共享订阅](./SharedSubscription)、[排他订阅](./ExclusiveSubscription)。

### 3.7 UNSUBSCRIBE / UNSUBACK

UNSUBSCRIBE 固定头 flags 为 `0010`，报文包含 Packet Identifier 和至少一个 Topic Filter。UNSUBACK 只返回 Packet Identifier。取消不存在的订阅也视为成功。

### 3.8 PINGREQ / PINGRESP

客户端在 Keep Alive 周期内无报文时发送 PINGREQ，服务端立即回 PINGRESP。两者都只有固定头（剩余长度 0）。RobustMQ 的超时检测在连续 `default_timeout` 次未收到心跳后断开连接。

### 3.9 DISCONNECT

固定头 flags 为 0，剩余长度 0。客户端发送后应关闭 TCP 连接。服务端收到 DISCONNECT 后：

- `Clean Session = 1`：丢弃会话状态（订阅、离线消息等）；
- `Clean Session = 0`：保留会话并标记离线，配合遗嘱消息（Will）的丢弃。

遗嘱消息的发送时机：连接异常断开（未发送 DISCONNECT、Keep Alive 超时、服务端主动断开等）。若客户端发送了正常 DISCONNECT，服务端不发送遗嘱。

## 4. 会话与状态

| 项目 | Clean Session = 1 | Clean Session = 0 |
|------|-------------------|-------------------|
| 会话是否存在 | 连接期间存在，断开即删 | 断线保留，重连恢复 |
| 订阅关系 | 不保留 | 保留 |
| QoS 1/2 未完成报文 | 不保留 | 保留并在重连后重发（DUP=1） |
| 离线消息 | 不缓存 | 按 Broker 策略缓存 |

**消息顺序**：对同一 Topic、同一 Client 的 QoS 1/2 消息，服务端必须按接收顺序投递；重传报文按原顺序发送。RobustMQ 的会话持久化与过期规则见 [会话持久化](./SessionPersistence)。

## 5. RobustMQ 使用示例

使用 `mosquitto` 命令行工具或 MQTTX 连接：

```bash
# 订阅
mosquitto_sub -h 127.0.0.1 -p 1883 -t 'factory/+/temperature' -q 1

# 发布 QoS 1 消息
mosquitto_pub -h 127.0.0.1 -p 1883 -t 'factory/line3/temperature' -m '{"value":36.5}' -q 1

# 保留消息
mosquitto_pub -h 127.0.0.1 -p 1883 -t 'factory/line3/status' -m 'online' -r
```

多租户场景下可通过端口 Advertiser 给租户分配独立端口（参见 [MQTT 配置说明](../Configuration/MQTTConfig.md)），或使用 `tenant_a@device001` 形式的 Client ID。

## 6. 延伸阅读

- [MQTT 5.0 协议教程](./MQTT5Protocol)
- [MQTT 核心概念](./MQTTCoreConcepts)
- [多租户](./MultiTenant)
- [MQTT 配置说明](../Configuration/MQTTConfig.md)
