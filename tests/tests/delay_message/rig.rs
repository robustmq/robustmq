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

//! Clients for the three-node cluster of `config/cluster/` (started by `scripts/cluster.sh`): the admin HTTP
//! API, Kafka (rdkafka, and raw Produce requests), NATS (async-nats, and a raw connection), AMQP (lapin),
//! MQTT (paho) and mq9 (NATS requests). Every helper names the node it goes through.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use lapin::options::{
    BasicConsumeOptions, BasicGetOptions, BasicPublishOptions, ConfirmSelectOptions,
    ExchangeDeclareOptions, QueueBindOptions, QueueDeclareOptions,
};
use lapin::types::{AMQPValue, FieldTable, ShortString};
use lapin::{BasicProperties, Channel, Connection, ConnectionProperties, ExchangeKind};
use rdkafka::config::ClientConfig;
use rdkafka::consumer::{BaseConsumer, Consumer};
use rdkafka::message::{Header, Headers, OwnedHeaders};
use rdkafka::producer::{FutureProducer, FutureRecord};
use rdkafka::{Message, Offset, TopicPartitionList};
use serde_json::{json, Value};

pub struct Node {
    pub admin: &'static str,
    pub kafka: &'static str,
    pub nats: &'static str,
    pub amqp: u16,
    pub mqtt: u16,
    pub conf: &'static str,
}

/// The nodes of config/cluster/, as `scripts/cluster.sh` starts them.
pub const NODES: [Node; 3] = [
    Node {
        admin: "http://127.0.0.1:58080",
        kafka: "127.0.0.1:9092",
        nats: "127.0.0.1:4222",
        amqp: 5672,
        mqtt: 1883,
        conf: "config/cluster/server-1.toml",
    },
    Node {
        admin: "http://127.0.0.1:58082",
        kafka: "127.0.0.1:9192",
        nats: "127.0.0.1:5222",
        amqp: 5772,
        mqtt: 2883,
        conf: "config/cluster/server-2.toml",
    },
    Node {
        admin: "http://127.0.0.1:58083",
        kafka: "127.0.0.1:9292",
        nats: "127.0.0.1:6222",
        amqp: 5872,
        mqtt: 3883,
        conf: "config/cluster/server-3.toml",
    },
];

/// The tenant every client here uses: NATS and Kafka clients without a tenant, an AMQP connection to the
/// empty vhost and the MQTT user `admin` all land in it.
pub const TENANT: &str = "default";

pub const ENGINES: [&str; 3] = ["EngineMemory", "EngineRocksDB", "EngineSegment"];

/// The delay most cases use, in seconds.
pub const DELAY: u64 = 4;

/// A name no other run or test uses: the prefix and twelve hex digits.
pub fn fresh(prefix: &str) -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    format!("{prefix}{}", &id[..12])
}

/// Seconds since the epoch, with the fraction.
pub fn epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs_f64()
}

/// Sleeps until `secs` seconds after `t0`.
pub async fn until(t0: Instant, secs: f64) {
    let at = t0 + Duration::from_secs_f64(secs.max(0.0));
    let now = Instant::now();
    if at > now {
        tokio::time::sleep(at - now).await;
    }
}

/// The last line of every test: the runner looks for it with the id it exported.
pub fn finished(name: &str) {
    let run_id = ::std::env::var("DELAY_DELIVERY_RUN_ID").unwrap_or_else(|_| "manual".to_string());
    println!("delay-delivery-finished {name} {run_id}");
}

/// Collects the failed cases of one test and fails the test once, naming each.
#[derive(Default)]
pub struct Cases(Vec<String>);

impl Cases {
    pub fn check(&mut self, case: &str, ok: bool, detail: impl FnOnce() -> String) {
        if ok {
            println!("ok   {case}");
        } else {
            let d = detail();
            println!("FAIL {case}: {d}");
            self.0.push(format!("{case}: {d}"));
        }
    }
    pub fn eq<T: PartialEq + ::std::fmt::Debug>(&mut self, case: &str, want: &T, got: &T) {
        self.check(case, want == got, || {
            format!("expected {want:?}, got {got:?}")
        });
    }
    pub fn failed(&self) -> usize {
        self.0.len()
    }
    /// Takes in the failed cases of another set, run beside this one.
    pub fn absorb(&mut self, other: Cases) {
        self.0.extend(other.0);
    }
    pub fn end(self, name: &str) {
        assert!(
            self.0.is_empty(),
            "{} case(s) failed:\n{}",
            self.0.len(),
            self.0.join("\n")
        );
        finished(name);
    }
}

// ---------------------------------------------------------------------------------------------------------
// The admin API

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .expect("http client")
}

/// One admin call through one node (`path` after `/api`): the HTTP status and the answer as JSON. An
/// answer that is not JSON comes back as `{"code": -2, "error": <its text>}`, and a transport failure as
/// status 0 and `{"code": -1}`.
pub async fn admin_call(
    node: usize,
    method: &str,
    path: &str,
    body: Option<Value>,
    query: &[(&str, &str)],
) -> (u16, Value) {
    let url = format!("{}/api{path}", NODES[node].admin);
    let req = if method == "GET" {
        http().get(&url).query(query)
    } else {
        http().post(&url).json(&body.unwrap_or(json!({})))
    };
    match req.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            (
                status,
                serde_json::from_str(&text).unwrap_or_else(|_| json!({"code": -2, "error": text})),
            )
        }
        Err(e) => (0, json!({"code": -1, "error": e.to_string()})),
    }
}

pub async fn admin(
    node: usize,
    method: &str,
    path: &str,
    body: Option<Value>,
    query: &[(&str, &str)],
) -> Value {
    admin_call(node, method, path, body, query).await.1
}

/// A POST whose body is the given text, sent as JSON whatever it holds: the HTTP status and the answer.
pub async fn admin_post_text(node: usize, path: &str, text: &str) -> (u16, Value) {
    let url = format!("{}/api{path}", NODES[node].admin);
    match http()
        .post(&url)
        .header("content-type", "application/json")
        .body(text.to_string())
        .send()
        .await
    {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            (
                status,
                serde_json::from_str(&text).unwrap_or_else(|_| json!({"code": -2, "error": text})),
            )
        }
        Err(e) => (0, json!({"code": -1, "error": e.to_string()})),
    }
}

/// An admin answer is an error when its HTTP status is one, or its `code` is not 0.
pub fn is_error(status: u16, v: &Value) -> bool {
    status >= 400 || v["code"] != 0
}

fn port_open(addr: &str) -> bool {
    TcpStream::connect_timeout(&addr.parse().expect("address"), Duration::from_secs(2)).is_ok()
}

/// A node serves clients once its Kafka, NATS, AMQP and MQTT listeners accept connections.
fn serving(node: &Node) -> bool {
    port_open(node.kafka)
        && port_open(node.nats)
        && port_open(&format!("127.0.0.1:{}", node.amqp))
        && port_open(&format!("127.0.0.1:{}", node.mqtt))
}

