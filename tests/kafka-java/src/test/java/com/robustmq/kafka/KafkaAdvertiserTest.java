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
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.time.Duration;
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
 * Kafka Advertiser: clients connecting on the tenant-bound listener port
 * (config/cluster/server-1.toml -> kafka_runtime.advertiser, port 9094) are
 * served under `kafka_advertiser_tenant`. Topics created through that port
 * belong to that tenant, not the default tenant.
 */
class KafkaAdvertiserTest {

    // Must match the advertiser entry in config/cluster/server-1.toml.
    private static final String ADVERTISER_TENANT = "kafka_advertiser_tenant";
    private static final String ADVERTISER_PORT = "9094";

    @Test
    void advertiserPortServesBoundTenant() throws Exception {
        ensureTenant(ADVERTISER_TENANT);
        Thread.sleep(2000);

        String bootstrap = advertiserBootstrap();
        String topic = "it-adv-" + UUID.randomUUID();
        try (Admin admin = Support.newAdmin(Map.of("bootstrap.servers", bootstrap))) {
            admin.createTopics(List.of(new NewTopic(topic, 1, (short) 1))).all().get();
        }
        try (KafkaProducer<byte[], byte[]> producer = Support.newProducer(
                Map.of("bootstrap.servers", bootstrap))) {
            producer.send(new ProducerRecord<>(topic, 0, null, "adv".getBytes())).get();
        }

        List<ConsumerRecord<byte[], byte[]>> records = Support.consumeAllFromBeginning(
                bootstrap, topic, 1);
        assertEquals(1, records.size());
        assertEquals("adv", new String(records.get(0).value()));

        assertTrue(topicListed(ADVERTISER_TENANT, topic),
                "topic should belong to the advertiser tenant");
        assertTrue(!topicListed("default", topic),
                "topic must not appear under the default tenant");
    }

    private static String advertiserBootstrap() {
        String servers = Support.bootstrapServers();
        String host = servers.substring(0, servers.lastIndexOf(':'));
        return host + ":" + ADVERTISER_PORT;
    }

    private static void ensureTenant(String tenant) throws Exception {
        String listResp = get(Support.adminUrl() + "/api/cluster/tenant/list?page=1&limit=10&tenant_name="
                + tenant);
        if (!listResp.contains("\"total_count\":0")) {
            return;
        }
        String createBody = "{\"tenant_name\":\"" + tenant + "\",\"desc\":\"advertiser test tenant\"}";
        post(Support.adminUrl() + "/api/cluster/tenant/create", createBody);
    }

    private static boolean topicListed(String tenant, String topic) throws Exception {
        String resp = get(Support.adminUrl() + "/api/cluster/topic/list?page=1&limit=10&tenant="
                + tenant + "&topic_name=" + topic);
        return !resp.contains("\"total_count\":0");
    }

    private static String get(String url) throws Exception {
        HttpClient client = HttpClient.newHttpClient();
        HttpRequest request = HttpRequest.newBuilder()
                .uri(URI.create(url))
                .timeout(Duration.ofSeconds(10))
                .GET()
                .build();
        HttpResponse<String> resp = client.send(request, HttpResponse.BodyHandlers.ofString());
        if (resp.statusCode() != 200) {
            throw new IllegalStateException("GET " + url + " failed: HTTP " + resp.statusCode()
                    + " " + resp.body());
        }
        return resp.body();
    }

    private static String post(String url, String body) throws Exception {
        HttpClient client = HttpClient.newHttpClient();
        HttpRequest request = HttpRequest.newBuilder()
                .uri(URI.create(url))
                .timeout(Duration.ofSeconds(10))
                .header("Content-Type", "application/json")
                .POST(HttpRequest.BodyPublishers.ofString(body))
                .build();
        HttpResponse<String> resp = client.send(request, HttpResponse.BodyHandlers.ofString());
        if (resp.statusCode() != 200) {
            throw new IllegalStateException("POST " + url + " failed: HTTP " + resp.statusCode()
                    + " " + resp.body());
        }
        return resp.body();
    }
}
