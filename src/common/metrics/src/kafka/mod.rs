// Copyright 2023 RobustMQ Team
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::{
    counter_metric_inc, counter_metric_inc_by, counter_metric_touch, histogram_metric_observe,
    histogram_metric_touch, register_counter_metric,
    register_histogram_metric_ms_with_default_buckets,
};
use prometheus_client::encoding::EncodeLabelSet;

/// `api` identifies the Kafka request being measured ("produce", "fetch", ...).
#[derive(Eq, Hash, Clone, EncodeLabelSet, Debug, PartialEq)]
pub struct KafkaApiLabel {
    pub api: &'static str,
}

register_counter_metric!(
    KAFKA_REQUESTS_TOTAL,
    "kafka_requests_total",
    "Total number of Kafka protocol requests handled",
    KafkaApiLabel
);

register_counter_metric!(
    KAFKA_REQUEST_ERRORS_TOTAL,
    "kafka_request_errors_total",
    "Total number of Kafka protocol requests that returned an error",
    KafkaApiLabel
);

register_counter_metric!(
    KAFKA_REQUEST_BYTES_TOTAL,
    "kafka_request_bytes_total",
    "Total record payload bytes handled by Kafka produce/fetch requests",
    KafkaApiLabel
);

register_histogram_metric_ms_with_default_buckets!(
    KAFKA_REQUEST_DURATION_MS,
    "kafka_request_duration_ms",
    "Duration of Kafka protocol request handling in milliseconds",
    KafkaApiLabel
);

/// Record one handled Kafka request: count, duration, error flag and payload bytes.
pub fn record_kafka_request(api: &'static str, duration_ms: f64, is_error: bool, bytes: u64) {
    let label = KafkaApiLabel { api };
    counter_metric_inc!(KAFKA_REQUESTS_TOTAL, label);
    let label = KafkaApiLabel { api };
    histogram_metric_observe!(KAFKA_REQUEST_DURATION_MS, duration_ms, label);
    if is_error {
        let label = KafkaApiLabel { api };
        counter_metric_inc!(KAFKA_REQUEST_ERRORS_TOTAL, label);
    }
    if bytes > 0 {
        let label = KafkaApiLabel { api };
        counter_metric_inc_by!(KAFKA_REQUEST_BYTES_TOTAL, label, bytes);
    }
}

pub fn init() {
    for api in ["produce", "fetch"] {
        let label = KafkaApiLabel { api };
        counter_metric_touch!(KAFKA_REQUESTS_TOTAL, label);
        let label = KafkaApiLabel { api };
        counter_metric_touch!(KAFKA_REQUEST_ERRORS_TOTAL, label);
        let label = KafkaApiLabel { api };
        histogram_metric_touch!(KAFKA_REQUEST_DURATION_MS, label);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_kafka_requests_with_errors_and_bytes() {
        record_kafka_request("produce", 2.5, false, 1024);
        record_kafka_request("produce", 3.5, true, 0);

        let label = KafkaApiLabel { api: "produce" };
        assert!(
            KAFKA_REQUESTS_TOTAL
                .read()
                .unwrap()
                .get(&label)
                .unwrap()
                .get()
                >= 2
        );
        assert!(KAFKA_REQUEST_ERRORS_TOTAL
            .read()
            .unwrap()
            .get(&label)
            .is_some());
        assert!(KAFKA_REQUEST_BYTES_TOTAL
            .read()
            .unwrap()
            .get(&label)
            .is_some());
    }

    #[test]
    fn init_preregisters_produce_and_fetch() {
        init();
        for api in ["produce", "fetch"] {
            let label = KafkaApiLabel { api };
            assert!(KAFKA_REQUESTS_TOTAL.read().unwrap().get(&label).is_some());
            assert!(KAFKA_REQUESTS_TOTAL
                .read()
                .unwrap()
                .get(&KafkaApiLabel { api })
                .is_some());
            assert!(KAFKA_REQUEST_DURATION_MS
                .read()
                .unwrap()
                .get(&label)
                .is_some());
        }
    }
}