/// Every node serves its four protocols, answers its admin API and lists all three brokers.
pub async fn wait_cluster() {
    let deadline = Instant::now() + Duration::from_secs(240);
    for (i, node) in NODES.iter().enumerate() {
        loop {
            if serving(node) {
                let v = admin(i, "GET", "/info", None, &[]).await;
                let listed = v["data"]["broker_node_list"]
                    .as_array()
                    .map(|l| l.len())
                    .unwrap_or(0);
                if v["code"] == 0 && listed >= 3 {
                    break;
                }
            }
            assert!(
                Instant::now() < deadline,
                "node {} is not serving a three-node cluster",
                node.admin
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    tokio::task::spawn_blocking(separate_connection_ids)
        .await
        .expect("ids");
}

/// Every node answers its admin `/info` with code 0: the check of the damage-only cases.
pub async fn nodes_answer() -> Result<(), String> {
    for n in 0..3 {
        let v = admin(n, "GET", "/info", None, &[]).await;
        if v["code"] != 0 {
            return Err(format!("node {}: {v}", n + 1));
        }
    }
    Ok(())
}

/// The id a node gave its latest connection: the `client_id` in the INFO a raw NATS connection reads.
fn connection_id(node: usize) -> Option<u64> {
    let addr: ::std::net::SocketAddr = NODES[node].nats.parse().ok()?;
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).ok()?;
    let v: Value = serde_json::from_str(line.trim().strip_prefix("INFO ")?).ok()?;
    v["client_id"].as_u64()
}

/// Opens and closes up to `n` NATS connections to a node, 32 at a time, each read up to its INFO line (so
/// the node has given it an id), for at most `secs` seconds. Returns how many it opened.
fn burn_ids(node: usize, n: u64, secs: f64) -> u64 {
    let deadline = Instant::now() + Duration::from_secs_f64(secs);
    let addr: ::std::net::SocketAddr = NODES[node].nats.parse().expect("address");
    let done = ::std::sync::Arc::new(::std::sync::atomic::AtomicU64::new(0));
    let threads: Vec<_> = (0..32u64)
        .map(|t| {
            let k = n / 32 + u64::from(t < n % 32);
            let done = done.clone();
            ::std::thread::spawn(move || {
                for _ in 0..k {
                    if Instant::now() > deadline {
                        return;
                    }
                    if let Ok(s) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) {
                        s.set_read_timeout(Some(Duration::from_secs(1))).ok();
                        let mut line = String::new();
                        if BufReader::new(&s).read_line(&mut line).is_ok()
                            && line.starts_with("INFO")
                        {
                            done.fetch_add(1, ::std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                }
            })
        })
        .collect();
    for t in threads {
        let _ = t.join();
    }
    done.load(::std::sync::atomic::Ordering::Relaxed)
}

/// A lock on a file in the temporary directory, held while one test spreads the connection ids; none when
/// the file cannot be opened or locked.
fn ids_lock() -> Option<::std::fs::File> {
    let path = ::std::env::temp_dir().join("robustmq-delay-delivery-ids.lock");
    let f = ::std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .ok()?;
    f.lock().ok()?;
    Some(f)
}

/// Keeps the three nodes' connection ids at least 1,500 apart, spending at most about 40 s. Currently connection ids count from 1 in
/// each broker process and a NATS SUB is broadcast to every node, so a client of any protocol on another
/// node with the subscriber's id is sent the subscriber's messages (`repos/robustmq/notes.md`, 214).
/// Each test starts with this, and so does the cluster after a restart. Tests run side by side, so one
/// spreads the ids at a time (a file lock) and the next finds them apart.
pub fn separate_connection_ids() {
    const GAP: u64 = 1500;
    let _lock = ids_lock();
    let started = Instant::now();
    for _ in 0..3 {
        let mut ids: Vec<(u64, usize)> = (0..3)
            .filter_map(|n| connection_id(n).map(|id| (id, n)))
            .collect();
        if ids.len() < 3 {
            return;
        }
        ids.sort();
        let mut need = Vec::new();
        let mut prev = ids[0].0;
        for (id, n) in &ids[1..] {
            let target = prev + GAP;
            if *id < target {
                need.push((*n, target - id));
                prev = target;
            } else {
                prev = *id;
            }
        }
        if need.is_empty() {
            return;
        }
        let left = 40.0 - started.elapsed().as_secs_f64();
        if left <= 0.0 {
            println!("connection ids {ids:?}: left as they are after 40 s");
            return;
        }
        for (n, k) in need {
            let opened = burn_ids(n, k, left / 2.0);
            println!(
                "connection ids {ids:?}: node {} took {opened} of {k} connections, {:.1} s in",
                n + 1,
                started.elapsed().as_secs_f64()
            );
        }
    }
}

/// Creates a topic through one node's admin API (`source` one of NATS, Kafka, AMQP), asking again while
/// the answer is an error (a new topic can be refused under load), up to five times.
pub async fn make_topic(
    node: usize,
    topic: &str,
    engine: &str,
    source: &str,
    partitions: u32,
) -> Result<(), String> {
    make_topic_in(node, TENANT, topic, engine, source, partitions).await
}

/// `make_topic` in a given tenant.
pub async fn make_topic_in(
    node: usize,
    tenant: &str,
    topic: &str,
    engine: &str,
    source: &str,
    partitions: u32,
) -> Result<(), String> {
    let mut last = Value::Null;
    for _ in 0..5 {
        last = admin(
            node,
            "POST",
            "/cluster/topic/create",
            Some(json!({"tenant": tenant, "topic_name": topic,
            "storage_type": engine, "source": source, "partition": partitions, "replication": 1})),
            &[],
        )
        .await;
        if last["code"] == 0 {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
    Err(format!(
        "create {topic} in tenant {tenant} on {engine}: {last}"
    ))
}

/// Makes many topics, eight at a time: (topic, engine, source, partitions) each. Returns the failures.
pub async fn make_topics(node: usize, topics: &[(String, String, &str, u32)]) -> Vec<String> {
    let mut failed = Vec::new();
    for chunk in topics.chunks(8) {
        let made = futures::future::join_all(
            chunk
                .iter()
                .map(|(t, e, s, p)| make_topic(node, t, e, s, *p)),
        )
        .await;
        failed.extend(made.into_iter().filter_map(|r| r.err()));
    }
    failed
}

/// What the admin API's message read gives for a topic, from offset 0: each message's content.
pub async fn admin_read(node: usize, topic: &str) -> Result<Vec<String>, String> {
    let v = admin(
        node,
        "POST",
        "/cluster/message/read",
        Some(json!({"tenant": TENANT, "topic": topic, "offset": 0})),
        &[],
    )
    .await;
    if v["code"] != 0 {
        return Err(v.to_string());
    }
    Ok(v["data"]["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|m| m["content"].as_str().unwrap_or_default().to_string())
        .collect())
}

// ---------------------------------------------------------------------------------------------------------
// The waiting messages: `GET /api/cluster/delay-message/list` and `POST /api/cluster/delay-message/cancel`

/// One page of the list through one node: its entries and `total_count`. The entries are `data.data`,
/// as on the other admin lists, or `data` itself where that is the list.
pub async fn delay_list(
    node: usize,
    query: &[(&str, &str)],
) -> Result<(Vec<Value>, Option<u64>), String> {
    let (status, v) = admin_call(node, "GET", "/cluster/delay-message/list", None, query).await;
    if is_error(status, &v) {
        return Err(format!("HTTP {status}: {v}"));
    }
    if let Some(rows) = v["data"]["data"].as_array() {
        return Ok((rows.clone(), v["data"]["total_count"].as_u64()));
    }
    if let Some(rows) = v["data"].as_array() {
        return Ok((rows.clone(), None));
    }
    Err(format!("no list in {v}"))
}

/// Every waiting message the list gives through one node, in one page.
pub async fn delay_list_all(node: usize) -> Result<Vec<Value>, String> {
    delay_list(node, &[("limit", "100000"), ("page", "1")])
        .await
        .map(|(rows, _)| rows)
}

/// A field of an entry as text: a string as it is, a number in decimal.
pub fn field(e: &Value, name: &str) -> String {
    match &e[name] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// An entry's `due_time` in seconds since the epoch (the text names no form). A number, or a string of
/// one, is read as seconds, or as milliseconds when it is past the year 5138 as seconds. A date and time
/// is read as the repository's other admin lists write one, `2026-12-15 08:03:12` in the local time zone
/// (`timestamp_to_local_datetime`), or as RFC 3339, `2026-12-15T08:03:12.5Z` or with an offset.
pub fn due_secs(e: &Value) -> Option<f64> {
    let n = match &e["due_time"] {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => match s.trim().parse::<f64>() {
            Ok(n) => Some(n),
            Err(_) => return date_secs(s.trim()),
        },
        _ => None,
    }?;
    Some(if n > 1e11 { n / 1000.0 } else { n })
}

/// Seconds since the epoch of a date and time `YYYY-MM-DD HH:MM:SS` (or with `T`), with an optional
/// fraction, then `Z`, an offset `+HH:MM` or `-HH:MM`, or nothing for the local time zone.
pub fn date_secs(s: &str) -> Option<f64> {
    let (naive, frac, rest) = civil_secs(s)?;
    let offset = match rest {
        "" => local_offset(),
        "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let t = &rest[1..];
            if t.len() != 5 || t.as_bytes()[2] != b':' {
                return None;
            }
            sign * (digits(&t[0..2])? * 3600 + digits(&t[3..5])? * 60)
        }
    };
    Some((naive - offset) as f64 + frac)
}

/// The seconds of `YYYY-MM-DD HH:MM:SS[.fff]` read as UTC, the fraction, and the text after them.
fn civil_secs(s: &str) -> Option<(i64, f64, &str)> {
    let b = s.as_bytes();
    if b.len() < 19
        || b[4] != b'-'
        || b[7] != b'-'
        || !matches!(b[10], b' ' | b'T' | b't')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let (y, mo, d) = (digits(&s[0..4])?, digits(&s[5..7])?, digits(&s[8..10])?);
    let (h, mi, se) = (
        digits(&s[11..13])?,
        digits(&s[14..16])?,
        digits(&s[17..19])?,
    );
    let mut rest = &s[19..];
    let mut frac = 0.0;
    if let Some(f) = rest.strip_prefix('.') {
        let k = f.bytes().take_while(|c| c.is_ascii_digit()).count();
        if k == 0 {
            return None;
        }
        frac = format!("0.{}", &f[..k]).parse().ok()?;
        rest = &f[k..];
    }
    // Days since 1970-01-01 of a date in the proleptic Gregorian calendar.
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * ((mo + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some((days * 86_400 + h * 3600 + mi * 60 + se, frac, rest))
}

/// The local time zone's offset from UTC in seconds, as `date +%z` gives it (`+0530`): the broker runs
/// in this same environment. 0 when `date` gives nothing usable.
fn local_offset() -> i64 {
    let out = ::std::process::Command::new("date").arg("+%z").output();
    let text = out
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let sign = match text.as_bytes().first() {
        Some(b'+') => 1,
        Some(b'-') => -1,
        _ => return 0,
    };
    match (
        text.len() == 5,
        text.get(1..3).and_then(digits),
        text.get(3..5).and_then(digits),
    ) {
        (true, Some(h), Some(m)) => sign * (h * 3600 + m * 60),
        _ => 0,
    }
}

fn digits(t: &str) -> Option<i64> {
    if !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit()) {
        t.parse().ok()
    } else {
        None
    }
}

/// The entries whose `target` names this target (it contains the name).
pub fn entries_for<'a>(rows: &'a [Value], target: &str) -> Vec<&'a Value> {
    rows.iter()
        .filter(|e| field(e, "target").contains(target))
        .collect()
}

/// Whether an entry is the one waiting for this target: the protocol (any case), the tenant, the target
/// and a due time within 3 s of `due` (seconds since the epoch). The reason when it is not.
pub fn entry_matches(e: &Value, protocol: &str, target: &str, due: f64) -> Result<(), String> {
    entry_matches_in(e, protocol, TENANT, target, due)
}

/// `entry_matches` for a message stored under a given tenant.
pub fn entry_matches_in(
    e: &Value,
    protocol: &str,
    tenant: &str,
    target: &str,
    due: f64,
) -> Result<(), String> {
    let mut wrong = Vec::new();
    if !field(e, "protocol").eq_ignore_ascii_case(protocol) {
        wrong.push(format!(
            "protocol {:?}, not {protocol}",
            field(e, "protocol")
        ));
    }
    if field(e, "tenant") != tenant {
        wrong.push(format!("tenant {:?}, not {tenant}", field(e, "tenant")));
    }
    if !field(e, "target").contains(target) {
        wrong.push(format!(
            "target {:?} does not name {target}",
            field(e, "target")
        ));
    }
    if e["id"].is_null() || field(e, "id").is_empty() {
        wrong.push("no id".to_string());
    }
    match due_secs(e) {
        Some(d) if (d - due).abs() <= 3.0 => {}
        other => wrong.push(format!(
            "due_time {:?} ({other:?} s), not about {due:.0} s",
            e["due_time"]
        )),
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!("{}: {e}", wrong.join(", ")))
    }
}

/// Waits up to `secs` for the list through `node` to give exactly one entry for each target, and returns
/// what it gave last for each.
pub async fn listed_once(node: usize, targets: &[String], secs: u64) -> Result<Vec<Value>, String> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let rows = delay_list_all(node).await;
        if let Ok(rows) = &rows {
            let found: Vec<Vec<&Value>> = targets.iter().map(|t| entries_for(rows, t)).collect();
            if found.iter().all(|f| f.len() == 1) {
                return Ok(found.into_iter().map(|f| f[0].clone()).collect());
            }
            if Instant::now() > deadline {
                return Err(targets
                    .iter()
                    .zip(found)
                    .filter(|(_, f)| f.len() != 1)
                    .map(|(t, f)| format!("{t} listed {} times: {f:?}", f.len()))
                    .collect::<Vec<_>>()
                    .join("; "));
            }
        } else if Instant::now() > deadline {
            return Err(rows.err().unwrap_or_default());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// `POST /api/cluster/delay-message/cancel` with `{"id": <id>}` through one node.
pub async fn cancel(node: usize, id: &Value) -> (u16, Value) {
    admin_call(
        node,
        "POST",
        "/cluster/delay-message/cancel",
        Some(json!({"id": id})),
        &[],
    )
    .await
}

/// Cancels every message the list gives for these targets, through node 1, and ignores the answers: a
/// test's clean-up, so that no message it left waiting is delivered during a later test.
pub async fn cancel_targets(targets: &[String]) {
    if let Ok(rows) = delay_list_all(0).await {
        for t in targets {
            for e in entries_for(&rows, t) {
                let _ = cancel(0, &e["id"]).await;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Kafka

pub fn kafka_config(node: usize) -> ClientConfig {
    let mut c = ClientConfig::new();
    c.set("bootstrap.servers", NODES[node].kafka)
        .set("client.id", fresh("dd-"))
        .set("socket.timeout.ms", "20000");
    c
}

/// A Kafka header: its name and value (`None` for a null value).
pub type KHeader = (String, Option<Vec<u8>>);

/// One record as Kafka reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Rec {
    pub partition: i32,
    pub offset: i64,
    pub key: Option<Vec<u8>>,
    pub timestamp: Option<i64>,
    pub headers: Vec<KHeader>,
    pub value: Option<Vec<u8>>,
}

/// A record to write: key, headers, value.
#[derive(Clone, Debug)]
pub struct Out {
    pub key: Option<Vec<u8>>,
    pub headers: Vec<KHeader>,
    pub value: Vec<u8>,
}

impl Out {
    pub fn value(v: &str) -> Self {
        Out {
            key: None,
            headers: Vec::new(),
            value: v.as_bytes().to_vec(),
        }
    }
    pub fn delayed(v: &str, delay: &str) -> Self {
        Out {
            key: None,
            headers: vec![("delay".to_string(), Some(delay.as_bytes().to_vec()))],
            value: v.as_bytes().to_vec(),
        }
    }
}

/// Writes records to one partition through Kafka, in order (one request in flight), with `acks` ("0",
/// "1" or "all"). Returns the offsets the broker gave (-1 with acks 0).
pub async fn produce(
    node: usize,
    topic: &str,
    partition: i32,
    records: &[Out],
    acks: &str,
) -> Result<Vec<i64>, String> {
    let producer = producer(node, acks)?;
    produce_with(&producer, topic, partition, records).await
}

/// A producer through one node with these acks, to share among many writes.
pub fn producer(node: usize, acks: &str) -> Result<FutureProducer, String> {
    kafka_config(node)
        .set("message.timeout.ms", "30000")
        .set("linger.ms", "5")
        .set("acks", acks)
        .set("max.in.flight.requests.per.connection", "1")
        .set("message.max.bytes", "4194304")
        .create()
        .map_err(|e| e.to_string())
}

/// `produce` through a producer made by `producer`.
pub async fn produce_with(
    producer: &FutureProducer,
    topic: &str,
    partition: i32,
    records: &[Out],
) -> Result<Vec<i64>, String> {
    let mut sends = Vec::new();
    for r in records {
        let mut hs = OwnedHeaders::new();
        for (k, v) in &r.headers {
            hs = hs.insert(Header {
                key: k.as_str(),
                value: v.as_deref(),
            });
        }
        let mut rec = FutureRecord::to(topic)
            .partition(partition)
            .payload(&r.value[..])
            .headers(hs);
        if let Some(k) = &r.key {
            rec = rec.key(&k[..]);
        }
        sends.push(producer.send(rec, Duration::from_secs(30)));
    }
    let mut out = Vec::new();
    for r in futures::future::join_all(sends).await {
        out.push(r.map_err(|(e, _)| e.to_string())?.offset);
    }
    Ok(out)
}

/// Every record of the partitions, read from the start through Kafka, until `want` records have come or
/// `secs` have passed, then 1.5 s more. Sorted by partition and offset.
pub fn kafka_records(
    node: usize,
    topic: &str,
    partitions: &[i32],
    want: usize,
    secs: u64,
) -> Vec<Rec> {
    let c: BaseConsumer = kafka_config(node)
        .set("group.id", fresh("dd-read-"))
        .set("enable.auto.commit", "false")
        .set("fetch.wait.max.ms", "200")
        .set("fetch.message.max.bytes", "4194304")
        .create()
        .expect("consumer");
    let mut tpl = TopicPartitionList::new();
    for p in partitions {
        tpl.add_partition_offset(topic, *p, Offset::Beginning)
            .expect("partition");
    }
    c.assign(&tpl).expect("assign");
    let mut out = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut grace: Option<Instant> = None;
    loop {
        if out.len() >= want && grace.is_none() {
            grace = Some(Instant::now() + Duration::from_millis(1500));
        }
        if Instant::now() > deadline || grace.is_some_and(|g| Instant::now() > g) {
            break;
        }
        if let Some(Ok(m)) = c.poll(Duration::from_millis(200)) {
            let headers = m
                .headers()
                .map(|h| {
                    h.iter()
                        .map(|x| (x.key.to_string(), x.value.map(|v| v.to_vec())))
                        .collect()
                })
                .unwrap_or_default();
            out.push(Rec {
                partition: m.partition(),
                offset: m.offset(),
                key: m.key().map(|k| k.to_vec()),
                timestamp: m.timestamp().to_millis(),
                headers,
                value: m.payload().map(|v| v.to_vec()),
            });
        }
    }
    out.sort_by_key(|r| (r.partition, r.offset));
    out
}

/// `kafka_records` of many topics, twelve at a time, each on its own thread: (node, topic, partitions,
/// want, secs) each. Answers in the order asked.
pub async fn kafka_records_many(jobs: Vec<(usize, String, Vec<i32>, usize, u64)>) -> Vec<Vec<Rec>> {
    let mut out = Vec::new();
    for chunk in jobs.chunks(12) {
        let handles: Vec<_> = chunk
            .iter()
            .cloned()
            .map(|(node, topic, parts, want, secs)| {
                tokio::task::spawn_blocking(move || kafka_records(node, &topic, &parts, want, secs))
            })
            .collect();
        for h in handles {
            out.push(h.await.expect("read"));
        }
    }
    out
}

/// Reads the partitions from the start for `secs` seconds on a thread of its own: each record, with the
/// time it was first read in seconds since the epoch.
pub fn kafka_watch(
    node: usize,
    topic: String,
    partitions: Vec<i32>,
    secs: f64,
) -> tokio::task::JoinHandle<Vec<(Rec, f64)>> {
    tokio::task::spawn_blocking(move || {
        let c: BaseConsumer = kafka_config(node)
            .set("group.id", fresh("dd-watch-"))
            .set("enable.auto.commit", "false")
            .set("fetch.wait.max.ms", "100")
            .set("fetch.message.max.bytes", "4194304")
            .create()
            .expect("consumer");
        let mut tpl = TopicPartitionList::new();
        for p in &partitions {
            tpl.add_partition_offset(&topic, *p, Offset::Beginning)
                .expect("partition");
        }
        c.assign(&tpl).expect("assign");
        let mut out = Vec::new();
        let deadline = Instant::now() + Duration::from_secs_f64(secs.max(0.0));
        while Instant::now() < deadline {
            if let Some(Ok(m)) = c.poll(Duration::from_millis(100)) {
                let headers = m
                    .headers()
                    .map(|h| {
                        h.iter()
                            .map(|x| (x.key.to_string(), x.value.map(|v| v.to_vec())))
                            .collect()
                    })
                    .unwrap_or_default();
                out.push((
                    Rec {
                        partition: m.partition(),
                        offset: m.offset(),
                        key: m.key().map(|k| k.to_vec()),
                        timestamp: m.timestamp().to_millis(),
                        headers,
                        value: m.payload().map(|v| v.to_vec()),
                    },
                    epoch(),
                ));
            }
        }
        out
    })
}

/// One consumer reading every partition of many topics from the beginning for `secs` seconds: each
/// record with its topic and the epoch time it was read (one consumer, not one a topic: a hundred
/// consumers at once read nothing in time currently).
pub fn kafka_watch_many(
    node: usize,
    topics: Vec<(String, Vec<i32>)>,
    secs: f64,
) -> tokio::task::JoinHandle<Vec<(String, Rec, f64)>> {
    tokio::task::spawn_blocking(move || {
        let c: BaseConsumer = kafka_config(node)
            .set("group.id", fresh("dd-watch-"))
            .set("enable.auto.commit", "false")
            .set("fetch.wait.max.ms", "100")
            .set("fetch.message.max.bytes", "4194304")
            .create()
            .expect("consumer");
        let mut tpl = TopicPartitionList::new();
        for (t, parts) in &topics {
            for p in parts {
                tpl.add_partition_offset(t, *p, Offset::Beginning)
                    .expect("partition");
            }
        }
        c.assign(&tpl).expect("assign");
        let mut out = Vec::new();
        let deadline = Instant::now() + Duration::from_secs_f64(secs.max(0.0));
        while Instant::now() < deadline {
            if let Some(Ok(m)) = c.poll(Duration::from_millis(100)) {
                let headers = m
                    .headers()
                    .map(|h| {
                        h.iter()
                            .map(|x| (x.key.to_string(), x.value.map(|v| v.to_vec())))
                            .collect()
                    })
                    .unwrap_or_default();
                out.push((
                    m.topic().to_string(),
                    Rec {
                        partition: m.partition(),
                        offset: m.offset(),
                        key: m.key().map(|k| k.to_vec()),
                        timestamp: m.timestamp().to_millis(),
                        headers,
                        value: m.payload().map(|v| v.to_vec()),
                    },
                    epoch(),
                ));
            }
        }
        out
    })
}

/// Every record of many topics' partitions, read from the start by one consumer until `want` records
/// have come (then 1.5 s more) or `secs` pass: each with its topic, sorted by topic, partition, offset.
pub fn kafka_read_many(
    node: usize,
    topics: &[(String, Vec<i32>)],
    want: usize,
    secs: f64,
) -> Vec<(String, Rec)> {
    let c: BaseConsumer = kafka_config(node)
        .set("group.id", fresh("dd-read-"))
        .set("enable.auto.commit", "false")
        .set("fetch.wait.max.ms", "200")
        .set("fetch.message.max.bytes", "4194304")
        .create()
        .expect("consumer");
    let mut tpl = TopicPartitionList::new();
    for (t, parts) in topics {
        for p in parts {
            tpl.add_partition_offset(t, *p, Offset::Beginning)
                .expect("partition");
        }
    }
    c.assign(&tpl).expect("assign");
    let mut out: Vec<(String, Rec)> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs_f64(secs.max(0.0));
    let mut grace: Option<Instant> = None;
    loop {
        if out.len() >= want && grace.is_none() {
            grace = Some(Instant::now() + Duration::from_millis(1500));
        }
        if Instant::now() > deadline || grace.is_some_and(|g| Instant::now() > g) {
            break;
        }
        if let Some(Ok(m)) = c.poll(Duration::from_millis(200)) {
            let headers = m
                .headers()
                .map(|h| {
                    h.iter()
                        .map(|x| (x.key.to_string(), x.value.map(|v| v.to_vec())))
                        .collect()
                })
                .unwrap_or_default();
            out.push((
                m.topic().to_string(),
                Rec {
                    partition: m.partition(),
                    offset: m.offset(),
                    key: m.key().map(|k| k.to_vec()),
                    timestamp: m.timestamp().to_millis(),
                    headers,
                    value: m.payload().map(|v| v.to_vec()),
                },
            ));
        }
    }
    out.sort_by(|a, b| (&a.0, a.1.partition, a.1.offset).cmp(&(&b.0, b.1.partition, b.1.offset)));
    out
}

/// The records of a watch whose value is this text.
pub fn watched<'a>(w: &'a [(Rec, f64)], value: &str) -> Vec<&'a (Rec, f64)> {
    w.iter()
        .filter(|(r, _)| r.value.as_deref() == Some(value.as_bytes()))
        .collect()
}

/// (low, high) watermarks of one partition through Kafka.
pub fn watermarks(node: usize, topic: &str, partition: i32) -> Result<(i64, i64), String> {
    let c: BaseConsumer = kafka_config(node).create().map_err(|e| e.to_string())?;
    c.fetch_watermarks(topic, partition, Duration::from_secs(20))
        .map_err(|e| e.to_string())
}

/// Writes `warm` records to each partition of a topic until each is read back, so that the topic takes
/// writes on every node before a case starts (a new topic can drop its first writes). Returns how many
/// warm records each partition holds.
pub async fn kafka_ready(
    node: usize,
    topic: &str,
    partitions: &[i32],
) -> Result<Vec<usize>, String> {
    let mut held = Vec::new();
    for p in partitions {
        let deadline = Instant::now() + Duration::from_secs(40);
        let n = loop {
            let _ = produce(node, topic, *p, &[Out::value("warm")], "all").await;
            let (t, part) = (topic.to_string(), *p);
            let got = tokio::task::spawn_blocking(move || kafka_records(node, &t, &[part], 1, 3))
                .await
                .expect("read");
            if !got.is_empty() || Instant::now() > deadline {
                break got.len();
            }
        };
        if n == 0 {
            return Err(format!(
                "{topic} partition {p} never read back its warm record"
            ));
        }
        held.push(n);
    }
    Ok(held)
}

/// A record batch (magic 2) of the records, no compression, created at `ts` ms.
pub fn record_batch(records: &[Out], ts: i64) -> Vec<u8> {
    fn varint(buf: &mut Vec<u8>, v: i64) {
        let mut z = ((v << 1) ^ (v >> 63)) as u64;
        while z >= 0x80 {
            buf.push((z as u8 & 0x7f) | 0x80);
            z >>= 7;
        }
        buf.push(z as u8);
    }
    fn bytes(buf: &mut Vec<u8>, b: Option<&[u8]>) {
        match b {
            None => varint(buf, -1),
            Some(b) => {
                varint(buf, b.len() as i64);
                buf.extend(b);
            }
        }
    }
    let mut body = Vec::new();
    for (i, r) in records.iter().enumerate() {
        let mut rec = vec![0u8];
        varint(&mut rec, 0);
        varint(&mut rec, i as i64);
        bytes(&mut rec, r.key.as_deref());
        bytes(&mut rec, Some(&r.value));
        varint(&mut rec, r.headers.len() as i64);
        for (k, v) in &r.headers {
            bytes(&mut rec, Some(k.as_bytes()));
            bytes(&mut rec, v.as_deref());
        }
        varint(&mut body, rec.len() as i64);
        body.extend(rec);
    }
    let mut tail = Vec::new();
    tail.extend(0_i16.to_be_bytes());
    tail.extend((records.len() as i32 - 1).to_be_bytes());
    tail.extend(ts.to_be_bytes());
    tail.extend(ts.to_be_bytes());
    tail.extend((-1_i64).to_be_bytes());
    tail.extend((-1_i16).to_be_bytes());
    tail.extend((-1_i32).to_be_bytes());
    tail.extend((records.len() as i32).to_be_bytes());
    tail.extend(body);
    let mut crc = !0_u32;
    for byte in &tail {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0x82F6_3B78
            } else {
                crc >> 1
            };
        }
    }
    let mut batch = Vec::new();
    batch.extend(0_i64.to_be_bytes());
    batch.extend((tail.len() as i32 + 9).to_be_bytes());
    batch.extend((-1_i32).to_be_bytes());
    batch.push(2);
    batch.extend((!crc).to_be_bytes());
    batch.extend(tail);
    batch
}

fn put_str(buf: &mut Vec<u8>, s: &str) {
    buf.extend((s.len() as i16).to_be_bytes());
    buf.extend(s.as_bytes());
}

/// One Produce v3 request (acks all) of one record batch to one partition, written by hand on its own
/// connection: the partition's error code and base offset, or why no answer came.
pub fn raw_produce(
    node: usize,
    topic: &str,
    partition: i32,
    records: &[Out],
) -> Result<(i16, i64), String> {
    let batch = record_batch(records, (epoch() * 1000.0) as i64);
    let mut body = Vec::new();
    body.extend((-1_i16).to_be_bytes());
    body.extend((-1_i16).to_be_bytes());
    body.extend(15000_i32.to_be_bytes());
    body.extend(1_i32.to_be_bytes());
    put_str(&mut body, topic);
    body.extend(1_i32.to_be_bytes());
    body.extend(partition.to_be_bytes());
    body.extend((batch.len() as i32).to_be_bytes());
    body.extend(&batch);
    let mut req = Vec::new();
    req.extend(0_i16.to_be_bytes());
    req.extend(3_i16.to_be_bytes());
    req.extend(41_i32.to_be_bytes());
    put_str(&mut req, "dd-raw");
    req.extend(body);
    let mut s = TcpStream::connect(NODES[node].kafka).map_err(|e| format!("connect: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(20))).ok();
    s.write_all(&(req.len() as i32).to_be_bytes())
        .map_err(|e| format!("write: {e}"))?;
    s.write_all(&req).map_err(|e| format!("write: {e}"))?;
    let mut len = [0u8; 4];
    s.read_exact(&mut len)
        .map_err(|e| format!("no answer: {e}"))?;
    let mut resp = vec![0u8; i32::from_be_bytes(len).max(0) as usize];
    s.read_exact(&mut resp)
        .map_err(|e| format!("short answer: {e}"))?;
    // correlation id, topics [name, partitions [index, error code, base offset, log append time]], throttle
    let mut at = 4;
    let mut take = |n: usize| -> Result<Vec<u8>, String> {
        if at + n > resp.len() {
            return Err(format!("answer ends early: {resp:?}"));
        }
        let part = resp[at..at + n].to_vec();
        at += n;
        Ok(part)
    };
    let _topics = take(4)?;
    let name_len = i16::from_be_bytes(take(2)?.try_into().expect("2 bytes"));
    take(name_len.max(0) as usize)?;
    let _partitions = take(4)?;
    let _index = take(4)?;
    let code = i16::from_be_bytes(take(2)?.try_into().expect("2 bytes"));
    let base = i64::from_be_bytes(take(8)?.try_into().expect("8 bytes"));
    Ok((code, base))
}

// ---------------------------------------------------------------------------------------------------------
// NATS

pub async fn nats(node: usize) -> async_nats::Client {
    async_nats::ConnectOptions::new()
        .connect(NODES[node].nats)
        .await
        .unwrap_or_else(|e| panic!("NATS connect to node {}: {e}", node + 1))
}

/// A NATS header block: each name and value, in the order the names sort, values in order.
pub type NHeaders = Vec<(String, String)>;

pub fn nats_headers(h: &[(&str, &str)]) -> async_nats::HeaderMap {
    let mut m = async_nats::HeaderMap::new();
    for (k, v) in h {
        m.append(k.to_string(), v.to_string());
    }
    m
}

/// One message a subscription received.
#[derive(Clone, Debug)]
pub struct NMsg {
    pub subject: String,
    pub payload: Vec<u8>,
    pub headers: NHeaders,
    pub reply: Option<String>,
    pub at: Instant,
}

impl NMsg {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.payload).to_string()
    }
}

fn nmsg(m: async_nats::Message) -> NMsg {
    let mut headers: NHeaders = Vec::new();
    if let Some(h) = &m.headers {
        for (k, vs) in h.iter() {
            for v in vs {
                headers.push((AsRef::<str>::as_ref(k).to_string(), v.as_str().to_string()));
            }
        }
    }
    headers.sort_by(|a, b| a.0.cmp(&b.0));
    NMsg {
        subject: m.subject.to_string(),
        payload: m.payload.to_vec(),
        headers,
        reply: m.reply.map(|r| r.to_string()),
        at: Instant::now(),
    }
}

/// One subscription and every message it has received whose subject it covers. A message of another
/// subject is dropped: currently a client on another node with the same connection id can be sent this
/// subscription's messages, and this one theirs.
pub struct Tap {
    pub label: String,
    pub covers: String,
    pub sub: async_nats::Subscriber,
    pub got: Vec<NMsg>,
}

impl Tap {
    /// `covers` is the subject, or a prefix ending in `.` for a wildcard subscription.
    pub fn new(label: &str, covers: &str, sub: async_nats::Subscriber) -> Self {
        Tap {
            label: label.to_string(),
            covers: covers.to_string(),
            sub,
            got: Vec::new(),
        }
    }
    fn keep(&self, subject: &str) -> bool {
        if self.covers.ends_with('.') {
            subject.starts_with(&self.covers)
        } else {
            subject == self.covers
        }
    }
    /// The messages received with this payload.
    pub fn with(&self, payload: &str) -> Vec<&NMsg> {
        self.got
            .iter()
            .filter(|m| m.payload == payload.as_bytes())
            .collect()
    }
    /// The messages received that are not warm-up messages.
    pub fn real(&self) -> Vec<&NMsg> {
        self.got
            .iter()
            .filter(|m| !m.payload.starts_with(b"warm"))
            .collect()
    }
}

/// Reads every tap for `ms` milliseconds.
pub async fn drain(taps: &mut [&mut Tap], ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    loop {
        for t in taps.iter_mut() {
            while let Ok(Some(m)) =
                tokio::time::timeout(Duration::from_millis(10), t.sub.next()).await
            {
                let m = nmsg(m);
                if t.keep(&m.subject) {
                    t.got.push(m);
                }
            }
        }
        if Instant::now() >= until {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

/// Reads every tap until `done` holds or `secs` pass.
pub async fn drain_until<F>(taps: &mut [&mut Tap], secs: f64, done: F)
where
    F: Fn(&[&mut Tap]) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs_f64(secs.max(0.0));
    while !done(taps) && Instant::now() < deadline {
        drain(taps, 200).await;
    }
}

/// Publishes a `warm|<n>` message to each (client, subject) every 400 ms until each tap has received a
/// warm message, or 40 s pass. Returns the labels of the taps that never did.
pub async fn nats_warm(
    pubs: &[(&async_nats::Client, String)],
    taps: &mut [&mut Tap],
) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut n = 0;
    loop {
        let missing: Vec<String> = taps
            .iter()
            .filter(|t| !t.got.iter().any(|m| m.payload.starts_with(b"warm")))
            .map(|t| t.label.clone())
            .collect();
        if missing.is_empty() || Instant::now() > deadline {
            return missing;
        }
        for (c, s) in pubs {
            let _ = c
                .publish(s.clone(), bytes::Bytes::from(format!("warm|{n}")))
                .await;
            let _ = c.flush().await;
        }
        n += 1;
        drain(taps, 400).await;
    }
}

/// One raw NATS connection (CONNECT with `verbose` off and `headers` on); the server's PINGs are answered.
pub struct NatsConn {
    writer: TcpStream,
    reader: BufReader<TcpStream>,
}

impl NatsConn {
    pub fn open(node: usize) -> Result<Self, String> {
        let s = TcpStream::connect(NODES[node].nats).map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(Duration::from_secs(10))).ok();
        let writer = s.try_clone().map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(s);
        let mut info = String::new();
        reader.read_line(&mut info).map_err(|e| e.to_string())?;
        if !info.starts_with("INFO") {
            return Err(format!("the server greeted with {info:?}"));
        }
        let mut conn = NatsConn { writer, reader };
        let (lines, closed) = conn.send(
            b"CONNECT {\"verbose\":false,\"pedantic\":false,\"headers\":true,\"protocol\":1}\r\n",
        );
        if closed || lines.iter().any(|l| l.starts_with("-ERR")) {
            return Err(format!("CONNECT answered {lines:?}, closed {closed}"));
        }
        Ok(conn)
    }

    /// Sends protocol bytes and a PING: the lines the server sent up to its PONG (its own PINGs left out),
    /// and whether it closed the connection.
    pub fn send(&mut self, bytes: &[u8]) -> (Vec<String>, bool) {
        let mut out = bytes.to_vec();
        out.extend(b"PING\r\n");
        if self.writer.write_all(&out).is_err() {
            return (Vec::new(), true);
        }
        let mut lines = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut l = String::new();
            match self.reader.read_line(&mut l) {
                Ok(0) => return (lines, true),
                Ok(_) => {
                    let l = l.trim_end().to_string();
                    if l == "PING" {
                        let _ = self.writer.write_all(b"PONG\r\n");
                        continue;
                    }
                    let pong = l == "PONG";
                    lines.push(l);
                    if pong {
                        return (lines, false);
                    }
                }
                Err(e) => {
                    let timed_out = matches!(
                        e.kind(),
                        ::std::io::ErrorKind::WouldBlock | ::std::io::ErrorKind::TimedOut
                    );
                    return (lines, !timed_out);
                }
            }
            if Instant::now() > deadline {
                return (lines, false);
            }
        }
    }

    /// An HPUB of the header lines and payload: what the server answered, and whether it closed.
    pub fn hpub(
        &mut self,
        subject: &str,
        headers: &[(&str, &str)],
        payload: &[u8],
    ) -> (Vec<String>, bool) {
        let mut block = b"NATS/1.0\r\n".to_vec();
        for (k, v) in headers {
            block.extend(format!("{k}: {v}\r\n").as_bytes());
        }
        block.extend(b"\r\n");
        let mut msg = format!(
            "HPUB {subject} {} {}\r\n",
            block.len(),
            block.len() + payload.len()
        )
        .into_bytes();
        msg.extend(&block);
        msg.extend(payload);
        msg.extend(b"\r\n");
        self.send(&msg)
    }
}

// ---------------------------------------------------------------------------------------------------------
// AMQP

pub async fn amqp(node: usize) -> Result<(Connection, Channel), String> {
    let uri = format!("amqp://admin:robustmq@127.0.0.1:{}/", NODES[node].amqp);
    let conn = Connection::connect(&uri, ConnectionProperties::default())
        .await
        .map_err(|e| format!("AMQP connect to node {}: {e}", node + 1))?;
    let ch = conn.create_channel().await.map_err(|e| e.to_string())?;
    Ok((conn, ch))
}

/// The user, and its password, that `make_tenant` puts in each tenant it makes: AMQP logs in on the
/// virtual host's tenant, and `admin` is a user of the default tenant alone.
pub const VHOST_USER: &str = "dduser";
pub const VHOST_PASSWORD: &str = "ddpass";

/// An AMQP connection and channel through `node` to a virtual host. In this repository the virtual host
/// is the tenant (docs/en/RobustMQ-AMQP/AMQPCoreConcepts.md): `""` is the default tenant, as `amqp`
/// opens it; any other is a tenant made by `make_tenant`, logged in as its user.
pub async fn amqp_on(node: usize, vhost: &str) -> Result<(Connection, Channel), String> {
    if vhost.is_empty() {
        return amqp(node).await;
    }
    let uri = format!(
        "amqp://{VHOST_USER}:{VHOST_PASSWORD}@127.0.0.1:{}/{vhost}",
        NODES[node].amqp
    );
    let conn = tokio::time::timeout(
        Duration::from_secs(15),
        Connection::connect(&uri, ConnectionProperties::default()),
    )
    .await
    .map_err(|_| {
        format!(
            "AMQP connect to node {} on vhost {vhost}: no answer in 15 s",
            node + 1
        )
    })?
    .map_err(|e| format!("AMQP connect to node {} on vhost {vhost}: {e}", node + 1))?;
    let ch = conn.create_channel().await.map_err(|e| e.to_string())?;
    Ok((conn, ch))
}

/// A tenant of its own, made through the admin API (`/cluster/tenant/create`), with the user `VHOST_USER`
/// in it (`/cluster/user/create`). Returns its name once an AMQP connection to that virtual host opens
/// through every node (a new user reaches each node a little later), or an error after 60 s.
pub async fn make_tenant() -> Result<String, String> {
    let tenant = fresh("ddt");
    let v = admin(
        0,
        "POST",
        "/cluster/tenant/create",
        Some(json!({"tenant_name": tenant, "desc": "delayed delivery tests"})),
        &[],
    )
    .await;
    if v["code"] != 0 {
        return Err(format!("create tenant {tenant}: {v}"));
    }
    let v = admin(
        0,
        "POST",
        "/cluster/user/create",
        Some(json!({"tenant": tenant, "username": VHOST_USER,
        "password": VHOST_PASSWORD, "is_superuser": false})),
        &[],
    )
    .await;
    if v["code"] != 0 {
        return Err(format!("create user {VHOST_USER} in tenant {tenant}: {v}"));
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    for node in 0..NODES.len() {
        loop {
            match amqp_on(node, &tenant).await {
                Ok(_) => break,
                Err(e) if Instant::now() > deadline => return Err(format!("tenant {tenant}: {e}")),
                Err(_) => tokio::time::sleep(Duration::from_millis(500)).await,
            }
        }
    }
    Ok(tenant)
}

/// An AMQP queue of one partition: made through the admin API on `engine`, then declared. (Currently
/// `basic.get` reads a queue's partition 0 alone, and a publish goes to a partition in turn.)
pub async fn amqp_queue(
    ch: &Channel,
    node: usize,
    queue: &str,
    engine: &str,
) -> Result<(), String> {
    amqp_queue_on(ch, node, "", queue, engine).await
}

/// `amqp_queue` on a virtual host: the topic is made in its tenant, and `ch` is a channel to that vhost.
pub async fn amqp_queue_on(
    ch: &Channel,
    node: usize,
    vhost: &str,
    queue: &str,
    engine: &str,
) -> Result<(), String> {
    make_topic_in(
        node,
        if vhost.is_empty() { TENANT } else { vhost },
        queue,
        engine,
        "AMQP",
        1,
    )
    .await?;
    ch.queue_declare(queue, QueueDeclareOptions::default(), FieldTable::default())
        .await
        .map(|_| ())
        .map_err(|e| format!("declare {queue}: {e}"))
}

pub async fn amqp_exchange(ch: &Channel, name: &str, kind: ExchangeKind) -> Result<(), String> {
    ch.exchange_declare(
        name,
        kind,
        ExchangeDeclareOptions::default(),
        FieldTable::default(),
    )
    .await
    .map_err(|e| format!("exchange {name}: {e}"))
}

pub async fn amqp_bind(
    ch: &Channel,
    queue: &str,
    exchange: &str,
    key: &str,
    args: FieldTable,
) -> Result<(), String> {
    ch.queue_bind(queue, exchange, key, QueueBindOptions::default(), args)
        .await
        .map_err(|e| format!("bind {queue} to {exchange}: {e}"))
}

pub fn table(entries: &[(&str, AMQPValue)]) -> FieldTable {
    let mut t = FieldTable::default();
    for (k, v) in entries {
        t.insert(ShortString::from(k.to_string()), v.clone());
    }
    t
}

pub fn long_string(s: &str) -> AMQPValue {
    AMQPValue::LongString(s.into())
}

/// Publishes one message; in confirm mode, waits for the broker's answer: Ok(true) for an ack,
/// Ok(false) for a nack.
pub async fn amqp_publish(
    ch: &Channel,
    exchange: &str,
    key: &str,
    body: &[u8],
    props: BasicProperties,
) -> Result<bool, String> {
    let confirm = ch
        .basic_publish(exchange, key, BasicPublishOptions::default(), body, props)
        .await
        .map_err(|e| e.to_string())?;
    let c = confirm.await.map_err(|e| e.to_string())?;
    Ok(!c.is_nack())
}

pub async fn amqp_confirm_mode(ch: &Channel) -> Result<(), String> {
    ch.confirm_select(ConfirmSelectOptions::default())
        .await
        .map_err(|e| e.to_string())
}

/// One message as `basic.get` returns it: the body and the properties, each as text.
#[derive(Clone, Debug, PartialEq)]
pub struct AMsg {
    pub body: Vec<u8>,
    pub props: Vec<(String, String)>,
}

/// The properties as (name, value) text, with the `delay` header left out and an empty header table
/// taken as none. A header's value is its text (`header_text`).
pub fn amqp_props(p: &BasicProperties) -> Vec<(String, String)> {
    let mut out = vec![
        (
            "content_type".to_string(),
            format!("{:?}", p.content_type()),
        ),
        (
            "content_encoding".to_string(),
            format!("{:?}", p.content_encoding()),
        ),
        (
            "delivery_mode".to_string(),
            format!("{:?}", p.delivery_mode()),
        ),
        ("priority".to_string(), format!("{:?}", p.priority())),
        (
            "correlation_id".to_string(),
            format!("{:?}", p.correlation_id()),
        ),
        ("reply_to".to_string(), format!("{:?}", p.reply_to())),
        ("expiration".to_string(), format!("{:?}", p.expiration())),
        ("message_id".to_string(), format!("{:?}", p.message_id())),
        ("timestamp".to_string(), format!("{:?}", p.timestamp())),
        ("type".to_string(), format!("{:?}", p.kind())),
        ("user_id".to_string(), format!("{:?}", p.user_id())),
        ("app_id".to_string(), format!("{:?}", p.app_id())),
        ("cluster_id".to_string(), format!("{:?}", p.cluster_id())),
    ];
    if let Some(h) = p.headers() {
        for (k, v) in h.inner() {
            if k.as_str() != "delay" {
                out.push((format!("header {}", k.as_str()), header_text(v)));
            }
        }
    }
    out
}

/// A header's value as text: a string's characters, a number's or a boolean's printed form. The
/// broker gives each header of an undelayed message back as a long string of that text, and a delayed
/// message's headers must be both unaltered and as though first published at delivery: a value is compared by
/// its text, whether it comes back typed or as text. Any other value (a table, an array, bytes, a
/// decimal, a timestamp, void) keeps its type in the text.
pub fn header_text(v: &AMQPValue) -> String {
    match v {
        AMQPValue::LongString(s) => String::from_utf8_lossy(s.as_bytes()).into_owned(),
        AMQPValue::ShortString(s) => s.as_str().to_string(),
        AMQPValue::Boolean(b) => b.to_string(),
        AMQPValue::ShortShortInt(n) => n.to_string(),
        AMQPValue::ShortShortUInt(n) => n.to_string(),
        AMQPValue::ShortInt(n) => n.to_string(),
        AMQPValue::ShortUInt(n) => n.to_string(),
        AMQPValue::LongInt(n) => n.to_string(),
        AMQPValue::LongUInt(n) => n.to_string(),
        AMQPValue::LongLongInt(n) => n.to_string(),
        AMQPValue::Float(n) => n.to_string(),
        AMQPValue::Double(n) => n.to_string(),
        other => format!("{other:?}"),
    }
}

/// `basic.get` (no ack) up to `max` times, until the queue answers empty: what each get returned.
pub async fn amqp_get_all(ch: &Channel, queue: &str, max: usize) -> Result<Vec<AMsg>, String> {
    let mut out = Vec::new();
    for _ in 0..max {
        match ch.basic_get(queue, BasicGetOptions { no_ack: true }).await {
            Ok(Some(m)) => out.push(AMsg {
                body: m.delivery.data.clone(),
                props: amqp_props(&m.delivery.properties),
            }),
            Ok(None) => break,
            Err(e) => return Err(format!("get {queue}: {e}")),
        }
    }
    Ok(out)
}

/// The queue's message count, by a passive declare.
pub async fn amqp_count(ch: &Channel, queue: &str) -> Result<u32, String> {
    ch.queue_declare(
        queue,
        QueueDeclareOptions {
            passive: true,
            ..Default::default()
        },
        FieldTable::default(),
    )
    .await
    .map(|q| q.message_count())
    .map_err(|e| e.to_string())
}

/// A consumer of a queue (no ack) and the bodies it has received so far.
pub struct AConsumer {
    pub consumer: lapin::Consumer,
    pub got: Vec<Vec<u8>>,
}

impl AConsumer {
    pub async fn start(ch: &Channel, queue: &str) -> Result<Self, String> {
        let consumer = ch
            .basic_consume(
                queue,
                &fresh("ddc"),
                BasicConsumeOptions {
                    no_ack: true,
                    ..Default::default()
                },
                FieldTable::default(),
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(AConsumer {
            consumer,
            got: Vec::new(),
        })
    }
    pub async fn drain(&mut self, ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < until {
            match tokio::time::timeout(Duration::from_millis(50), self.consumer.next()).await {
                Ok(Some(Ok(d))) => self.got.push(d.data.clone()),
                Ok(Some(Err(_))) | Ok(None) => tokio::time::sleep(Duration::from_millis(50)).await,
                Err(_) => {}
            }
        }
    }
}

/// Publishes `warm` to the queue (default exchange) through `node` and takes it back with `basic.get`,
/// until a get returns it, or 40 s pass; the queue is left empty. Each try is made on a connection of
/// its own: currently a `basic.get` on a queue that is not ready yet, or whose leader a busy node does
/// not answer in time, is answered with INTERNAL_ERROR, which closes the connection.
pub async fn amqp_warm(node: usize, queue: &str) -> Result<(), String> {
    amqp_warm_on(node, "", queue).await
}

/// `amqp_warm` on a virtual host.
pub async fn amqp_warm_on(node: usize, vhost: &str, queue: &str) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut last = String::new();
    loop {
        let tried = async {
            let (_conn, ch) = amqp_on(node, vhost).await?;
            amqp_publish(&ch, "", queue, b"warm", BasicProperties::default()).await?;
            tokio::time::sleep(Duration::from_millis(400)).await;
            let got = amqp_get_all(&ch, queue, 64).await?;
            Ok::<bool, String>(got.iter().any(|m| m.body == b"warm"))
        };
        match tokio::time::timeout(Duration::from_secs(15), tried).await {
            Ok(Ok(true)) => return Ok(()),
            Ok(Ok(false)) => {}
            Ok(Err(e)) => last = e,
            Err(_) => last = "a try had no answer in 15 s".to_string(),
        }
        if Instant::now() > deadline {
            return Err(format!(
                "{queue} never gave back its warm message (last error: {last:?})"
            ));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// `basic.get`s on one node, on a connection of their own, opened again after an error: currently a
/// get can be answered with INTERNAL_ERROR, which closes the connection, when a busy node does not
/// answer another in time. Six errors in one call end it, half a second apart.
pub struct AGetter {
    node: usize,
    vhost: String,
    link: Option<(Connection, Channel)>,
}

impl AGetter {
    pub fn new(node: usize) -> Self {
        AGetter::on(node, "")
    }

    /// Gets on a virtual host (`""` the default tenant's).
    pub fn on(node: usize, vhost: &str) -> Self {
        AGetter {
            node,
            vhost: vhost.to_string(),
            link: None,
        }
    }

    /// `basic.get` (no ack) up to `max` times, until the queue answers empty: what each get returned.
    pub async fn get_all(&mut self, queue: &str, max: usize) -> Result<Vec<AMsg>, String> {
        let mut out = Vec::new();
        let mut errors = 0;
        while out.len() < max {
            if self.link.is_none() {
                match amqp_on(self.node, &self.vhost).await {
                    Ok(link) => self.link = Some(link),
                    Err(e) => {
                        errors += 1;
                        if errors >= 6 {
                            return Err(format!("get {queue}: {e}"));
                        }
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        continue;
                    }
                }
            }
            let got = match &self.link {
                Some((_, ch)) => ch.basic_get(queue, BasicGetOptions { no_ack: true }).await,
                None => continue,
            };
            match got {
                Ok(Some(m)) => out.push(AMsg {
                    body: m.delivery.data.clone(),
                    props: amqp_props(&m.delivery.properties),
                }),
                Ok(None) => break,
                Err(e) => {
                    self.link = None;
                    errors += 1;
                    if errors >= 6 {
                        return Err(format!("get {queue}: {e}"));
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------------------
// MQTT (node 1 only: currently a subscriber on another node can miss a new topic's first messages)

fn mqtt_client(node: usize, client_id: &str) -> Result<paho_mqtt::Client, String> {
    let cli = paho_mqtt::Client::new(
        paho_mqtt::CreateOptionsBuilder::new()
            .server_uri(format!("tcp://127.0.0.1:{}", NODES[node].mqtt))
            .client_id(client_id)
            .finalize(),
    )
    .map_err(|e| e.to_string())?;
    Ok(cli)
}

fn mqtt_connect(cli: &paho_mqtt::Client) -> Result<(), String> {
    let opts = paho_mqtt::ConnectOptionsBuilder::new_v5()
        .user_name("admin")
        .password("robustmq")
        .clean_start(true)
        .connect_timeout(Duration::from_secs(10))
        .finalize();
    cli.connect(opts).map(|_| ()).map_err(|e| e.to_string())
}

/// Publishes one message (QoS 1) to `topic` through node 1, on a connection of its own.
pub fn mqtt_publish(topic: &str, payload: &str) -> Result<(), String> {
    let cli = mqtt_client(0, &fresh("ddp"))?;
    mqtt_connect(&cli)?;
    let r = cli
        .publish(paho_mqtt::Message::new(topic, payload, 1))
        .map_err(|e| e.to_string());
    let _ = cli.disconnect(None);
    r
}

/// One message an MQTT subscriber received: its payload and user properties.
#[derive(Clone, Debug)]
pub struct MMsg {
    pub topic: String,
    pub payload: String,
    pub user_props: Vec<(String, String)>,
    pub at: Instant,
}

/// An MQTT subscriber on node 1; its messages are collected by a thread of its own.
pub struct MqttSub {
    cli: paho_mqtt::Client,
    got: ::std::sync::Arc<::std::sync::Mutex<Vec<MMsg>>>,
}

impl MqttSub {
    pub fn start(topic: &str) -> Result<Self, String> {
        let cli = mqtt_client(0, &fresh("dds"))?;
        let rx = cli.start_consuming();
        mqtt_connect(&cli)?;
        cli.subscribe(topic, 1).map_err(|e| e.to_string())?;
        let got = ::std::sync::Arc::new(::std::sync::Mutex::new(Vec::new()));
        let sink = got.clone();
        ::std::thread::spawn(move || {
            while let Ok(m) = rx.recv() {
                let Some(m) = m else { continue };
                let props = m
                    .properties()
                    .user_iter()
                    .collect::<Vec<(String, String)>>();
                sink.lock().expect("lock").push(MMsg {
                    topic: m.topic().to_string(),
                    payload: m.payload_str().to_string(),
                    user_props: props,
                    at: Instant::now(),
                });
            }
        });
        Ok(MqttSub { cli, got })
    }
    pub fn got(&self) -> Vec<MMsg> {
        self.got.lock().expect("lock").clone()
    }
    pub fn stop(self) {
        let _ = self.cli.disconnect(None);
    }
}

// ---------------------------------------------------------------------------------------------------------
// mq9 (NATS requests on node 1)

async fn mq9_request(
    c: &async_nats::Client,
    subject: String,
    headers: Option<async_nats::HeaderMap>,
    payload: bytes::Bytes,
) -> Result<Value, String> {
    let m = match headers {
        Some(h) => {
            tokio::time::timeout(
                Duration::from_secs(15),
                c.request_with_headers(subject, h, payload),
            )
            .await
        }
        None => tokio::time::timeout(Duration::from_secs(15), c.request(subject, payload)).await,
    }
    .map_err(|_| "no reply in 15 s".to_string())?
    .map_err(|e| e.to_string())?;
    serde_json::from_slice(&m.payload)
        .map_err(|_| format!("reply not JSON: {}", String::from_utf8_lossy(&m.payload)))
}

/// Creates a mailbox: its address.
pub async fn mq9_mailbox(c: &async_nats::Client) -> Result<String, String> {
    let req = json!({"name": fresh("ddmail"), "ttl": null, "desc": null});
    let v = mq9_request(
        c,
        "$mq9.AI.MAILBOX.CREATE".to_string(),
        None,
        bytes::Bytes::from(req.to_string()),
    )
    .await?;
    match v["mail_address"].as_str() {
        Some(a) if v["error"].as_str().unwrap_or_default().is_empty() && !a.is_empty() => {
            Ok(a.to_string())
        }
        _ => Err(v.to_string()),
    }
}

/// Sends a message to a mailbox with these headers: the reply.
pub async fn mq9_send(
    c: &async_nats::Client,
    mail: &str,
    headers: &[(&str, &str)],
    payload: &str,
) -> Result<Value, String> {
    mq9_request(
        c,
        format!("$mq9.AI.MSG.SEND.{mail}"),
        Some(nats_headers(headers)),
        bytes::Bytes::from(payload.to_string()),
    )
    .await
}

/// The payloads a mailbox holds, by a query.
pub async fn mq9_payloads(c: &async_nats::Client, mail: &str) -> Result<Vec<String>, String> {
    let v = mq9_request(
        c,
        format!("$mq9.AI.MSG.QUERY.{mail}"),
        None,
        bytes::Bytes::new(),
    )
    .await?;
    if !v["error"].as_str().unwrap_or_default().is_empty() {
        return Err(v.to_string());
    }
    Ok(v["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|m| m["payload"].as_str().unwrap_or_default().to_string())
        .collect())
}

// ---------------------------------------------------------------------------------------------------------
// Stopping and starting nodes

fn is_zombie(pid: u32) -> bool {
    ::std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map(|s| {
            s.rsplit(") ")
                .next()
                .map(|r| r.starts_with('Z'))
                .unwrap_or(false)
        })
        .unwrap_or(true)
}

/// The broker process started with this configuration file.
fn node_pid(conf: &str) -> Option<u32> {
    let me = ::std::process::id();
    for entry in ::std::fs::read_dir("/proc").ok()?.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if pid == me {
            continue;
        }
        let Ok(cmdline) = ::std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        let args: Vec<String> = cmdline
            .split(|b| *b == 0)
            .map(|a| String::from_utf8_lossy(a).to_string())
            .collect();
        let is_broker = args
            .first()
            .map(|a| a.ends_with("broker-server"))
            .unwrap_or(false);
        if is_broker && args.iter().any(|a| a.ends_with(conf)) && !is_zombie(pid) {
            return Some(pid);
        }
    }
    None
}

/// Stops one node gracefully and waits until its process is gone. Returns its working directory and
/// executable, to start it again from the same configuration and data.
pub async fn stop_node(index: usize) -> (::std::path::PathBuf, ::std::path::PathBuf) {
    let conf = NODES[index].conf;
    let pid = node_pid(conf).unwrap_or_else(|| panic!("no running broker for {conf}"));
    let cwd = ::std::fs::read_link(format!("/proc/{pid}/cwd")).expect("broker working directory");
    let exe = ::std::fs::read_link(format!("/proc/{pid}/exe")).expect("broker executable");
    let status = ::std::process::Command::new("kill")
        .args(["-INT", &pid.to_string()])
        .status()
        .expect("kill");
    assert!(status.success(), "could not signal broker {pid}");
    let deadline = Instant::now() + Duration::from_secs(60);
    while ::std::path::Path::new(&format!("/proc/{pid}")).exists() && !is_zombie(pid) {
        assert!(Instant::now() < deadline, "broker {pid} did not stop");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    (cwd, exe)
}

fn spawn_node(
    index: usize,
    cwd: &::std::path::Path,
    exe: &::std::path::Path,
) -> ::std::process::Child {
    let log = ::std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(cwd.join(format!("restart-{}.log", index + 1)))
        .expect("restart log");
    let err = log.try_clone().expect("restart log");
    ::std::process::Command::new(exe)
        .args(["--conf", NODES[index].conf])
        .current_dir(cwd)
        .stdin(::std::process::Stdio::null())
        .stdout(log)
        .stderr(err)
        .spawn()
        .expect("start broker")
}

/// Starts the stopped nodes together, starts again any that ends during start-up, up to three times
/// each, and waits until the cluster serves all three.
pub async fn start_nodes(stopped: &[(usize, ::std::path::PathBuf, ::std::path::PathBuf)]) {
    let mut children: Vec<(usize, ::std::process::Child, u32)> = stopped
        .iter()
        .map(|(i, cwd, exe)| (*i, spawn_node(*i, cwd, exe), 1))
        .collect();
    let deadline = Instant::now() + Duration::from_secs(240);
    loop {
        for (k, (i, child, tries)) in children.iter_mut().enumerate() {
            if let Ok(Some(status)) = child.try_wait() {
                assert!(
                    *tries < 3,
                    "node {} ended during start-up three times, last {status}",
                    *i + 1
                );
                let (_, cwd, exe) = &stopped[k];
                *child = spawn_node(*i, cwd, exe);
                *tries += 1;
            }
        }
        if children.iter().all(|(i, _, _)| serving(&NODES[*i])) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the restarted nodes did not start serving"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    wait_cluster().await;
}

/// Stops one node, starts it again from the same configuration and data, and waits until the cluster
/// serves all three nodes.
pub async fn restart_node(index: usize) {
    let (cwd, exe) = stop_node(index).await;
    start_nodes(&[(index, cwd, exe)]).await;
}
