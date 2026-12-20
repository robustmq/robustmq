# RobustMQ 下一阶段规划：聚焦主线，做减法

> 本文是 [2026 年 RoadMap（更新版）](./RoadMap-2026-Update.md) 的延续，明确下一阶段的方向、优先级和任务清单。

## 一、指导原则

**北极星：进入 Apache 基金会（Incubator）。**

围绕这个目标，优先级排序固定为：

> 协议完整性、稳定性、测试与文档 **>** 新功能

把精力放在让 RobustMQ 经得起生产使用和社区审阅的地方：协议行为正确、集群长期稳定、测试覆盖完整、文档清晰。

**收缩战线，把资源集中到三件事：**

1. **存储层稳定** —— 三种存储引擎长期可靠，跨协议数据路径可信；
2. **MQTT / Kafka 打磨到生产可用** —— 不追求协议广度，先把主线做扎实；
3. **mq9 回归本质** —— 轻量的 Agent 主题通信（邮箱 + 注册表 + NATS 语法），砍掉会把二进制撑大的向量检索。

节奏上保持**小版本持续交付**：稳定性和性能改进随做随发，不攒到大版本。

## 二、主线任务

### 1. 存储层稳定

目标：Memory / RocksDB / Segment 三种存储引擎长期稳定，ISR 与跨协议数据路径可信。

- [x] 补齐 **ISR 相关集成测试用例**（当前测试体系中唯一缺口）
- [x] Segment File 支持 **delete by offset**
- [ ] 三种存储类型全量回归：Read / Write / Shard 生命周期 / 消息级 TTL / 按 key 压缩
- [ ] ISR 故障演练：杀 leader、滚动重启、副本追平
- [ ] Review 存储层单测用例，全流程走查一遍
- [ ] 后续：**存储层直写 S3 等对象存储**（直写逻辑、缓存 / 写入 / 切换），验证冷热混合读写

### 2. MQTT 生产可用

目标：集群可正式使用，长时间运行稳定。

- [x] 修复 **auto subscribe bug**
- [x] **Advertiser 能力开发**：按端口识别 tenant
- [ ] **长期运行稳定测试**：发布 / 订阅连续运行几天，记录内存、连接、延迟曲线（已提供 `scripts/mqtt-soak.sh` 与 [使用文档](../Bench/MQTT-Soak.md)）
- [ ] 强化规则引擎（已修复 CEL 对非合法标识符字段名的处理）
- [ ] 增加连接器
- [x] 文档：官网补充 MQTT 3.1.1 / 5.0 协议教程（协议内容与逐条解释）
- [ ] 后续：文件传输、flow 预研

### 3. Kafka 生产可用

目标：核心读写路径稳定，主流客户端兼容。

- [x] **Advertiser 能力开发**（按监听端口识别 tenant，Metadata/FindCoordinator 广告同租户监听端口）
- [x] **压缩能力开发**：Produce 压缩批次解压与压缩类型协商（Fetch 按 topic `compression.type` 编码）
- [x] **Kafka 协议【第二轮】**
  - [x] Topic CRUD 相关
  - [x] 生产相关
  - [x] 消费相关
  - [x] Offset 相关
  - [x] 鉴权相关
- [x] 修复 `DescribeProducers(61)` 返回 `None` 导致客户端等待超时的问题（应返回空响应）
- [ ] 兼容性与稳定性：Java Client、官方 CLI 持续验证，补长稳与压测基线（Java Client 套件当前 86 个用例全绿）
- [ ] 暂缓：事务相关 API、KIP-932 share groups

### 4. mq9：轻量 Agent 主题通信

定位：**邮箱 + 注册表 + NATS 语法**。保持轻量，不做重型能力。

**做减法：**

- [x] **彻底删除向量检索与全文检索**：移除 `vector-search` feature 及其全部依赖（`lancedb` / `search-engine`、`fastembed` / `llm-engine`）——这些重依赖会把二进制撑得很大
- [x] **`semantic` 字段直接退役删除**，不做兼容保留；同步清理协议定义与 SDK
- [x] 保留并打磨轻量注册表：`AGENT.REGISTER` / `DISCOVER` / `REPORT` / `UNREGISTER`，仅保留结构化字段匹配（DISCOVER 支持 `skills` / `tags` 结构化过滤，列表分页修复）

**轻量通信能力：**

