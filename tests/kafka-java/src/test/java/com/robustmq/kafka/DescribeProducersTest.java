/*
 * Copyright 2023 RobustMQ Team
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */
package com.robustmq.kafka;

import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.List;
import java.util.Map;
import java.util.UUID;

import org.apache.kafka.clients.admin.Admin;
import org.apache.kafka.clients.admin.AdminClientConfig;
import org.apache.kafka.clients.admin.DescribeProducersResult;
import org.apache.kafka.clients.admin.NewTopic;
import org.apache.kafka.common.TopicPartition;
import org.junit.jupiter.api.Test;

/**
 * DescribeProducers(61) is answered with an empty active-producer list per
 * requested partition (RobustMQ does not track transactional producer state),
 * rather than dropping the request and leaving the client waiting to timeout.
 */
class DescribeProducersTest {

    private static Admin fastAdmin() {
        return Support.newAdmin(Map.of(
                AdminClientConfig.REQUEST_TIMEOUT_MS_CONFIG, 4000,
                AdminClientConfig.DEFAULT_API_TIMEOUT_MS_CONFIG, 8000));
    }

    @Test
    void describeProducersReturnsEmptyActiveProducers() throws Exception {
        String topic = "it-dp-" + UUID.randomUUID();
        try (Admin admin = fastAdmin()) {
            admin.createTopics(List.of(new NewTopic(topic, 1, (short) 1))).all().get();
            TopicPartition tp = new TopicPartition(topic, 0);
            Map<TopicPartition, DescribeProducersResult.PartitionProducerState> producers =
                    admin.describeProducers(List.of(tp)).all().get();
            assertTrue(producers.containsKey(tp), "response should include the requested partition");
            assertTrue(producers.get(tp).activeProducers().isEmpty(),
                    "no transactional producer state is tracked, so active producers must be empty");
        }
    }
}
