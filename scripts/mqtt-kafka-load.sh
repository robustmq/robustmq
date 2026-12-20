#!/bin/bash
# Copyright 2023 RobustMQ Team
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     http://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.
#
# High-concurrency MQTT write + concurrent Kafka consume load test.
#
# Prerequisites: a RobustMQ broker/cluster is already running and reachable
# on localhost:1883 (MQTT), localhost:9092 (Kafka) and 127.0.0.1:58080 (admin).
#
# Tunables (environment variables):
#   CROSS_LOAD_PUBLISHERS=16                 concurrent MQTT QoS1 publishers
#   CROSS_LOAD_MESSAGES_PER_PUBLISHER=500    messages per publisher
#   CROSS_LOAD_PARTITIONS=3                  topic partition count
#   CROSS_LOAD_OUT_DIR=./data/cross-load     CSV output directory
#
# Writes a broker RSS timeline to "$CROSS_LOAD_OUT_DIR/sample.csv" and prints
# the sent/received/duplicate/missing summary, failing if any message is lost
# or duplicated.

set -u

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$ROOT_DIR" || exit 1

export CROSS_LOAD_PUBLISHERS="${CROSS_LOAD_PUBLISHERS:-16}"
export CROSS_LOAD_MESSAGES_PER_PUBLISHER="${CROSS_LOAD_MESSAGES_PER_PUBLISHER:-500}"
export CROSS_LOAD_PARTITIONS="${CROSS_LOAD_PARTITIONS:-3}"
export CROSS_LOAD_OUT_DIR="${CROSS_LOAD_OUT_DIR:-./data/cross-load}"

echo "Running MQTT write + Kafka consume load test:"
echo "  publishers=${CROSS_LOAD_PUBLISHERS} messages/publisher=${CROSS_LOAD_MESSAGES_PER_PUBLISHER} partitions=${CROSS_LOAD_PARTITIONS}"
echo "  output=${CROSS_LOAD_OUT_DIR}"

cargo test -p robustmq-test --test mod kafka::cross_protocol_load -- --ignored --nocapture
