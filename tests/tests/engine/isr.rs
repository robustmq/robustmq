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

// ISR rolling-restart chaos drill.
//
// Requires a running 3-node cluster (config/cluster/server-{1,2,3}.toml). Marked
// `#[ignore]`; run with:
//   cargo test -p robustmq-test three_replica_chaos_rolling_kill -- --ignored --nocapture
//
// 10 rounds: write (acks=all) → kill one node (rotating n1→n2→n3→n1…) →
// wait ISR shrink → degraded write (acks=all on 2 survivors) → restart →
// wait full ISR + catch-up → verify. Ends with a full content read-back.
//
// Review conditions tested each round:
//   - hw <= leo on EVERY observation               → HW/offset bookkeeping corruption
//   - all replicas leo == hw == cumulative         → data loss / divergence / lag
//   - lso == 0                                     → unexpected truncation/retention
//   - replicas == {1,2,3} always                   → replica drop/migration
//   - ISR drops only dead node, then recovers      → wrong ISR shrink / failure to rejoin
//   - leader_epoch monotonic, bumps on switch      → fencing broken
//   - all 3 nodes agree on leader/epoch/ISR/leo/hw → split-brain / stale metadata view
//   - acks=all commits in full & degraded ISR      → writes stalling
//   - final read-back returns cumulative records   → content lost despite correct counters
//   - node logs contain no blacklisted lines       → raft panics, watchdog kills, etc.

#[cfg(test)]
mod tests {
    use crate::mqtt::protocol::common::create_test_env;
    use admin_server::client::AdminHttpClient;
    use admin_server::engine::segment::{
        SegmentDetailReq, SegmentDetailResp, SegmentListReq, SegmentListResp,
    };
    use admin_server::engine::shard::{ShardCreateReq, ShardDeleteReq};
    use broker_core::cache::NodeCacheManager;
    use bytes::Bytes;
    use common_base::http_response::AdminServerResponse;
    use common_base::utils::serialize;
    use common_base::uuid::unique_id;
    use common_config::config::BrokerConfig;
    use metadata_struct::adapter::adapter_record::AdapterWriteRecord;
    use metadata_struct::meta::node::BrokerNode;
    use protocol::storage::protocol::{
        ReadReq, ReadReqBody, ReadReqFilter, ReadReqMessage, ReadReqOptions, ReadType, WriteReqBody,
    };
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use storage_engine::clients::manager::ClientConnectionManager;
    use storage_engine::core::cache::StorageCacheManager;
    use tokio::time::sleep;

    const NODES: [u64; 3] = [1, 2, 3];
    const REPLICA_NUM: usize = 3;

    // Log lines that must NEVER appear in any node log — each is an unambiguous
    // defect. Benign rolling-restart noise (Unreachable node, fetcher retry,
    // reconcile self-heal warn, diverged-tail truncation) is intentionally NOT listed.
    const LOG_BLACKLIST: &[&str] = &[
        "invalid state: expect", // raft purge_upto > snapshot regression
        "last_log_id=None",      // raft log read back empty on restart
        "Clean the hole",        // raft storage hole
        "forcing exit",          // shutdown watchdog fired (ungraceful)
        "acks=all timed out",    // committed write never acked
        "NotEnoughReplicas",     // acks=all rejected
        "panicked at",           // any Rust panic (storage, fetch, etc.)
    ];

    // ── address helpers ──────────────────────────────────────────────────────

    fn engine_addr(node_id: u64) -> String {
        match node_id {
            1 => "127.0.0.1:1779",
            2 => "127.0.0.1:2779",
            3 => "127.0.0.1:3779",
            other => panic!("unknown node id {other}"),
        }
        .to_string()
    }

