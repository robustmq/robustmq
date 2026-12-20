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

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.util.List;
import java.util.Map;
import java.util.UUID;

import org.apache.kafka.clients.admin.Admin;
import org.apache.kafka.clients.admin.NewTopic;
import org.apache.kafka.clients.consumer.ConsumerRecord;
import org.apache.kafka.clients.producer.KafkaProducer;
import org.apache.kafka.clients.producer.ProducerRecord;
import org.junit.jupiter.api.Test;

/**
 * The broker encodes Fetch responses using the topic's `compression.type`
 * config (gzip / snappy / lz4 / zstd / uncompressed). Clients must be able to
 * decode the compressed batches and round-trip the record values.
 */
class FetchCompressionTest {

    @Test
    void fetchUsesTopicCompressionType() throws Exception {
        for (String codec : List.of("gzip", "snappy", "lz4", "zstd", "uncompressed")) {
            String topic = "it-fetch-cmp-" + codec + "-" + UUID.randomUUID();
            try (Admin admin = Support.newAdmin()) {
                admin.createTopics(List.of(new NewTopic(topic, 1, (short) 1)
                        .configs(Map.of("compression.type", codec)))).all().get();
            }
            try (KafkaProducer<byte[], byte[]> producer = Support.newProducer()) {
                for (int i = 0; i < 4; i++) {
                    producer.send(new ProducerRecord<>(topic, 0, null,
                            (codec + "-v" + i).getBytes())).get();
                }
            }
            List<ConsumerRecord<byte[], byte[]>> records =
                    Support.consumeAllFromBeginning(topic, 4);
            assertEquals(4, records.size(), codec + ": all records should be fetched");
            for (int i = 0; i < 4; i++) {
                assertEquals(codec + "-v" + i, new String(records.get(i).value()),
                        codec + ": value " + i + " must round-trip");
            }
        }
    }
}
