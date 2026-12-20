const items = [
    {
        text: "简介",
        collapsed: true,
        items: [
            { text: "是什么", link: "/zh/OverView/What-is-RobustMQ" },
            { text: "为什么", link: "/zh/OverView/Why-RobustMQ" },
            { text: "技术哲学", link: "/zh/Blogs/83" },
            { text: "还在路上", link: "/zh/OverView/SignYourName" },
            {
                text: "和主流MQ的对比",
                collapsed: true,
                items: [
                    { text: "和 Kafka 对比", link: "/zh/OverView/Diff-kafka" },
                    { text: "和 Pulsar 对比", link: "/zh/OverView/Diff-pulsar" },
                    { text: "和 NATS 对比", link: "/zh/OverView/Diff-nats" },
                    { text: "和 Redpanda 对比", link: "/zh/OverView/Diff-redpanda" },
                    { text: "和 Iggy 对比", link: "/zh/OverView/Diff-iggy" },
                    { text: "RobustMQ 和现有MQ的对比", link: "/zh/OverView/Summary" },
                ],
            },
            {
                text: "版本计划",
                collapsed: true,
                items: [
                    { text: "2026 年 RoadMap（更新版）", link: "/zh/OverView/RoadMap-2026-Update" },
                    { text: "2026 年 RoadMap（原版）", link: "/zh/OverView/RoadMap-2026" },
                    { text: "2025 年 RoadMap", link: "/zh/OverView/RoadMap-2025" },
                    { text: "MQTT Release 计划", link: "/zh/OverView/MQTT-Release" },
                    { text: "Good First Issue", link: "/zh/OverView/Good-First-Issue" },
                ],
            },
        ],
    },
    {
        text: "快速启动",
        collapsed: true,
        items: [
            { text: "快速安装", link: "/zh/QuickGuide/Quick-Install" },
            { text: "体验 MQTT", link: "/zh/QuickGuide/Experience-MQTT" },
            { text: "体验 Kafka", link: "/zh/QuickGuide/Experience-Kafka" },
            { text: "体验 NATS Core", link: "/zh/QuickGuide/Experience-NATS" },
            { text: "体验 mq9", link: "/zh/QuickGuide/Experience-MQ9" },
            { text: "体验 AMQP", link: "/zh/QuickGuide/Experience-AMQP" },
            { text: "公共 Server", link: "/zh/QuickGuide/PublicMqttServer" },
        ],
    },
    {
        text: "安装部署",
        collapsed: true,
        items: [
            { text: "二进制运行", link: "/zh/InstallationDeployment/Binary-Deployment" },
            { text: "Docker 模式", link: "/zh/InstallationDeployment/Docker-Deployment" },
            { text: "K8S 模式", link: "/zh/InstallationDeployment/Kubernetes-Operator" },
        ],
    },
    {
        text: "系统架构",
        collapsed: true,
        items: [
            { text: "架构概览", link: "/zh/Architect/Overall-Architecture" },
            { text: "Meta Service", link: "/zh/Architect/MetaService-Architecture" },
            { text: "Schema Registry", link: "/zh/Architect/Schema-Registry-Architecture" },
            { text: "Storage Adapter", link: "/zh/Architect/StorageAdapter-Architecture" },
            { text: "Storage Engine", link: "/zh/Architect/StorageEngine-Architecture" },
            { text: "Connector", link: "/zh/Architect/Connector-Architecture" },
            { text: "多协议架构", link: "/zh/Architect/MultiProtocol-Architecture" },
            { text: "协议编解码", link: "/zh/Architect/Protocol-Architecture" },
            { text: "插件化存储", link: "/zh/Architect/PluggableStorage-Architecture" },
        ],
    },
    {
        text: "RobustMQ MQTT",
        collapsed: true,
        items: [
            { text: "概览", link: "/zh/RobustMQ-MQTT/Overview" },
            { text: "MQTT 核心概念", link: "/zh/RobustMQ-MQTT/MQTTCoreConcepts" },
            { text: "多租户", link: "/zh/RobustMQ-MQTT/MultiTenant" },
            { text: "MQTT 系统架构", link: "/zh/RobustMQ-MQTT/SystemArchitecture" },
            {
                text: "协议教程",
                collapsed: true,
                items: [
                    { text: "MQTT 3.1.1 协议教程", link: "/zh/RobustMQ-MQTT/MQTT311Protocol" },
                    { text: "MQTT 5.0 协议教程", link: "/zh/RobustMQ-MQTT/MQTT5Protocol" },
                ],
            },
            {
                text: "核心功能",
                collapsed: true,
                items: [
                    { text: "共享订阅", link: "/zh/RobustMQ-MQTT/SharedSubscription" },
                    { text: "保留消息", link: "/zh/RobustMQ-MQTT/RetainMessage" },
                    { text: "遗嘱消息", link: "/zh/RobustMQ-MQTT/WillMessage" },
                    { text: "排他订阅", link: "/zh/RobustMQ-MQTT/ExclusiveSubscription" },
                    { text: "延迟发布", link: "/zh/RobustMQ-MQTT/DelayMessage" },
                    { text: "自动订阅", link: "/zh/RobustMQ-MQTT/AutoSubscription" },
                    { text: "主题重写", link: "/zh/RobustMQ-MQTT/TopicRewrite" },
                    { text: "通配符订阅", link: "/zh/RobustMQ-MQTT/WildcardSubscription" },
                    { text: "会话持久化", link: "/zh/RobustMQ-MQTT/SessionPersistence" },
                    { text: "连接抖动", link: "/zh/RobustMQ-MQTT/FlappingDetect" },
                    { text: "系统告警", link: "/zh/RobustMQ-MQTT/SystemAlarm.md" },
                    { text: "系统主题", link: "/zh/RobustMQ-MQTT/SystemTopic" },
                ],
            },
            {
                text: "安全",
                collapsed: true,
                items: [
                    {
                        text: "数据源",
                        collapsed: true,
                        items: [
                            { text: "概览", link: "/zh/RobustMQ-MQTT/Security/DataSource" },
                            { text: "内置数据源（Meta Service）", link: "/zh/RobustMQ-MQTT/Security/DataSource/BuiltIn" },
                            { text: "MySQL", link: "/zh/RobustMQ-MQTT/Security/DataSource/MySQL" },
                            { text: "PostgreSQL", link: "/zh/RobustMQ-MQTT/Security/DataSource/PostgreSQL" },
                            { text: "Redis", link: "/zh/RobustMQ-MQTT/Security/DataSource/Redis" },
                            { text: "MongoDB", link: "/zh/RobustMQ-MQTT/Security/DataSource/MongoDB" },
                            { text: "HTTP", link: "/zh/RobustMQ-MQTT/Security/DataSource/HTTP" },
                        ]
                    },
                    {
                        text: "认证",
                        collapsed: true,
                        items: [
                            { text: "概览", link: "/zh/RobustMQ-MQTT/Security/Authentication" },
                            { text: "Password", link: "/zh/RobustMQ-MQTT/Security/Authentication-Password" },
                            { text: "JWT", link: "/zh/RobustMQ-MQTT/Security/Authentication-JWT" },
                        ]
                    },
                    { text: "授权", link: "/zh/RobustMQ-MQTT/Security/Authorization" },
                    { text: "黑名单", link: "/zh/RobustMQ-MQTT/Security/Blacklist" },
                ]
            },
      { text: "MQTTX 测试指南", link: "/zh/RobustMQ-MQTT/MQTTX-Guide" },
      {
        text: "客户端 SDK",
        collapsed: true,
        items: [
          { text: "使用 C SDK 连接", link: "/zh/RobustMQ-MQTT/SDK/c-sdk" },
          { text: "使用 Java SDK 连接", link: "/zh/RobustMQ-MQTT/SDK/java-sdk" },
          { text: "使用 Go SDK 连接", link: "/zh/RobustMQ-MQTT/SDK/go-sdk" },
          { text: "使用 Python SDK 连接", link: "/zh/RobustMQ-MQTT/SDK/python-sdk" },
          { text: "使用 JavaScript SDK 连接", link: "/zh/RobustMQ-MQTT/SDK/javascript-sdk" },
        ],
      },
      {
        text: "参考指南",
        collapsed: true,
        items: [
          { text: "MQTT 教程", link: "https://www.emqx.com/zh/mqtt-guide" },
          { text: "MQTT 5.0 协议", link: "https://docs.oasis-open.org/mqtt/mqtt/v5.0/mqtt-v5.0.html" },
          { text: "MQTT 3.1.1 协议", link: "https://docs.oasis-open.org/mqtt/mqtt/v3.1.1/mqtt-v3.1.1.html" },
          { text: "MQTT 术语", link: "https://docs.oasis-open.org/mqtt/mqtt/v5.0/os/mqtt-v5.0-os.html#_Toc3901003" },
          { text: "MQTT 5.0 特性", link: "https://www.emqx.com/zh/blog/introduction-to-mqtt-5" },
          { text: "MQTT 原因码", link: "https://www.emqx.com/en/blog/mqtt5-new-features-reason-code-and-ack" },
        ],
      },
    ],
  },

  {
    text: "ROBUSTMQ MQ9",
    link: "https://mq9.robustmq.com/zh/docs/overview",
  },

  {
    text: "RobustMQ NATS",
    collapsed: true,
    items: [
      { text: "概览", link: "/zh/nats/Overview" },
      { text: "快速开始", link: "/zh/nats/QuickStart" },
      { text: "NATS Core", link: "/zh/nats/NatsCore" },
      { text: "JetStream", link: "/zh/nats/JetStream" },
      { text: "SDK 接入", link: "/zh/nats/SDK" },
    ],
  },

  {
    text: "RobustMQ Kafka",
    collapsed: true,
    items: [
      { text: "概览", link: "/zh/RobustMQ-Kafka/Overview" },
      { text: "核心概念", link: "/zh/RobustMQ-Kafka/KafkaCoreConcepts" },
      { text: "系统架构", link: "/zh/RobustMQ-Kafka/SystemArchitecture" },
      { text: "协议支持", link: "/zh/RobustMQ-Kafka/Protocol" },
      { text: "快速开始", link: "/zh/RobustMQ-Kafka/QuickStart" },
      { text: "命令行指南", link: "/zh/RobustMQ-Kafka/CLI-Guide" },
      {
        text: "消息",
        collapsed: true,
        items: [
          { text: "生产", link: "/zh/RobustMQ-Kafka/Producer" },
          { text: "幂等 Producer", link: "/zh/RobustMQ-Kafka/Idempotence" },
          { text: "消费", link: "/zh/RobustMQ-Kafka/Consumer" },
          { text: "消费组", link: "/zh/RobustMQ-Kafka/ConsumerGroup" },
          { text: "新一代消费组 (KIP-848)", link: "/zh/RobustMQ-Kafka/ConsumerGroupNext" },
          { text: "位点管理", link: "/zh/RobustMQ-Kafka/OffsetManagement" },
        ],
      },
      {
        text: "存储",
        collapsed: true,
        items: [
          { text: "存储模型", link: "/zh/RobustMQ-Kafka/Storage" },
          { text: "数据删除与保留", link: "/zh/RobustMQ-Kafka/DeleteRecords" },
        ],
      },
      {
        text: "安全",
        collapsed: true,
        items: [
          { text: "概览", link: "/zh/RobustMQ-Kafka/Security/Overview" },
          { text: "SASL/SCRAM 认证", link: "/zh/RobustMQ-Kafka/Security/Authentication-SASL-SCRAM" },
          { text: "授权 (ACL)", link: "/zh/RobustMQ-Kafka/Security/Authorization-ACL" },
          { text: "客户端配额", link: "/zh/RobustMQ-Kafka/Security/Quota" },
          { text: "委托令牌", link: "/zh/RobustMQ-Kafka/Security/DelegationToken" },
        ],
      },
      {
        text: "配置",
        collapsed: true,
        items: [
          { text: "Broker 配置", link: "/zh/RobustMQ-Kafka/Configuration/BrokerConfig" },
          { text: "Topic 配置", link: "/zh/RobustMQ-Kafka/Configuration/TopicConfig" },
          { text: "集群动态配置", link: "/zh/RobustMQ-Kafka/Configuration/DynamicConfig" },
        ],
      },
      {
        text: "运维",
        collapsed: true,
        items: [
          { text: "集群与 Controller", link: "/zh/RobustMQ-Kafka/Operations/ClusterAndController" },
          { text: "广告地址", link: "/zh/RobustMQ-Kafka/Operations/AdvertisedListeners" },
          { text: "部署", link: "/zh/RobustMQ-Kafka/Operations/Deployment" },
        ],
      },
      {
        text: "客户端 SDK",
        collapsed: true,
        items: [
          { text: "Java 客户端", link: "/zh/RobustMQ-Kafka/SDK/java-client" },
        ],
      },
      { text: "兼容性与限制", link: "/zh/RobustMQ-Kafka/Compatibility-and-Limitations" },
      { text: "路线图", link: "/zh/RobustMQ-Kafka/Roadmap" },
    ],
  },

  {
    text: "RobustMQ AMQP",
    collapsed: true,
    items: [
      { text: "概览", link: "/zh/RobustMQ-AMQP/Overview" },
      { text: "核心概念", link: "/zh/RobustMQ-AMQP/AMQPCoreConcepts" },
      { text: "系统架构", link: "/zh/RobustMQ-AMQP/SystemArchitecture" },
      { text: "协议支持", link: "/zh/RobustMQ-AMQP/Protocol" },
      { text: "快速开始", link: "/zh/RobustMQ-AMQP/QuickStart" },
      {
        text: "消息",
        collapsed: true,
        items: [
          { text: "发布", link: "/zh/RobustMQ-AMQP/Publishing" },
          { text: "消费", link: "/zh/RobustMQ-AMQP/Consuming" },
          { text: "共享队列组", link: "/zh/RobustMQ-AMQP/SharedQueueGroup" },
          { text: "消息确认", link: "/zh/RobustMQ-AMQP/Acknowledgement" },
          { text: "Publisher Confirm", link: "/zh/RobustMQ-AMQP/PublisherConfirms" },
        ],
      },
      {
        text: "存储",
        collapsed: true,
        items: [
          { text: "存储模型", link: "/zh/RobustMQ-AMQP/Storage" },
          { text: "队列清空与删除", link: "/zh/RobustMQ-AMQP/QueuePurgeAndDelete" },
        ],
      },
      {
        text: "安全",
        collapsed: true,
        items: [
          { text: "概览", link: "/zh/RobustMQ-AMQP/Security/Overview" },
          { text: "认证(SASL)", link: "/zh/RobustMQ-AMQP/Security/Authentication-SASL" },
        ],
      },
      {
        text: "配置",
        collapsed: true,
        items: [
          { text: "Broker 配置", link: "/zh/RobustMQ-AMQP/Configuration/BrokerConfig" },
          { text: "Exchange 与 Queue 声明参数", link: "/zh/RobustMQ-AMQP/Configuration/ExchangeAndQueueConfig" },
        ],
      },
      {
        text: "客户端 SDK",
        collapsed: true,
        items: [
          { text: "Java 客户端", link: "/zh/RobustMQ-AMQP/SDK/java-client" },
        ],
      },
      { text: "兼容性与限制", link: "/zh/RobustMQ-AMQP/Compatibility-and-Limitations" },
      { text: "路线图", link: "/zh/RobustMQ-AMQP/Roadmap" },
    ],
  },

  {
    text: "RobustMQ 数据处理",
    collapsed: true,
    items: [
      { text: "概览", link: "/zh/RuleEngine/Introduction" },
      {
        text: "连接器",
        collapsed: true,
        items: [
          { text: "概述", link: "/zh/RobustMQ-MQTT/Bridge/Overview" },
          { text: "本地文件", link: "/zh/RobustMQ-MQTT/Bridge/LocalFile" },
          { text: "Kafka", link: "/zh/RobustMQ-MQTT/Bridge/Kafka" },
          { text: "Pulsar", link: "/zh/RobustMQ-MQTT/Bridge/Pulsar" },
          { text: "RabbitMQ", link: "/zh/RobustMQ-MQTT/Bridge/RabbitMQ" },
          { text: "GreptimeDB", link: "/zh/RobustMQ-MQTT/Bridge/GreptimeDB" },
          { text: "PostgreSQL", link: "/zh/RobustMQ-MQTT/Bridge/PostgreSQL" },
          { text: "MySQL", link: "/zh/RobustMQ-MQTT/Bridge/MySQL" },
          { text: "MongoDB", link: "/zh/RobustMQ-MQTT/Bridge/MongoDB" },
          { text: "Elasticsearch", link: "/zh/RobustMQ-MQTT/Bridge/Elasticsearch" },
          { text: "Redis", link: "/zh/RobustMQ-MQTT/Bridge/Redis" },
          { text: "Webhook", link: "/zh/RobustMQ-MQTT/Bridge/Webhook" },
          { text: "OpenTSDB", link: "/zh/RobustMQ-MQTT/Bridge/OpenTSDB" },
          { text: "MQTT 桥接", link: "/zh/RobustMQ-MQTT/Bridge/MQTT" },
          { text: "ClickHouse", link: "/zh/RobustMQ-MQTT/Bridge/ClickHouse" },
          { text: "InfluxDB", link: "/zh/RobustMQ-MQTT/Bridge/InfluxDB" },
          { text: "Cassandra", link: "/zh/RobustMQ-MQTT/Bridge/Cassandra" },
        ],
      },
      {
        text: "规则引擎",
        collapsed: true,
        items: [
          { text: "概述", link: "/zh/RuleEngine/Introduction" },
          { text: "算子列表", link: "/zh/RuleEngine/overview" },
          { text: "处理 Demo", link: "/zh/RuleEngine/Demo" },
        ],
      },
    ],
  },

  {
    text: "RobustMQ 命令行",
    collapsed: true,
    items: [
      { text: "概览", link: "/zh/RobustMQ-Command/CLI_COMMON" },
      { text: "集群管理", link: "/zh/RobustMQ-Command/CLI_CLUSTER" },
      { text: "MQTT 管理", link: "/zh/RobustMQ-Command/CLI_MQTT" },
      { text: "Engine 管理", link: "/zh/RobustMQ-Command/CLI_ENGINE" },
    ],
  },
  {
    text: "RobustMQ 压测",
    collapsed: true,
    items: [
      { text: "Bench CLI 使用文档", link: "/zh/Bench/Bench-CLI" },
      { text: "MQTT Bench 使用文档", link: "/zh/Bench/MQTT-Bench" },
      { text: "MQTT 长稳测试", link: "/zh/Bench/MQTT-Soak" },
      { text: "Meta Bench 使用文档", link: "/zh/Bench/Meta-Bench" },
      { text: "压测报告", link: "/zh/Bench/Bench-Report" },
    ],
  },
  {
    text: "管理员指南",
    collapsed: true,
    items: [
      { text: "Dashboard", link: "/zh/Operations/Dashboard" },
      { text: "健康检查", link: "/zh/Operations/HealthCheck" },
      {
        text: "HTTP 接口文档",
        collapsed: true,
        items: [
          { text: "概览", link: "/zh/Api/COMMON" },
          { text: "Cluster API", link: "/zh/Api/CLUSTER" },
          { text: "MQTT API", link: "/zh/Api/MQTT" },
          { text: "Connector API", link: "/zh/Api/Connector" },
          { text: "MQ9 API", link: "/zh/Api/MQ9" },
        ],
      },
      {
        text: "可观测性",
        collapsed: true,
        items: [
          { text: "跨协议全链路指标", link: "/zh/Observability/CrossProtocol" },
{ text: "Prometheus 接入", link: "/zh/Observability/Prometheus接入" },
          { text: "基础设施指标", link: "/zh/Observability/基础设施指标" },
          { text: "MQTT 专用指标", link: "/zh/Observability/MQTT专用指标" },
          { text: "Grafana 配置指南", link: "/zh/Observability/Grafana配置指南" },
        ],
      },
      {
        text: "配置说明",
        collapsed: true,
        items: [
          { text: "Broker 基础配置", link: "/zh/Configuration/BROKER" },
          { text: "MQTT 配置", link: "/zh/Configuration/MQTTConfig" },
          { text: "Kafka 配置", link: "/zh/Configuration/KafkaConfig" },
          { text: "AMQP 配置", link: "/zh/Configuration/AMQPConfig" },
          { text: "NATS 配置", link: "/zh/Configuration/NATSConfig" },
          { text: "日志配置", link: "/zh/Configuration/Logging" },
          { text: "性能调优指南", link: "/zh/Configuration/Tuning" },
        ],
      },
    ],
  },
  {
    text: "贡献指南",
    collapsed: true,
    items: [
      {
        text: "GitHub 贡献指南",
        link: "/zh/ContributionGuide/GitHub-Contribution-Guide",
      },
      {
        text: "PR 提交示例",
        link: "/zh/ContributionGuide/Pull-Request-Example",
      },
      {
        text: "AI Skills 使用指南",
        link: "/zh/ContributionGuide/AI-Skills",
      },
      {
        text: "代码贡献",
        collapsed: true,
        items: [
          {
            text: "环境搭建",
            link: "/zh/ContributionGuide/ContributingCode/Build-Develop-Env",
          },
          {
            text: "Cargo运行",
            link: "/zh/ContributionGuide/ContributingCode/Cargo-Running",
          },
          {
            text: "VSCode 运行",
            link: "/zh/ContributionGuide/ContributingCode/VsCode-Running",
          },
          {
            text: "代码结构",
            link: "/zh/ContributionGuide/ContributingCode/Code-Structure",
          },
          {
            text: "Tokio Console",
            link: "/zh/ContributionGuide/ContributingCode/Troubleshooting",
          },
          {
            text: "Pprof 使用指南",
            link: "/zh/ContributionGuide/ContributingCode/Pprof-Usage",
          },
          {
            text: "编译打包",
            link: "/zh/ContributionGuide/ContributingCode/Build-and-Package",
          },
        ],
      },
      {
        text: "文档贡献",
        collapsed: true,
        items: [
          {
            text: "环境搭建",
            link: "/zh/ContributionGuide/ContributingDoc/Build-Doc-Env",
          },
          {
            text: "文档贡献指导",
            link: "/zh/ContributionGuide/ContributingDoc/Doc-Contribution-Guide",
          },
        ],
      },
    ],
  },
  {
    text: "版本记录",
    collapsed: true,
    items: [
      { text: "0.3.0 RELEASE", link: "/zh/VersionRecord/RobustMQ-0.3.0-RELEASE" },
      { text: "0.2.0 RELEASE", link: "/zh/VersionRecord/RobustMQ-0.2.0-RELEASE" },
    ],
  },
]

export const sidebar = {
  '/zh/': items,
};