    fn admin_url(node_id: u64) -> String {
        match node_id {
            1 => "http://127.0.0.1:58080",
            2 => "http://127.0.0.1:58082",
            3 => "http://127.0.0.1:58083",
            other => panic!("unknown node id {other}"),
        }
        .to_string()
    }

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("workspace root")
            .to_path_buf()
    }

    // ── client / process helpers ─────────────────────────────────────────────

    fn build_write_client() -> Arc<ClientConnectionManager> {
        let broker_cache = Arc::new(NodeCacheManager::new(BrokerConfig::default()));
        for node_id in NODES {
            broker_cache.add_node(BrokerNode {
                node_id,
                engine_addr: engine_addr(node_id),
                ..Default::default()
            });
        }
        let cache_manager = Arc::new(StorageCacheManager::new(broker_cache));
        Arc::new(ClientConnectionManager::new(cache_manager, 2))
    }

    fn node_running(node_id: u64) -> bool {
        Command::new("pgrep")
            .args(["-f", &format!("server-{node_id}.toml")])
            .output()
            .map(|o| !o.stdout.is_empty())
            .unwrap_or(false)
    }

    async fn kill_node(node_id: u64) {
        // Graceful stop only — kill -9 leaves a stuck grpc socket on this host.
        let _ = Command::new("pkill")
            .args(["-INT", "-f", &format!("server-{node_id}.toml")])
            .status();
        let t0 = Instant::now();
        while node_running(node_id) {
            if t0.elapsed() > Duration::from_secs(25) {
                panic!("node{node_id} did not exit on kill -INT within 25s");
            }
            sleep(Duration::from_millis(500)).await;
        }
    }

    // Always appends to /tmp/nX.log so scan_logs covers the full multi-restart run.
    fn restart_node(node_id: u64) {
        let root = repo_root();
        let bin = root.join("target/debug/broker-server");
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(format!("/tmp/n{node_id}.log"))
            .unwrap();
        let _ = Command::new(&bin)
            .current_dir(&root)
            .args(["--conf", &format!("config/cluster/server-{node_id}.toml")])
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn();
    }

    // ── admin API helpers ────────────────────────────────────────────────────

    async fn active_segment_seq(admin: &AdminHttpClient, shard_name: &str) -> u32 {
        let resp_str = admin
            .get_segment_list(&SegmentListReq {
                shard_name: shard_name.to_string(),
            })
            .await
            .unwrap();
        let resp: AdminServerResponse<SegmentListResp> = serde_json::from_str(&resp_str).unwrap();
        let list = resp.data.segment_list;
        assert!(!list.is_empty(), "no segments for shard '{shard_name}'");
        list.iter().map(|s| s.segment.segment_seq).max().unwrap()
    }

    /// `segment_detail` + universal `hw <= leo` invariant on every read.
    async fn checked_detail(
        admin: &AdminHttpClient,
        shard_name: &str,
        segment_seq: u32,
    ) -> SegmentDetailResp {
        let d = admin
            .get_segment_detail::<_, SegmentDetailResp>(&SegmentDetailReq {
                shard_name: shard_name.to_string(),
                segment_seq,
            })
            .await
            .unwrap();
        for r in &d.replicas {
            assert!(
                r.high_watermark <= r.leo,
                "INVARIANT hw<=leo violated on n{}: hw={} leo={} (shard {shard_name})",
                r.node_id,
                r.high_watermark,
                r.leo
            );
        }
        d
    }

    // ── data-shape helpers ───────────────────────────────────────────────────

    fn replica_ids(d: &SegmentDetailResp) -> Vec<u64> {
        let mut v: Vec<u64> = d.segment.replicas.iter().map(|r| r.node_id).collect();
        v.sort_unstable();
        v
    }

    fn sorted_isr(d: &SegmentDetailResp) -> Vec<u64> {
        let mut v = d.segment.isr.clone();
        v.sort_unstable();
        v
    }

    fn replicas_line(d: &SegmentDetailResp) -> String {
        d.replicas
            .iter()
            .map(|r| {
                format!(
                    "n{}(leo={},hw={},lso={},isr={},avail={})",
                    r.node_id, r.leo, r.high_watermark, r.log_start_offset, r.in_isr, r.available
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn strip_ansi(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\u{1b}' && chars.peek() == Some(&'[') {
                chars.next();
                for c2 in chars.by_ref() {
                    if c2.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    fn scan_logs() -> Vec<String> {
        let mut hits = Vec::new();
        for id in NODES {
            let path = format!("/tmp/n{id}.log");
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            for line in content.lines() {
                if LOG_BLACKLIST.iter().any(|p| line.contains(p)) {
                    hits.push(format!("n{id}: {}", strip_ansi(line).trim()));
                }
            }
        }
        hits
    }

    // ── write / read helpers ─────────────────────────────────────────────────

    /// acks=all: returns only once records are committed on every ISR replica.
    async fn write_acks_all(
        writer: &Arc<ClientConnectionManager>,
        leader: u64,
        shard_name: &str,
        label_base: u64,
        n: u64,
    ) {
        let mut messages = Vec::with_capacity(n as usize);
        for i in 0..n {
            let record =
                AdapterWriteRecord::new("", Bytes::from(format!("chaos-{}", label_base + i)));
            messages.push(serialize::serialize(&record).unwrap());
        }
        let mut body = WriteReqBody::new(shard_name.to_string(), messages);
        body.acks = -1;
        writer
            .send_write_body(leader, body)
            .await
            .unwrap_or_else(|e| panic!("write to n{leader} failed: {e}"));
    }

    /// Poll until all 3 replicas are in ISR, available, and leo==hw==target, lso==0.
    async fn wait_full_and_caught_up(
        obs: &AdminHttpClient,
        shard_name: &str,
        segment_seq: u32,
        target: u64,
        stage: &str,
    ) -> SegmentDetailResp {
        let deadline = Duration::from_secs(90);
        let start = Instant::now();
        loop {
            let d = checked_detail(obs, shard_name, segment_seq).await;
            let full =
                d.segment.isr.len() == REPLICA_NUM && d.segment.replicas.len() == REPLICA_NUM;
            let caught = d.replicas.len() == REPLICA_NUM
                && d.replicas.iter().all(|r| {
                    r.available
                        && r.in_isr
                        && r.leo == target
                        && r.high_watermark == target
                        && r.log_start_offset == 0
                });
            if full && caught {
                return d;
            }
            if start.elapsed() > deadline {
                panic!(
                    "[{stage}] not full-ISR + leo=hw={target} within {deadline:?}: \
                     leader=n{} isr={:?} | {}",
                    d.segment.leader,
                    d.segment.isr,
                    replicas_line(&d)
                );
            }
            sleep(Duration::from_millis(500)).await;
        }
    }

    /// Read records from offset 0 up; returns how many are actually readable.
    async fn read_back_count(
        writer: &Arc<ClientConnectionManager>,
        node_id: u64,
        shard_name: &str,
        want: u64,
    ) -> u64 {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut got = 0u64;
        loop {
            assert!(
                Instant::now() < deadline,
                "read_back_count timed out at got={got}/{want} from n{node_id}"
            );
            let req = ReadReq::new(ReadReqBody::new(vec![ReadReqMessage::new(
                shard_name.to_string(),
                ReadType::Offset,
                false,
                ReadReqFilter::by_offset(got),
                ReadReqOptions::new(64 * 1024 * 1024, want),
            )]));
            let records = writer
                .send_read(node_id, req)
                .await
                .unwrap_or_else(|e| panic!("read from n{node_id} failed: {e}"));
            let n = records.len() as u64;
            if n == 0 {
                break;
            }
            got += n;
            if got >= want {
                break;
            }
        }
        got
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Drill — rolling-restart chaos (10 rounds)
    // ═════════════════════════════════════════════════════════════════════════

    #[tokio::test]
    #[ignore = "requires a running 3-node cluster; repeatedly restarts broker processes"]
    async fn three_replica_chaos_rolling_kill() {
        const ROUNDS: u64 = 10;
        const BATCH: u64 = 30;

        let admin = create_test_env().await;
        assert!(
            repo_root().join("target/debug/broker-server").exists(),
            "broker-server binary not found; run `cargo build --bin broker-server` first"
        );

        let shard_name = unique_id();
        let config = format!(
            r#"{{"replica_num":{REPLICA_NUM},"max_segment_size":1073741824,"retention_sec":86400,"storage_type":"EngineRocksDB"}}"#
        );
        let create_resp: AdminServerResponse<serde_json::Value> = serde_json::from_str(
            &admin
                .create_shard(&ShardCreateReq {
                    shard_name: shard_name.clone(),
                    topic_name: None,
                    desc: None,
                    config,
                })
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            create_resp.code, 0,
            "create_shard failed: {:?}",
            create_resp.error
        );
        sleep(Duration::from_secs(10)).await;

        let segment_seq = active_segment_seq(&admin, &shard_name).await;
        let writer = build_write_client();
        let mut cumulative: u64 = 0;
        let mut last_epoch: u32 = 0;
        let mut switch_count: u32 = 0;

        // ── pre-flight: prove replication pipeline is live before chaos rounds ──
        // wait_full_and_caught_up(target=0) on a fresh shard passes immediately because
        // leo=hw=0 is trivially true, but fetcher TCP connections to followers may not be
        // established yet. A successful acks=1 write + full-catch-up is the only real proof
        // that the storage engine TCP port is ready AND follower fetchers are running,
        // so the first chaos-round acks=all won't time out on an unprimed cluster.
        {
            let obs0 = AdminHttpClient::new(admin_url(2));
            let t0 = Instant::now();
            loop {
                let d = checked_detail(&obs0, &shard_name, segment_seq).await;
                if d.segment.leader != 0 && d.segment.isr.len() == REPLICA_NUM {
                    let record = AdapterWriteRecord::new("", Bytes::from("preflight"));
                    let mut body = WriteReqBody::new(
                        shard_name.clone(),
                        vec![serialize::serialize(&record).unwrap()],
                    );
                    body.acks = 1;
                    if writer.send_write_body(d.segment.leader, body).await.is_ok() {
                        cumulative += 1;
                        break;
                    }
                }
                assert!(
                    t0.elapsed() < Duration::from_secs(60),
                    "pre-flight acks=1 write did not succeed within 60s"
                );
                sleep(Duration::from_secs(3)).await;
            }
            wait_full_and_caught_up(
                &AdminHttpClient::new(admin_url(2)),
                &shard_name,
                segment_seq,
                cumulative,
                "preflight",
            )
            .await;
            println!("pre-flight OK: replication pipeline live, cumulative={cumulative}");
        }

        for round in 1..=ROUNDS {
            let victim = ((round - 1) % 3) + 1;
            // Observe via a node that will survive this round's kill.
            let observe_node = if victim == 1 { 2 } else { 1 };
            let obs = AdminHttpClient::new(admin_url(observe_node));

            // ── precondition: cluster fully healthy ──
            let d0 =
                wait_full_and_caught_up(&obs, &shard_name, segment_seq, cumulative, "round-start")
                    .await;
            let leader = d0.segment.leader;

            // ── (1) full-ISR write ──
            write_acks_all(&writer, leader, &shard_name, cumulative, BATCH).await;
            cumulative += BATCH;
            wait_full_and_caught_up(&obs, &shard_name, segment_seq, cumulative, "after-write-A")
                .await;

            let was_leader = victim == leader;
            println!(
                "===== round {round}: leader=n{leader}, restarting n{victim} \
                 (was_leader={was_leader}), cumulative={cumulative} ====="
            );

            // ── (2) kill ──
            kill_node(victim).await;

            // ── (3) wait: victim leaves ISR; if it was leader, leadership switches ──
            let new_leader = {
                let t0 = Instant::now();
                loop {
                    let d = checked_detail(&obs, &shard_name, segment_seq).await;
                    let leader_ok = d.segment.leader != victim && d.segment.leader != 0;
                    if !d.segment.isr.contains(&victim) && leader_ok {
                        assert_eq!(
                            d.segment.isr.len(),
                            REPLICA_NUM - 1,
                            "expected ISR size {} after killing n{victim}, got {:?}",
                            REPLICA_NUM - 1,
                            d.segment.isr
                        );
                        if was_leader {
                            assert!(
                                d.segment.leader_epoch > last_epoch,
                                "leader switched but epoch did not advance ({last_epoch} -> {})",
                                d.segment.leader_epoch
                            );
                        }
                        println!(
                            "  n{victim} left ISR after {:?}: leader=n{} epoch={} isr={:?}",
                            t0.elapsed(),
                            d.segment.leader,
                            d.segment.leader_epoch,
                            d.segment.isr
                        );
                        break d.segment.leader;
                    }
                    if t0.elapsed() > Duration::from_secs(55) {
                        panic!(
                            "n{victim} not removed from ISR / leader not switched within 55s: \
                             leader=n{} isr={:?}",
                            d.segment.leader, d.segment.isr
                        );
                    }
                    sleep(Duration::from_secs(1)).await;
                }
            };

            // ── (4) no data loss: survivors hold committed data; dead node still in replica set ──
            {
                let d = checked_detail(&obs, &shard_name, segment_seq).await;
                assert_eq!(
                    replica_ids(&d),
                    vec![1, 2, 3],
                    "replica set must stay intact while degraded"
                );
                for r in &d.replicas {
                    if r.node_id == victim {
                        // segment_detail fans out an HTTP call to the dead node's admin port,
                        // which fails → leo/hw return 0 (unreachable default), not last-known
                        // values. Only the available flag is meaningful for a dead node.
                        assert!(!r.available, "dead n{victim} still shows available");
                    } else {
                        assert!(r.available, "survivor n{} unavailable", r.node_id);
                        assert!(r.in_isr, "survivor n{} not in ISR", r.node_id);
                        assert_eq!(
                            r.leo, cumulative,
                            "survivor n{} leo != {cumulative}",
                            r.node_id
                        );
                        assert_eq!(
                            r.high_watermark, cumulative,
                            "survivor n{} hw != {cumulative}",
                            r.node_id
                        );
                        assert_eq!(r.log_start_offset, 0, "survivor n{} lso != 0", r.node_id);
                    }
                }
            }

            // ── (5) degraded write: acks=all must commit on the 2 surviving ISR members ──
            write_acks_all(&writer, new_leader, &shard_name, cumulative, BATCH).await;
            cumulative += BATCH;
            {
                let t0 = Instant::now();
                loop {
                    let d = checked_detail(&obs, &shard_name, segment_seq).await;
                    let survivors: Vec<_> =
                        d.replicas.iter().filter(|r| r.node_id != victim).collect();
                    if survivors.len() == REPLICA_NUM - 1
                        && survivors.iter().all(|r| {
                            r.available
                                && r.leo == cumulative
                                && r.high_watermark == cumulative
                                && r.log_start_offset == 0
                        })
                    {
                        break;
                    }
                    if t0.elapsed() > Duration::from_secs(20) {
                        panic!(
                            "degraded acks=all write did not commit within 20s: {}",
                            replicas_line(&d)
                        );
                    }
                    sleep(Duration::from_millis(500)).await;
                }
                println!("  degraded write committed on 2 survivors at leo=hw={cumulative}");
            }

            // ── (6) restart + rejoin ──
            restart_node(victim);
            let d =
                wait_full_and_caught_up(&obs, &shard_name, segment_seq, cumulative, "after-rejoin")
                    .await;

            // ── (7) per-round review conditions ──
            assert_eq!(
                replica_ids(&d),
                vec![1, 2, 3],
                "replica set must be {{1,2,3}}"
            );
            assert_eq!(
                sorted_isr(&d),
                vec![1, 2, 3],
                "ISR must recover to {{1,2,3}}"
            );
            // Restarted node must rejoin as follower, not claim leadership.
            assert_ne!(
                d.segment.leader, victim,
                "n{victim} restarted but became leader — should rejoin as follower"
            );
            for r in &d.replicas {
                assert!(r.in_isr, "n{} not in ISR", r.node_id);
                assert!(r.available, "n{} not available", r.node_id);
                assert_eq!(r.leo, cumulative, "n{} leo != {cumulative}", r.node_id);
                assert_eq!(
                    r.high_watermark, cumulative,
                    "n{} hw != {cumulative}",
                    r.node_id
                );
                assert_eq!(r.log_start_offset, 0, "n{} lso != 0", r.node_id);
            }

            assert!(
                d.segment.leader_epoch >= last_epoch,
                "leader_epoch went backward: {last_epoch} -> {}",
                d.segment.leader_epoch
            );
            if d.segment.leader_epoch > last_epoch {
                switch_count += 1;
            }
            last_epoch = d.segment.leader_epoch;

            // ── (8) cross-node agreement: leader / epoch / ISR / leo / hw ──
            {
                let mut views: Vec<(u64, u64, u32, Vec<u64>, u64, u64)> = Vec::new();
                for n in NODES {
                    let dn = checked_detail(
                        &AdminHttpClient::new(admin_url(n)),
                        &shard_name,
                        segment_seq,
                    )
                    .await;
                    let (leo_n, hw_n) = dn
                        .replicas
                        .iter()
                        .find(|r| r.node_id == n)
                        .map(|r| (r.leo, r.high_watermark))
                        .unwrap_or((0, 0));
                    views.push((
                        n,
                        dn.segment.leader,
                        dn.segment.leader_epoch,
                        sorted_isr(&dn),
                        leo_n,
                        hw_n,
                    ));
                }
                let (_, l0, e0, isr0, _, _) = views[0].clone();
                for (n, l, e, isr, leo_n, hw_n) in &views {
                    assert_eq!(
                        *l, l0,
                        "node{n} sees leader=n{l}, node{} sees n{l0}",
                        views[0].0
                    );
                    assert_eq!(
                        *e, e0,
                        "node{n} sees epoch={e}, node{} sees {e0}",
                        views[0].0
                    );
                    assert_eq!(
                        *isr, isr0,
                        "node{n} sees isr={isr:?}, node{} sees {isr0:?}",
                        views[0].0
                    );
                    assert_eq!(
                        *leo_n, cumulative,
                        "node{n} leo={leo_n} != cumulative={cumulative}"
                    );
                    assert_eq!(
                        *hw_n, cumulative,
                        "node{n} hw={hw_n} != cumulative={cumulative}"
                    );
                }
            }

            // ── (9) log blacklist scan ──
            let hits = scan_logs();
            assert!(
                hits.is_empty(),
                "unexpected log lines after round {round}:\n{}",
                hits.join("\n")
            );

            println!(
                "===== round {round} OK: leader=n{} epoch={} isr={:?} \
                 all leo=hw={cumulative} lso=0 =====",
                d.segment.leader, d.segment.leader_epoch, d.segment.isr
            );
        }

        // ── final: content read-back from the leader ──
        // Counter checks above confirm metadata; this confirms the data is actually
        // readable. All nodes agreed on the same leader in step (8), so one read
        // suffices for content integrity.
        {
            let leader = checked_detail(&admin, &shard_name, segment_seq)
                .await
                .segment
                .leader;
            let read = read_back_count(&writer, leader, &shard_name, cumulative).await;
            assert_eq!(
                read, cumulative,
                "read-back from n{leader} returned {read} records, expected {cumulative}"
            );
        }

        let hits = scan_logs();
        assert!(
            hits.is_empty(),
            "unexpected log lines at end:\n{}",
            hits.join("\n")
        );

        println!(
            "CHAOS COMPLETE: {ROUNDS} rounds, {cumulative} committed records read back OK, \
             {switch_count} leader-epoch switches, all replicas consistent"
        );

        let _ = admin
            .delete_shard(&ShardDeleteReq {
                shard_name: shard_name.clone(),
            })
            .await;
    }

    // ═════════════════════════════════════════════════════════════════════════
    // Cluster-level ISR tests — require a running 3-node cluster.
    //   cargo test -p robustmq-test three_replica_ -- --ignored --nocapture
    // ═════════════════════════════════════════════════════════════════════════

    async fn create_three_replica_shard(
        admin: &AdminHttpClient,
        storage_type: &str,
    ) -> (String, u32) {
        let shard_name = unique_id();
        let config = format!(
            r#"{{"replica_num":{REPLICA_NUM},"max_segment_size":1073741824,"retention_sec":86400,"storage_type":"{storage_type}"}}"#
        );
        let create_resp: AdminServerResponse<serde_json::Value> = serde_json::from_str(
            &admin
                .create_shard(&ShardCreateReq {
                    shard_name: shard_name.clone(),
                    topic_name: None,
                    desc: None,
                    config,
                })
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            create_resp.code, 0,
            "create_shard failed: {:?}",
            create_resp.error
        );
        sleep(Duration::from_secs(10)).await;
        let segment_seq = active_segment_seq(admin, &shard_name).await;
        (shard_name, segment_seq)
    }

    /// Wait until the segment has a leader, all 3 replicas placed and all in ISR.
    async fn wait_leader_full_isr(
        obs: &AdminHttpClient,
        shard_name: &str,
        segment_seq: u32,
    ) -> u64 {
        let t0 = Instant::now();
        loop {
            let d = checked_detail(obs, shard_name, segment_seq).await;
            if d.segment.leader != 0
                && d.segment.isr.len() == REPLICA_NUM
                && d.segment.replicas.len() == REPLICA_NUM
            {
                return d.segment.leader;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(90),
                "segment {shard_name}/{segment_seq} did not reach leader + full ISR within 90s: \
                 leader=n{} isr={:?} | {}",
                d.segment.leader,
                d.segment.isr,
                replicas_line(&d)
            );
            sleep(Duration::from_secs(2)).await;
        }
    }

    /// Send one acks=1 record and wait until all replicas have it. Proves the
    /// fetcher pipeline is live before acks=all writes are attempted.
    async fn preflight_write(
        writer: &Arc<ClientConnectionManager>,
        obs: &AdminHttpClient,
        shard_name: &str,
        segment_seq: u32,
        leader: u64,
    ) -> u64 {
        let record = AdapterWriteRecord::new("", Bytes::from("preflight"));
        let encoded = serialize::serialize(&record).unwrap();
        let t0 = Instant::now();
        loop {
            let mut body = WriteReqBody::new(shard_name.to_string(), vec![encoded.clone()]);
            body.acks = 1;
            if writer.send_write_body(leader, body).await.is_ok() {
                break;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "preflight acks=1 write did not succeed within 60s"
            );
            sleep(Duration::from_secs(2)).await;
        }
        wait_full_and_caught_up(obs, shard_name, segment_seq, 1, "preflight").await;
        1
    }

    async fn try_checked_detail(
        admin: &AdminHttpClient,
        shard_name: &str,
        segment_seq: u32,
    ) -> Option<SegmentDetailResp> {
        let d = admin
            .get_segment_detail::<_, SegmentDetailResp>(&SegmentDetailReq {
                shard_name: shard_name.to_string(),
                segment_seq,
            })
            .await
            .ok()?;
        for r in &d.replicas {
            assert!(
                r.high_watermark <= r.leo,
                "INVARIANT hw<=leo violated on n{}: hw={} leo={} (shard {shard_name})",
                r.node_id,
                r.high_watermark,
                r.leo
            );
        }
        Some(d)
    }

    /// Tolerant variant of `wait_full_and_caught_up`: the admin node may be
    /// briefly unreachable while it restarts, so connection errors retry until
    /// the deadline instead of panicking.
    async fn wait_full_and_caught_up_tolerant(
        admin_url: &str,
        shard_name: &str,
        segment_seq: u32,
        target: u64,
        stage: &str,
    ) -> SegmentDetailResp {
        let obs = AdminHttpClient::new(admin_url);
        let deadline = Duration::from_secs(150);
        let start = Instant::now();
        let mut last = String::from("no response from admin API");
        loop {
            if let Some(d) = try_checked_detail(&obs, shard_name, segment_seq).await {
                let full = d.segment.leader != 0
                    && d.segment.isr.len() == REPLICA_NUM
                    && d.segment.replicas.len() == REPLICA_NUM;
                let caught = d.replicas.len() == REPLICA_NUM
                    && d.replicas.iter().all(|r| {
                        r.available
                            && r.in_isr
                            && r.leo == target
                            && r.high_watermark == target
                            && r.log_start_offset == 0
                    });
                if full && caught {
                    return d;
                }
                last = format!(
                    "leader=n{} isr={:?} | {}",
                    d.segment.leader,
                    d.segment.isr,
                    replicas_line(&d)
                );
            }
            if start.elapsed() > deadline {
                panic!("[{stage}] not full-ISR + leo=hw={target} within {deadline:?}: {last}");
            }
            sleep(Duration::from_millis(500)).await;
        }
    }

    /// All three nodes must agree on leader / epoch / ISR and each must hold
    /// every committed record.
    async fn assert_all_nodes_agree(
        shard_name: &str,
        segment_seq: u32,
        expected_leader: u64,
        expected_epoch: u32,
        expected_isr: &[u64],
        cumulative: u64,
    ) {
        for n in NODES {
            let dn =
                checked_detail(&AdminHttpClient::new(admin_url(n)), shard_name, segment_seq).await;
            assert_eq!(
                dn.segment.leader, expected_leader,
                "node{n} leader mismatch"
            );
            assert_eq!(
                dn.segment.leader_epoch, expected_epoch,
                "node{n} epoch mismatch"
            );
            assert_eq!(&sorted_isr(&dn), expected_isr, "node{n} isr mismatch");
            let (leo_n, hw_n) = dn
                .replicas
                .iter()
                .find(|r| r.node_id == n)
                .map(|r| (r.leo, r.high_watermark))
                .unwrap_or((0, 0));
            assert_eq!(leo_n, cumulative, "node{n} leo mismatch");
            assert_eq!(hw_n, cumulative, "node{n} hw mismatch");
        }
    }

    // Basic three-replica replication: acks=all commits on all replicas, all
    // nodes agree on metadata, and the records are readable back.
    #[tokio::test]
    #[ignore = "requires a running 3-node cluster"]
    async fn three_replica_replication_roundtrip() {
        const BATCH: u64 = 20;

        let admin = create_test_env().await;
        let (shard_name, segment_seq) = create_three_replica_shard(&admin, "EngineRocksDB").await;
        let writer = build_write_client();
        let obs = AdminHttpClient::new(admin_url(2));

        let leader = wait_leader_full_isr(&obs, &shard_name, segment_seq).await;
        let mut cumulative = preflight_write(&writer, &obs, &shard_name, segment_seq, leader).await;

        write_acks_all(&writer, leader, &shard_name, cumulative, BATCH).await;
        cumulative += BATCH;
        let d = wait_full_and_caught_up(&obs, &shard_name, segment_seq, cumulative, "after-write")
            .await;

        assert_eq!(sorted_isr(&d), vec![1, 2, 3]);
        assert_all_nodes_agree(
            &shard_name,
            segment_seq,
            d.segment.leader,
            d.segment.leader_epoch,
            &[1, 2, 3],
            cumulative,
        )
        .await;

        let read = read_back_count(&writer, d.segment.leader, &shard_name, cumulative).await;
        assert_eq!(
            read, cumulative,
            "read-back returned {read} records, expected {cumulative}"
        );

        let _ = admin
            .delete_shard(&ShardDeleteReq {
                shard_name: shard_name.clone(),
            })
            .await;
    }

    // A follower that goes down misses the ISR-shrink and write notifications;
    // on restart it must converge through the reconcile path (metadata pull +
    // follower fetch) and rejoin the ISR as a follower with a caught-up log.
    #[tokio::test]
    #[ignore = "requires a running 3-node cluster; restarts one broker process"]
    async fn three_replica_follower_rejoin() {
        const BATCH: u64 = 20;

        let admin = create_test_env().await;
        let (shard_name, segment_seq) = create_three_replica_shard(&admin, "EngineRocksDB").await;
        let writer = build_write_client();
        let obs = AdminHttpClient::new(admin_url(1));

        let leader = wait_leader_full_isr(&obs, &shard_name, segment_seq).await;
        let mut cumulative = preflight_write(&writer, &obs, &shard_name, segment_seq, leader).await;

        let victim = NODES
            .iter()
            .copied()
            .find(|&n| n != leader)
            .expect("a follower exists");
        let observer_node = NODES
            .iter()
            .copied()
            .find(|&n| n != victim)
            .expect("an observer exists");
        let observer = AdminHttpClient::new(admin_url(observer_node));

        // ── kill the follower and wait for it to leave the ISR ──
        kill_node(victim).await;
        {
            let t0 = Instant::now();
            loop {
                let d = checked_detail(&observer, &shard_name, segment_seq).await;
                if !d.segment.isr.contains(&victim) {
                    assert_eq!(
                        d.segment.isr.len(),
                        REPLICA_NUM - 1,
                        "expected ISR size {} after killing n{victim}, got {:?}",
                        REPLICA_NUM - 1,
                        d.segment.isr
                    );
                    break;
                }
                assert!(
                    t0.elapsed() < Duration::from_secs(55),
                    "n{victim} not removed from ISR within 55s: leader=n{} isr={:?}",
                    d.segment.leader,
                    d.segment.isr
                );
                sleep(Duration::from_secs(1)).await;
            }
        }

        // ── degraded write: acks=all commits on the two survivors ──
        write_acks_all(&writer, leader, &shard_name, cumulative, BATCH).await;
        cumulative += BATCH;
        {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let d = checked_detail(&observer, &shard_name, segment_seq).await;
                let survivors: Vec<_> = d.replicas.iter().filter(|r| r.node_id != victim).collect();
                if survivors.len() == REPLICA_NUM - 1
                    && survivors.iter().all(|r| {
                        r.available
                            && r.leo == cumulative
                            && r.high_watermark == cumulative
                            && r.log_start_offset == 0
                    })
                {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "degraded acks=all write did not commit within 30s: {}",
                    replicas_line(&d)
                );
                sleep(Duration::from_millis(500)).await;
            }
        }

        // ── restart the follower and wait for it to catch up ──
        restart_node(victim);
        let d = wait_full_and_caught_up_tolerant(
            &admin_url(observer_node),
            &shard_name,
            segment_seq,
            cumulative,
            "after-rejoin",
        )
        .await;

        assert_eq!(
            sorted_isr(&d),
            vec![1, 2, 3],
            "ISR must recover to {{1,2,3}}"
        );
        assert_eq!(d.segment.leader, leader, "leader must not change");
        assert_ne!(
            d.segment.leader, victim,
            "restarted follower must rejoin as follower, not leader"
        );

        assert_all_nodes_agree(
            &shard_name,
            segment_seq,
            d.segment.leader,
            d.segment.leader_epoch,
            &[1, 2, 3],
            cumulative,
        )
        .await;

        let read = read_back_count(&writer, d.segment.leader, &shard_name, cumulative).await;
        assert_eq!(read, cumulative);

        let hits = scan_logs();
        assert!(
            hits.is_empty(),
            "unexpected log lines after follower rejoin:\n{}",
            hits.join("\n")
        );

        let _ = admin
            .delete_shard(&ShardDeleteReq {
                shard_name: shard_name.clone(),
            })
            .await;
    }

    // All three nodes are stopped at once. On staggered restart the cluster
    // must recover the active segment (elect a leader from the replicas with
    // the highest LEO), keep every committed record, and resume acks=all writes.
    #[tokio::test]
    #[ignore = "requires a running 3-node cluster; restarts all broker processes"]
    async fn three_replica_all_crash_recovery() {
        const BATCH: u64 = 20;

        let admin = create_test_env().await;
        let (shard_name, segment_seq) = create_three_replica_shard(&admin, "EngineRocksDB").await;
        let writer = build_write_client();
        let obs = AdminHttpClient::new(admin_url(2));

        let leader = wait_leader_full_isr(&obs, &shard_name, segment_seq).await;
        let mut cumulative = preflight_write(&writer, &obs, &shard_name, segment_seq, leader).await;
        write_acks_all(&writer, leader, &shard_name, cumulative, BATCH).await;
        cumulative += BATCH;
        wait_full_and_caught_up(&obs, &shard_name, segment_seq, cumulative, "before-crash").await;

        // ── stop every node (graceful SIGINT) ──
        for n in NODES {
            kill_node(n).await;
        }
        sleep(Duration::from_secs(2)).await;

        // ── staggered restart, mirroring scripts/cluster.sh startup order ──
        restart_node(1);
        sleep(Duration::from_secs(8)).await;
        restart_node(2);
        sleep(Duration::from_secs(9)).await;
        restart_node(3);
        sleep(Duration::from_secs(13)).await;

        let d = wait_full_and_caught_up_tolerant(
            &admin_url(1),
            &shard_name,
            segment_seq,
            cumulative,
            "after-all-crash",
        )
        .await;
        assert_eq!(replica_ids(&d), vec![1, 2, 3]);
        assert_eq!(sorted_isr(&d), vec![1, 2, 3]);
        assert!(
            NODES.contains(&d.segment.leader),
            "no valid leader elected after all-crash recovery: n{}",
            d.segment.leader
        );

        // ── committed data survived the crash ──
        let read = read_back_count(&writer, d.segment.leader, &shard_name, cumulative).await;
        assert_eq!(
            read, cumulative,
            "read-back after recovery returned {read}, expected {cumulative}"
        );

        // ── cluster is writable again ──
        write_acks_all(&writer, d.segment.leader, &shard_name, cumulative, BATCH).await;
        cumulative += BATCH;
        let d = wait_full_and_caught_up_tolerant(
            &admin_url(1),
            &shard_name,
            segment_seq,
            cumulative,
            "after-recovery-write",
        )
        .await;

        assert_all_nodes_agree(
            &shard_name,
            segment_seq,
            d.segment.leader,
            d.segment.leader_epoch,
            &[1, 2, 3],
            cumulative,
        )
        .await;

        let read = read_back_count(&writer, d.segment.leader, &shard_name, cumulative).await;
        assert_eq!(read, cumulative);

        let hits = scan_logs();
        assert!(
            hits.is_empty(),
            "unexpected log lines after all-crash recovery:\n{}",
            hits.join("\n")
        );

        let _ = admin
            .delete_shard(&ShardDeleteReq {
                shard_name: shard_name.clone(),
            })
            .await;
    }
}
