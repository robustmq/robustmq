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

use crate::ArcRateLimiter;
use dashmap::DashMap;
use governor::{Quota, RateLimiter};
use std::num::NonZero;
use std::sync::Arc;

/// Per-connection publish rate limiter for NATS core / mq9 commands.
///
/// `publish_rate_limit == 0` disables limiting. Otherwise each connection gets
/// its own token bucket of `publish_rate_limit` messages per second, created
/// lazily on first publish.
#[derive(Clone)]
pub struct NatsRateLimiterManager {
    publish_rate: u32,
    connection_limits: Arc<DashMap<u64, ArcRateLimiter>>,
}

impl NatsRateLimiterManager {
    pub fn new(publish_rate: u32) -> Self {
        NatsRateLimiterManager {
            publish_rate,
            connection_limits: Arc::new(DashMap::new()),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.publish_rate > 0
    }

    /// Returns `false` when the connection exceeded its publish rate.
    pub fn check_publish(&self, connect_id: u64) -> bool {
        let Some(quota) = NonZero::new(self.publish_rate) else {
            return true;
        };
        let limiter = self
            .connection_limits
            .entry(connect_id)
            .or_insert_with(|| Arc::new(RateLimiter::direct(Quota::per_second(quota))))
            .clone();
        limiter.check().is_ok()
    }

    pub fn remove_connection(&self, connect_id: u64) {
        self.connection_limits.remove(&connect_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_rate_disables_limiting() {
        let mgr = NatsRateLimiterManager::new(0);
        assert!(!mgr.is_enabled());
        for _ in 0..100 {
            assert!(mgr.check_publish(1));
        }
    }

    #[test]
    fn per_connection_rate_is_enforced_and_isolated() {
        let mgr = NatsRateLimiterManager::new(1);
        assert!(mgr.is_enabled());
        assert!(mgr.check_publish(1));
        assert!(!mgr.check_publish(1));
        // Another connection has its own bucket.
        assert!(mgr.check_publish(2));
        mgr.remove_connection(1);
        assert!(mgr.check_publish(1));
    }
}