- [x] 按前缀规则将指定 Agent 消息写入指定 topic（Kafka 等协议可直接消费；meta 持久化 + raft 通知 + admin API + 启动加载 + 端到端集成测试）
- [x] **Fetch 的共享订阅**：单 Partition 的 Pull 模型（`MsgFetchReq.shared` + 按 group 串行化，拉取即提交 offset）
- [x] `unsub max_msgs` 支持（NATS 核心订阅 `UNSUB <sid> <max_msgs>` 自动退订）
- [x] `mq9-reply-to` header 携带回调 mailbox（入库到 protocol_data 与 Fetch `MsgItem.reply_to`）
- [x] mq9 接收消息时自动识别是否为 A2A 消息（入库 `protocol_data.mq9.is_a2a`，Fetch `MsgItem.is_a2a`）
- [x] 多租户识别完善（NATS/mq9 通过 CONNECT user `<tenant>@<user>` 前缀按连接识别租户）
- [x] 安全相关设计：审计、过滤、权限管理（ACL/黑名单 fail-closed、mq9 审计日志 `/api/mq9/audit-log/list`）
- [x] 限流支持（NATS/mq9 按连接发布限流 `nats_runtime.publish_rate_limit`）

**生态（按需推进）：**

- [ ] 公共 mq9 server + 可视化页面
- [ ] openclaw mq9 plugin、Hermes agent plugin
- [ ] 多语言 SDK 修改；LangChain & LangGraph SDK；CrewAI / AutoGen 集成
- [ ] mq9 SDK 默认支持 A2A / A2A SDK 支持 mq9；在 awesome-a2a 社区贡献
- [x] NATS 命令行 ping 不下发的问题（去掉握手阶段服务端主动 PING，心跳 PING 仅发给已握手且超过一个间隔的连接；`nats rtt` 通过）

### 5. 跨协议主线：MQTT ↔ Kafka 打通

目标：MQTT 写入、Kafka 消费同一份数据，从"能跑通"做到"生产可用"。

- [x] 跨协议一致性测试与边界场景修复（offset、顺序、不丢不重）——新增 `tests/tests/kafka/cross_protocol_test.rs` 覆盖 MQTT→Kafka、Kafka→MQTT、多分区双向一致性
- [ ] 高并发 MQTT 写入 + 高吞吐 Kafka 消费叠加场景的资源隔离与性能验证（已提供压测用例 `tests/tests/kafka/cross_protocol_load_test.rs` 与 `scripts/mqtt-kafka-load.sh`，待正式压测取基线）
- [x] 端到端可观测性：从 MQTT 写入到 Kafka 消费的全链路指标与大盘（Kafka 请求指标 + `grafana/robustmq-cross-protocol.json` + Observability 文档）

### 6. 对象存储适配

- [ ] 存储层直写 S3 等对象存储：直写逻辑、缓存 / 写入 / 切换
- [ ] 冷热混合访问下的读写路径稳定性与性能验证

## 三、明确暂缓 / 不做

- NATS JetStream（协议处理、存储模型）——放到最后
- Kafka 事务相关协议（AddPartitionsToTxn、AddOffsetsToTxn、EndTxn、TxnOffsetCommit、DescribeTransactions、ListTransactions 等）
- 存储层从 tokio 切换到 io_uring、存储模型对齐 redpanda
- payload 的向量 / 全文索引，以及 topic / shard 级索引开关
- Segment 数据异步导入 Iceberg

## 四、阶段划分与验收

| 阶段 | 内容 | 验收标准 |
|------|------|----------|
| 阶段 1：打底 | 存储层稳定 + mq9 瘦身 | ISR 测试补齐；delete by offset 完成；三种存储回归通过；向量 / 全文检索依赖从构建中移除、`semantic` 字段退役；长稳运行无异常 |
| 阶段 2：MQTT 打磨 | auto subscribe 修复、Advertiser、规则引擎 / 连接器、长稳测试 | MQTT 集成测试全绿；连续运行几天的稳定记录；文档更新 |
| 阶段 3：Kafka 打磨 | Advertiser、压缩、协议第二轮、DescribeProducers 修复 | Kafka Java 客户端测试全绿；长稳与压测基线 |
| 阶段 4：跨协议与对象存储 | MQTT ↔ Kafka 一致性 / 压测 / 可观测性；S3 直写；mq9 轻量功能 | 跨协议场景实测通过；S3 读写路径验证；跨协议可观测性就绪 |

每个阶段完成时：

- 单元测试与集成测试通过（`make test`、对应 `ig-test-*`）
- 行为变更同步更新中英文文档
- 性能 / 稳定性结果可复现并对外公布

## 五、面向 Apache 的工程要求

- **协议完整性**：已有协议行为以标准客户端验证为准，边缘场景（版本协商、错误码、边界值）逐个修正
- **测试体系**：新功能必须带单测 / 集成测试，长稳与压测脚本可复现
- **文档**：中英文同步，协议教程与使用指南补齐
- **社区**：规范 Issue / PR 模板与贡献流程，维护 Good First Issue，降低外部贡献门槛
- **可复现构建**：精简依赖，保持单一二进制、零外部依赖的部署体验
