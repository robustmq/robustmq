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

//! Delayed delivery for NATS, Kafka and AMQP publishers (a `delay` header of whole seconds), and the
//! admin list and cancel of every waiting delayed message, against the three-node cluster of
//! `config/cluster/` that `scripts/cluster.sh` starts (`make ig-test-delay-ci`). Most cases publish with a delay of `DELAY` seconds and look
//! twice: 1.5 s before the delay ends (nothing may be seen: due times are whole seconds, so a message
//! may come up to a second early) and up to 5 s after it (the message must have come, once). The
//! comparison tests compare a delayed message with the same message published without the header, at
//! the due time, to a twin target. Some tests stop and start the brokers: `.config/nextest.toml` runs those
//! alone.

use super::rig::*;
use lapin::types::AMQPValue;
use lapin::BasicProperties;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// The times, in seconds after `t0`, at which a tap received this payload.
fn times(t: &Tap, payload: &str, t0: Instant) -> Vec<f64> {
    t.with(payload)
        .iter()
        .map(|m| m.at.saturating_duration_since(t0).as_secs_f64())
        .collect()
}

/// A message published at `t0` with a delay of `delay` seconds came once, no earlier than a second
/// before the delay ended and no later than 5 s after it.
fn check_on_time(cases: &mut Cases, label: &str, at: &[f64], delay: f64) {
    cases.check(
        &format!("{label}: nothing before {:.0} s", delay - 1.0),
        at.iter().all(|x| *x >= delay - 1.0),
        || format!("received at {at:.2?} s"),
    );
    cases.check(
        &format!("{label}: received once by {:.0} s", delay + 5.0),
        at.len() == 1 && at[0] <= delay + 5.0,
        || format!("received at {at:.2?} s"),
    );
}

/// Through node 1, an HPUB with `delay: 4` to a plain subject; to
/// a subject two wildcard subscriptions cover (`<base>.*`, `<base>.>`); to a queue group of two members;
/// from a publisher that closes its connection as soon as the server has handled the publish; and with
/// `delay: 0`. Each
/// subscription gets its message once, no earlier than 1 s before the delay ends and no later than 5 s
/// after it, and one member of the queue group alone gets it; `delay: 0` comes at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn nats_message_with_delay_header_is_delivered_after_its_delay() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let (plain, base, queue, zero, gone) = (
        fresh("ddn"),
        fresh("ddw"),
        fresh("ddq"),
        fresh("ddz"),
        fresh("ddg"),
    );
    let wild = format!("{base}.x");
    let sub = nats(0).await;
    let (q1c, q2c) = (nats(0).await, nats(0).await);
    let mut t_plain = Tap::new(
        "plain subject",
        &plain,
        sub.subscribe(plain.clone()).await.expect("subscribe"),
    );
    let mut t_star = Tap::new(
        "wildcard *",
        &format!("{base}."),
        sub.subscribe(format!("{base}.*")).await.expect("subscribe"),
    );
    let mut t_gt = Tap::new(
        "wildcard >",
        &format!("{base}."),
        sub.subscribe(format!("{base}.>")).await.expect("subscribe"),
    );
    let mut t_q1 = Tap::new(
        "queue member 1",
        &queue,
        q1c.queue_subscribe(queue.clone(), "workers".to_string())
            .await
            .expect("subscribe"),
    );
    let mut t_q2 = Tap::new(
        "queue member 2",
        &queue,
        q2c.queue_subscribe(queue.clone(), "workers".to_string())
            .await
            .expect("subscribe"),
    );
    let mut t_zero = Tap::new(
        "delay 0",
        &zero,
        sub.subscribe(zero.clone()).await.expect("subscribe"),
    );
    let mut t_gone = Tap::new(
        "publisher gone",
        &gone,
        sub.subscribe(gone.clone()).await.expect("subscribe"),
    );
    for c in [&sub, &q1c, &q2c] {
        c.flush().await.expect("flush");
    }
    let pubc = nats(0).await;
    let pubs = [
        (&pubc, plain.clone()),
        (&pubc, wild.clone()),
        (&pubc, zero.clone()),
        (&pubc, gone.clone()),
    ];
    let missing = nats_warm(
        &pubs,
        &mut [
            &mut t_plain,
            &mut t_star,
            &mut t_gt,
            &mut t_zero,
            &mut t_gone,
        ],
    )
    .await;
    cases.check("the subjects take messages", missing.is_empty(), || {
        format!("never warm: {missing:?}")
    });
    let deadline = Instant::now() + Duration::from_secs(40);
    while t_q1.got.len() + t_q2.got.len() == 0 && Instant::now() < deadline {
        let _ = pubc
            .publish(queue.clone(), bytes::Bytes::from("warm"))
            .await;
        let _ = pubc.flush().await;
        drain(&mut [&mut t_q1, &mut t_q2], 400).await;
    }
    cases.check(
        "the queue group takes messages",
        t_q1.got.len() + t_q2.got.len() > 0,
        || "never warm".to_string(),
    );

    let delay = DELAY.to_string();
    let t0 = Instant::now();
    for (subject, payload) in [(&plain, "d-plain"), (&wild, "d-wild"), (&queue, "d-queue")] {
        let r = pubc
            .publish_with_headers(
                subject.clone(),
                nats_headers(&[("delay", &delay)]),
                bytes::Bytes::from(payload),
            )
            .await;
        cases.check(&format!("{payload}: published"), r.is_ok(), || {
            format!("{r:?}")
        });
    }
    let r = pubc
        .publish_with_headers(
            zero.clone(),
            nats_headers(&[("delay", "0")]),
            bytes::Bytes::from("d-zero"),
        )
        .await;
    cases.check("d-zero: published", r.is_ok(), || format!("{r:?}"));
    pubc.flush().await.expect("flush");
    // The publisher that goes: a raw connection, closed as soon as the server has handled its HPUB. At the
    // pin a connection closed before the server has handled its publish loses it, whatever the publish;
    // the client's flush only writes the bytes out. The server handles one connection's packets in order,
    // so its PONG to the PING sent after the HPUB says the publish was handled.
    let gone_pub = {
        let gone = gone.clone();
        let delay = delay.clone();
        tokio::task::spawn_blocking(move || {
            let mut pg = NatsConn::open(0)?;
            let (lines, closed) = pg.hpub(&gone, &[("delay", delay.as_str())], b"d-gone");
            drop(pg);
            Ok::<_, String>((lines, closed))
        })
        .await
        .expect("publisher")
    };
    cases.check("d-gone: published and answered, then its publisher closed",
        matches!(&gone_pub, Ok((lines, false)) if lines.last().map(|l| l.as_str()) == Some("PONG") && !lines.iter().any(|l| l.starts_with("-ERR"))),
        || format!("{gone_pub:?}"));

    let d = DELAY as f64;
    {
        let mut taps = [
            &mut t_plain,
            &mut t_star,
            &mut t_gt,
            &mut t_q1,
            &mut t_q2,
            &mut t_zero,
            &mut t_gone,
        ];
        drain_until(&mut taps, d + 5.0, |t| {
            !t[0].with("d-plain").is_empty()
                && !t[1].with("d-wild").is_empty()
                && !t[2].with("d-wild").is_empty()
                && t[3].with("d-queue").len() + t[4].with("d-queue").len() > 0
                && !t[6].with("d-gone").is_empty()
        })
        .await;
        drain(&mut taps, 1500).await;
    }
    check_on_time(
        &mut cases,
        "plain subject",
        &times(&t_plain, "d-plain", t0),
        d,
    );
    check_on_time(
        &mut cases,
        "wildcard * subscription",
        &times(&t_star, "d-wild", t0),
        d,
    );
    check_on_time(
        &mut cases,
        "wildcard > subscription",
        &times(&t_gt, "d-wild", t0),
        d,
    );
    let mut q: Vec<f64> = times(&t_q1, "d-queue", t0);
    q.extend(times(&t_q2, "d-queue", t0));
    check_on_time(&mut cases, "queue group, both members together", &q, d);
    check_on_time(
        &mut cases,
        "publisher gone right after its publish",
        &times(&t_gone, "d-gone", t0),
        d,
    );
    let z = times(&t_zero, "d-zero", t0);
    cases.check(
        "delay 0: received once, at once",
        z.len() == 1 && z[0] <= 2.5,
        || format!("received at {z:.2?} s"),
    );
    cancel_targets(&[plain, base, queue, zero, gone]).await;
    cases.end("nats_message_with_delay_header_is_delivered_after_its_delay");
}

/// A delayed message goes to the subscriptions that exist when it is delivered, as if
/// it were published then. On one subject: a subscriber there throughout; a raw connection that
/// unsubscribes during the delay (it must be sent nothing); a subscriber that subscribes during the
/// delay. A message published without the header during the delay reaches the first subscriber at once
/// (within 2.5 s, as `delay: 0` above), ahead of the delayed one.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn nats_delayed_message_goes_to_the_subscribers_present_at_delivery() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let s = fresh("dds");
    let sub = nats(0).await;
    let mut a = Tap::new(
        "subscribed throughout",
        &s,
        sub.subscribe(s.clone()).await.expect("subscribe"),
    );
    sub.flush().await.expect("flush");
    let pubc = nats(0).await;
    let missing = nats_warm(&[(&pubc, s.clone())], &mut [&mut a]).await;
    cases.check("the subject takes messages", missing.is_empty(), || {
        format!("never warm: {missing:?}")
    });
    let mut raw = NatsConn::open(0).expect("raw NATS connection");
    let (lines, closed) = raw.send(format!("SUB {s} 77\r\n").as_bytes());
    cases.check(
        "raw subscription made",
        !closed && !lines.iter().any(|l| l.starts_with("-ERR")),
        || format!("{lines:?}"),
    );
    tokio::time::sleep(Duration::from_millis(800)).await;

    let t0 = Instant::now();
    let r = pubc
        .publish_with_headers(
            s.clone(),
            nats_headers(&[("delay", &DELAY.to_string())]),
            bytes::Bytes::from("d-late"),
        )
        .await;
    cases.check("delayed message published", r.is_ok(), || format!("{r:?}"));
    pubc.flush().await.expect("flush");
    until(t0, 1.0).await;
    let t_during = Instant::now();
    pubc.publish(s.clone(), bytes::Bytes::from("u-during"))
        .await
        .expect("publish");
    pubc.flush().await.expect("flush");
    until(t0, 1.5).await;
    let (before_unsub, _) = raw.send(b"UNSUB 77\r\n");
    let joiner = nats(0).await;
    let mut c = Tap::new(
        "subscribed during the delay",
        &s,
        joiner.subscribe(s.clone()).await.expect("subscribe"),
    );
    joiner.flush().await.expect("flush");
    let d = DELAY as f64;
    {
        let mut taps = [&mut a, &mut c];
        drain_until(&mut taps, d + 5.0 - t0.elapsed().as_secs_f64(), |t| {
            !t[0].with("d-late").is_empty() && !t[1].with("d-late").is_empty()
        })
        .await;
        drain(&mut taps, 1500).await;
    }
    let (after_unsub, _) = raw.send(b"");
    check_on_time(
        &mut cases,
        "subscriber present throughout",
        &times(&a, "d-late", t0),
        d,
    );
    check_on_time(
        &mut cases,
        "subscriber that joined during the delay",
        &times(&c, "d-late", t0),
        d,
    );
    let sent_to_gone: Vec<&String> = before_unsub
        .iter()
        .chain(after_unsub.iter())
        .filter(|l| l.as_str() == "d-late")
        .collect();
    cases.check(
        "a subscription ended during the delay is sent nothing",
        sent_to_gone.is_empty(),
        || format!("its connection received {before_unsub:?} then {after_unsub:?}"),
    );
    let u = a.with("u-during");
    let u_at = u
        .first()
        .map(|m| m.at.saturating_duration_since(t_during).as_secs_f64());
    let d_at = a.with("d-late").first().map(|m| m.at);
    cases.check(
        "a message without the header during the delay comes at once",
        u.len() == 1 && u_at.is_some_and(|x| x <= 2.5),
        || format!("received {} times, {u_at:?} s after its publish", u.len()),
    );
    cases.check(
        "it comes ahead of the delayed message",
        u.first().map(|m| m.at) < d_at || d_at.is_none(),
        || "the delayed message came first".to_string(),
    );
    cancel_targets(&[s]).await;
    cases.end("nats_delayed_message_goes_to_the_subscribers_present_at_delivery");
}

/// An HPUB whose `delay` is not a whole number of seconds (`abc`,
/// empty, `5.5`, `5s`, `-5`) is answered with `-ERR` (whatever its text; the connection may stay or close), and
/// leaves nothing behind: no subscriber receives it, and the admin list shows nothing for its subject.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn nats_invalid_delay_is_refused_with_an_error() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let values = ["abc", "", "5.5", "5s", "-5"];
    let subjects: Vec<String> = values.iter().map(|_| fresh("ddbad")).collect();
    let sub = nats(0).await;
    let mut taps: Vec<Tap> = Vec::new();
    for (v, s) in values.iter().zip(&subjects) {
        taps.push(Tap::new(
            &format!("delay {v:?}"),
            s,
            sub.subscribe(s.clone()).await.expect("subscribe"),
        ));
    }
    sub.flush().await.expect("flush");
    let pubc = nats(0).await;
    let pubs: Vec<(&async_nats::Client, String)> =
        subjects.iter().map(|s| (&pubc, s.clone())).collect();
    {
        let mut refs: Vec<&mut Tap> = taps.iter_mut().collect();
        let missing = nats_warm(&pubs, &mut refs).await;
        cases.check("the subjects take messages", missing.is_empty(), || {
            format!("never warm: {missing:?}")
        });
    }
    let mut conn = NatsConn::open(0).expect("raw NATS connection");
    for (i, (v, s)) in values.iter().zip(&subjects).enumerate() {
        let (lines, closed) = conn.hpub(s, &[("delay", *v)], format!("bad-{i}").as_bytes());
        cases.check(
            &format!("delay {v:?}: answered -ERR"),
            lines.iter().any(|l| l.starts_with("-ERR")),
            || format!("answered {lines:?}, closed {closed}"),
        );
        if closed {
            conn = NatsConn::open(0).expect("raw NATS connection");
        }
    }
    {
        let mut refs: Vec<&mut Tap> = taps.iter_mut().collect();
        drain(&mut refs, (DELAY + 3) * 1000).await;
    }
    for (i, (v, t)) in values.iter().zip(&taps).enumerate() {
        let got = t.with(&format!("bad-{i}")).len();
        cases.check(&format!("delay {v:?}: nothing delivered"), got == 0, || {
            format!("delivered {got} times")
        });
    }
    match delay_list_all(0).await {
        Ok(rows) => {
            for (v, s) in values.iter().zip(&subjects) {
                let e = entries_for(&rows, s);
                cases.check(
                    &format!("delay {v:?}: nothing listed"),
                    e.is_empty(),
                    || format!("{e:?}"),
                );
            }
        }
        Err(e) => cases.check("the admin list answers", false, || e),
    }
    cancel_targets(&subjects).await;
    cases.end("nats_invalid_delay_is_refused_with_an_error");
}

/// A `delay` past MQTT's limit (42949671) or past any integer type, and a
/// message with two `delay` headers. The first two are not delivered within the test (a refusal is as
/// good); the third is delivered at most once; the broker serves other messages and every node answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn nats_unusual_delay_values_harm_nothing() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let (big, huge, two, after) = (
        fresh("ddbig"),
        fresh("ddhuge"),
        fresh("ddtwo"),
        fresh("ddafter"),
    );
    let sub = nats(0).await;
    let mut t_big = Tap::new(
        "delay 42949671",
        &big,
        sub.subscribe(big.clone()).await.expect("subscribe"),
    );
    let mut t_huge = Tap::new(
        "delay past u64",
        &huge,
        sub.subscribe(huge.clone()).await.expect("subscribe"),
    );
    let mut t_two = Tap::new(
        "two delay headers",
        &two,
        sub.subscribe(two.clone()).await.expect("subscribe"),
    );
    sub.flush().await.expect("flush");
    let pubc = nats(0).await;
    let missing = nats_warm(
        &[
            (&pubc, big.clone()),
            (&pubc, huge.clone()),
            (&pubc, two.clone()),
        ],
        &mut [&mut t_big, &mut t_huge, &mut t_two],
    )
    .await;
    cases.check("the subjects take messages", missing.is_empty(), || {
        format!("never warm: {missing:?}")
    });
    for (s, h, payload) in [
        (&big, vec![("delay", "42949671")], "x-big"),
        (&huge, vec![("delay", "99999999999999999999999")], "x-huge"),
        (&two, vec![("delay", "3"), ("delay", "6")], "x-two"),
    ] {
        let c = nats(0).await;
        let _ = c
            .publish_with_headers(s.clone(), nats_headers(&h), bytes::Bytes::from(payload))
            .await;
        let _ = c.flush().await;
    }
    {
        let mut taps = [&mut t_big, &mut t_huge, &mut t_two];
        drain(&mut taps, 12_000).await;
    }
    cases.check(
        "delay 42949671: not delivered",
        t_big.with("x-big").is_empty(),
        || format!("{:?}", t_big.with("x-big").len()),
    );
    cases.check(
        "delay past u64: not delivered",
        t_huge.with("x-huge").is_empty(),
        || format!("{:?}", t_huge.with("x-huge").len()),
    );
    cases.check(
        "two delay headers: delivered at most once",
        t_two.with("x-two").len() <= 1,
        || format!("{} times", t_two.with("x-two").len()),
    );
    let mut t_after = Tap::new(
        "a later subject",
        &after,
        sub.subscribe(after.clone()).await.expect("subscribe"),
    );
    sub.flush().await.expect("flush");
    let missing = nats_warm(&[(&pubc, after.clone())], &mut [&mut t_after]).await;
    cases.check(
        "the broker still delivers other messages",
        missing.is_empty(),
        || "a new subject never took a message".to_string(),
    );
    for n in 0..3 {
        let v = admin(n, "GET", "/info", None, &[]).await;
        cases.check(&format!("node {} answers", n + 1), v["code"] == 0, || {
            v.to_string()
        });
    }
    cancel_targets(&[big, huge, two]).await;
    cases.end("nats_unusual_delay_values_harm_nothing");
}

/// When a watched record was first read, in seconds after `t0e` (seconds since the epoch), for each record
/// of this value.
fn seen_at(w: &[(Rec, f64)], value: &str, t0e: f64) -> Vec<f64> {
    watched(w, value).iter().map(|(_, at)| at - t0e).collect()
}

/// One Produce request (acks all) of three records to
/// partition 2 of a topic of three: delayed 4 s, without the header, delayed 8 s; around it, records
/// without the header written before, during and after the delays. The request is answered at once
/// without error; the undelayed record is read at once; each delayed record once, on partition 2, no
/// earlier than a second before its delay ends and no later than 5 s after it, at an offset after every
/// record written before it came, with the time it came as its timestamp (in the unit undelayed records
/// carry). During the delay the high watermark counts only the records that can be read.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn kafka_record_with_delay_header_is_delivered_after_its_delay() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let topic = fresh("ddk");
    if let Err(e) = make_topic(0, &topic, "EngineRocksDB", "Kafka", 3).await {
        cases.check("topic made", false, || e);
        return cases.end("kafka_record_with_delay_header_is_delivered_after_its_delay");
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let held = kafka_ready(0, &topic, &[2]).await;
    cases.check("partition 2 takes records", held.is_ok(), || {
        format!("{held:?}")
    });
    let long = DELAY + 4;
    let d = DELAY as f64;
    let watch = kafka_watch(0, topic.clone(), vec![0, 1, 2], d + 4.0 + 5.0 + 4.0);
    tokio::time::sleep(Duration::from_millis(500)).await;

    let t0 = Instant::now();
    let t0e = epoch();
    let w1 = produce(0, &topic, 2, &[Out::value("w1")], "all").await;
    cases.check("w1 written", w1.is_ok(), || format!("{w1:?}"));
    let batch = [
        Out::delayed("d1", &DELAY.to_string()),
        Out::value("u-mid"),
        Out::delayed("d2", &long.to_string()),
    ];
    let (t, b) = (topic.clone(), batch.to_vec());
    let sent = Instant::now();
    let answer = tokio::task::spawn_blocking(move || raw_produce(0, &t, 2, &b))
        .await
        .expect("produce");
    let took = sent.elapsed().as_secs_f64();
    cases.check(
        "the three-record request is answered without error",
        matches!(answer, Ok((0, _))),
        || format!("{answer:?}"),
    );
    cases.check("it is answered at once", took < 3.0, || {
        format!("after {took:.2} s")
    });
    until(t0, 1.0).await;
    let w2 = produce(0, &topic, 2, &[Out::value("w2")], "all").await;
    cases.check("w2 written during the delay", w2.is_ok(), || {
        format!("{w2:?}")
    });
    until(t0, 2.0).await;
    let t = topic.clone();
    let high_during = tokio::task::spawn_blocking(move || watermarks(0, &t, 2))
        .await
        .expect("watermarks");
    until(t0, long as f64 + 5.5).await;
    let w3 = produce(0, &topic, 2, &[Out::value("w3")], "all").await;
    cases.check("w3 written after the delays", w3.is_ok(), || {
        format!("{w3:?}")
    });
    let w = watch.await.expect("watch");

    // What could be read at 2 s: every record of partition 2 but the two delayed ones and w3.
    let visible_then = w
        .iter()
        .filter(|(r, _)| {
            r.partition == 2
                && !matches!(r.value.as_deref(), Some(b"d1") | Some(b"d2") | Some(b"w3"))
        })
        .count() as i64;
    match high_during {
        Ok((_, high)) => cases.check(
            "during the delay the high watermark counts only what can be read",
            high == visible_then,
            || format!("high watermark {high}, {visible_then} records read by then"),
        ),
        Err(e) => cases.check("watermarks answered", false, || e),
    }
    let u = seen_at(&w, "u-mid", t0e);
    cases.check(
        "the undelayed record of the request is read at once",
        u.len() == 1 && u[0] <= 2.5,
        || format!("read at {u:.2?} s"),
    );
    for (value, delay) in [("d1", d), ("d2", long as f64)] {
        let at = seen_at(&w, value, t0e);
        cases.check(
            &format!("{value}: nothing before {:.0} s", delay - 1.0),
            at.iter().all(|x| *x >= delay - 1.0),
            || format!("read at {at:.2?} s"),
        );
        cases.check(
            &format!("{value}: read once by {:.0} s", delay + 5.0),
            at.len() == 1 && at[0] <= delay + 5.0,
            || format!("read at {at:.2?} s"),
        );
        let recs = watched(&w, value);
        cases.check(
            &format!("{value}: on partition 2"),
            recs.iter().all(|(r, _)| r.partition == 2),
            || {
                format!(
                    "{:?}",
                    recs.iter().map(|(r, _)| r.partition).collect::<Vec<_>>()
                )
            },
        );
    }
    let offset = |v: &str| watched(&w, v).first().map(|(r, _)| r.offset);
    cases.check(
        "d1 comes after the record written during its delay",
        offset("d1") > offset("w2") && offset("w2").is_some(),
        || format!("d1 at {:?}, w2 at {:?}", offset("d1"), offset("w2")),
    );
    cases.check(
        "d2 comes after d1",
        offset("d2") > offset("d1") && offset("d1").is_some(),
        || format!("d1 at {:?}, d2 at {:?}", offset("d1"), offset("d2")),
    );
    cases.check(
        "a record written after the delays comes after d2",
        offset("w3") > offset("d2") && offset("d2").is_some(),
        || format!("d2 at {:?}, w3 at {:?}", offset("d2"), offset("w3")),
    );
    // The timestamp is the time the record came, in the unit of the undelayed record w2's.
    let ts = |v: &str| watched(&w, v).first().and_then(|(r, _)| r.timestamp);
    if let (Some(w2ts), Some(d1ts)) = (ts("w2"), ts("d1")) {
        let scale = if w2ts > 100_000_000_000 { 1000.0 } else { 1.0 };
        let d1s = d1ts as f64 / scale;
        cases.check(
            "d1's timestamp is when it came, in the unit of undelayed records",
            d1s >= t0e.floor() + d - 1.0 && d1s <= t0e + d + 6.0,
            || format!("d1 {d1ts}, w2 {w2ts}, published at {t0e:.3} s"),
        );
    } else {
        cases.check("d1 and w2 have timestamps", false, || {
            format!("d1 {:?}, w2 {:?}", ts("d1"), ts("w2"))
        });
    }
    cancel_targets(&[topic]).await;
    cases.end("kafka_record_with_delay_header_is_delivered_after_its_delay");
}

/// An idempotent producer (acks all) writes a record, a delayed record, and two more, one
/// after the other. Every write is accepted, the two after the delayed one too (its sequence number is
/// not lost or skipped), and the delayed record comes after them, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn kafka_idempotent_producer_continues_after_a_delayed_record() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let topic = fresh("ddidem");
    if let Err(e) = make_topic(0, &topic, "EngineRocksDB", "Kafka", 1).await {
        cases.check("topic made", false, || e);
        return cases.end("kafka_idempotent_producer_continues_after_a_delayed_record");
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let held = kafka_ready(0, &topic, &[0]).await;
    cases.check("the topic takes records", held.is_ok(), || {
        format!("{held:?}")
    });
    let d = DELAY as f64;
    let watch = kafka_watch(0, topic.clone(), vec![0], d + 9.0);
    let producer: rdkafka::producer::FutureProducer = kafka_config(0)
        .set("enable.idempotence", "true")
        .set("acks", "all")
        .set("message.timeout.ms", "20000")
        .set("linger.ms", "0")
        .create()
        .expect("producer");
    let t0e = epoch();
    for (value, delayed) in [("r1", false), ("r2", true), ("r3", false), ("r4", false)] {
        let hs = if delayed {
            rdkafka::message::OwnedHeaders::new().insert(rdkafka::message::Header {
                key: "delay",
                value: Some(DELAY.to_string().as_str()),
            })
        } else {
            rdkafka::message::OwnedHeaders::new()
        };
        let r = producer
            .send(
                rdkafka::producer::FutureRecord::<(), str>::to(&topic)
                    .partition(0)
                    .payload(value)
                    .headers(hs),
                Duration::from_secs(20),
            )
            .await;
        cases.check(&format!("{value} accepted"), r.is_ok(), || {
            format!("{:?}", r.as_ref().err().map(|(e, _)| e.to_string()))
        });
    }
    let w = watch.await.expect("watch");
    let order: Vec<String> = w
        .iter()
        .filter_map(|(r, _)| {
            r.value
                .as_ref()
                .map(|v| String::from_utf8_lossy(v).to_string())
        })
        .filter(|v| v != "warm")
        .collect();
    cases.eq(
        "the records in partition order",
        &vec![
            "r1".to_string(),
            "r3".to_string(),
            "r4".to_string(),
            "r2".to_string(),
        ],
        &order,
    );
    let at = seen_at(&w, "r2", t0e);
    cases.check(
        "r2: nothing before 3 s",
        at.iter().all(|x| *x >= d - 1.0),
        || format!("read at {at:.2?} s"),
    );
    cancel_targets(&[topic]).await;
    cases.end("kafka_idempotent_producer_continues_after_a_delayed_record");
}

/// A Produce request whose record has a `delay` that is not a whole
/// number of seconds (`abc`, empty, `5.5`, `5s`, `-5`) is answered for the partition with INVALID_RECORD (87) or
/// CORRUPT_MESSAGE (2), the two codes of Kafka's protocol for a record the broker will not take, and
/// so is a request of three records of which one has `delay: abc` (the batch is refused whole).
/// UNKNOWN_SERVER_ERROR and the other codes say something else (the broker failed, or try again).
/// Nothing is appended: the partition holds only what it held before, and the admin list shows
/// nothing for the topic.
/// Robustness: a delay past MQTT's limit, one past u64 and two `delay` headers on one record are each
/// answered, and the topic then takes and gives an ordinary record.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn kafka_invalid_delay_is_refused_with_an_error() {
    const INVALID_RECORD: i16 = 87;
    const CORRUPT_MESSAGE: i16 = 2;
    wait_cluster().await;
    let mut cases = Cases::default();
    let topic = fresh("ddkbad");
    if let Err(e) = make_topic(0, &topic, "EngineRocksDB", "Kafka", 1).await {
        cases.check("topic made", false, || e);
        return cases.end("kafka_invalid_delay_is_refused_with_an_error");
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let held = kafka_ready(0, &topic, &[0]).await;
    cases.check("the topic takes records", held.is_ok(), || {
        format!("{held:?}")
    });
    let mut requests: Vec<(String, Vec<Out>)> = ["abc", "", "5.5", "5s", "-5"]
        .iter()
        .enumerate()
        .map(|(i, v)| {
            (
                format!("delay {v:?}"),
                vec![Out::delayed(&format!("bad-{i}"), v)],
            )
        })
        .collect();
    requests.push((
        "one bad record of three".to_string(),
        vec![
            Out::value("ok-1"),
            Out::delayed("bad-b", "abc"),
            Out::delayed("ok-3", &DELAY.to_string()),
        ],
    ));
    for (name, records) in requests {
        let t = topic.clone();
        let answer = tokio::task::spawn_blocking(move || raw_produce(0, &t, 0, &records))
            .await
            .expect("produce");
        cases.check(
            &format!("{name}: refused with INVALID_RECORD or CORRUPT_MESSAGE"),
            matches!(answer, Ok((code, _)) if code == INVALID_RECORD || code == CORRUPT_MESSAGE),
            || format!("{answer:?}"),
        );
    }
    // Robustness, on a topic of its own: a delay past MQTT's limit, one past u64 and two delay
    // headers. Each request answers, and the topic then takes and gives an ordinary record.
    let odd = fresh("ddkodd");
    let r = make_topic(0, &odd, "EngineRocksDB", "Kafka", 1).await;
    cases.check("a topic for the odd delays made", r.is_ok(), || {
        format!("{r:?}")
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    let r = kafka_ready(0, &odd, &[0]).await;
    cases.check("it takes records", r.is_ok(), || format!("{r:?}"));
    let two = Out {
        key: None,
        headers: vec![
            ("delay".to_string(), Some(b"4".to_vec())),
            ("delay".to_string(), Some(b"8".to_vec())),
        ],
        value: b"two".to_vec(),
    };
    for (name, rec) in [
        ("delay 42949671", Out::delayed("huge", "42949671")),
        (
            "delay past u64",
            Out::delayed("past", "99999999999999999999999"),
        ),
        ("two delay headers", two),
    ] {
        let t = odd.clone();
        let answer = tokio::task::spawn_blocking(move || raw_produce(0, &t, 0, &[rec]))
            .await
            .expect("produce");
        cases.check(
            &format!("{name}: the produce answers"),
            answer.is_ok(),
            || format!("{answer:?}"),
        );
    }
    tokio::time::sleep(Duration::from_secs(DELAY + 3)).await;
    let r = produce(0, &odd, 0, &[Out::value("after-odd")], "all").await;
    let t = odd.clone();
    let recs = tokio::task::spawn_blocking(move || kafka_records(0, &t, &[0], 1000, 4))
        .await
        .expect("read");
    let after = recs
        .iter()
        .filter(|x| x.value.as_deref() == Some(b"after-odd"))
        .count();
    cases.check(
        "after the odd delays the topic takes and gives a record",
        r.is_ok() && after == 1,
        || format!("{r:?}, read {after} times"),
    );
    let t = topic.clone();
    let recs = tokio::task::spawn_blocking(move || kafka_records(0, &t, &[0], 1000, 4))
        .await
        .expect("read");
    let others: Vec<String> = recs
        .iter()
        .filter_map(|r| {
            r.value
                .as_ref()
                .map(|v| String::from_utf8_lossy(v).to_string())
        })
        .filter(|v| v != "warm")
        .collect();
    cases.check("nothing was appended", others.is_empty(), || {
        format!("the partition holds {others:?}")
    });
    match delay_list_all(0).await {
        Ok(rows) => {
            let e = entries_for(&rows, &topic);
            cases.check("nothing is listed for the topic", e.is_empty(), || {
                format!("{e:?}")
            });
        }
        Err(e) => cases.check("the admin list answers", false, || e),
    }
    cancel_targets(&[topic, odd]).await;
    cases.end("kafka_invalid_delay_is_refused_with_an_error");
}

/// Asks each queue with `basic.get` every 300 ms until it gives a message or `secs` after `t0` pass:
/// when (seconds after `t0`) each first gave one, or `None`.
async fn first_gets(
    ch: &lapin::Channel,
    queues: &[String],
    t0: Instant,
    secs: f64,
) -> Vec<Option<f64>> {
    let mut at: Vec<Option<f64>> = vec![None; queues.len()];
    while at.iter().any(|a| a.is_none()) && t0.elapsed().as_secs_f64() < secs {
        for (i, q) in queues.iter().enumerate() {
            if at[i].is_none() {
                if let Ok(got) = amqp_get_all(ch, q, 1).await {
                    if !got.is_empty() {
                        at[i] = Some(t0.elapsed().as_secs_f64());
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    at
}

/// Through node 1, messages with `delay` 4 in the header table
/// as a long string `"4"` and as an integer 4 of each width AMQP's field tables carry (short-short, short and
/// long, signed and unsigned, and long-long), on the default exchange; through a fanout exchange bound to two
/// queues; and to a queue with a consumer. 2.5 s after the publish no queue gives the message to `basic.get`,
/// the queue's message count is what it was before and the consumer has nothing; then each queue gives it
/// once (a later get finds the queue empty), no earlier than 1 s before the delay ends and no later than 5 s
/// after it, and the consumer receives it once.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn amqp_message_with_delay_header_is_delivered_after_its_delay() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let (_conn, ch) = amqp(0).await.expect("AMQP");
    let names = [
        "long string \"4\"",
        "long int 4",
        "long-long int 4",
        "short-short int 4",
        "short-short unsigned int 4",
        "short int 4",
        "short unsigned int 4",
        "long unsigned int 4",
        "fanout, first queue",
        "fanout, second queue",
        "consumed",
    ];
    let delays = [
        long_string(&DELAY.to_string()),
        AMQPValue::LongInt(DELAY as i32),
        AMQPValue::LongLongInt(DELAY as i64),
        AMQPValue::ShortShortInt(DELAY as i8),
        AMQPValue::ShortShortUInt(DELAY as u8),
        AMQPValue::ShortInt(DELAY as i16),
        AMQPValue::ShortUInt(DELAY as u16),
        AMQPValue::LongUInt(DELAY as u32),
    ];
    // Queues 0 to k-1 take one delay type each on the default exchange; k and k+1 the fanout; k+2 the consumer.
    let k = delays.len();
    let queues: Vec<String> = names.iter().map(|_| fresh("ddaq")).collect();
    let fx = fresh("ddfx");
    for q in &queues {
        let r = amqp_queue(&ch, 0, q, "EngineRocksDB").await;
        cases.check(&format!("queue {q} made"), r.is_ok(), || format!("{r:?}"));
    }
    let r = amqp_exchange(&ch, &fx, lapin::ExchangeKind::Fanout).await;
    cases.check("fanout exchange made", r.is_ok(), || format!("{r:?}"));
    for q in &queues[k..k + 2] {
        let r = amqp_bind(&ch, q, &fx, "", lapin::types::FieldTable::default()).await;
        cases.check(&format!("{q} bound"), r.is_ok(), || format!("{r:?}"));
    }
    for q in &queues {
        let r = amqp_warm(0, q).await;
        cases.check(&format!("{q} takes messages"), r.is_ok(), || {
            format!("{r:?}")
        });
    }
    let (_cconn, cch) = amqp(0).await.expect("AMQP");
    let mut consumer = AConsumer::start(&cch, &queues[k + 2])
        .await
        .expect("consume");
    consumer.drain(500).await;
    consumer.got.clear();

    let props =
        |v: &AMQPValue| BasicProperties::default().with_headers(table(&[("delay", v.clone())]));
    // The broker counts every message a queue has held (the warm ones too): compared with the count before.
    let count_before = amqp_count(&ch, &queues[0]).await;
    let t0 = Instant::now();
    for (i, v) in delays.iter().enumerate() {
        let r = amqp_publish(&ch, "", &queues[i], format!("m{i}").as_bytes(), props(v)).await;
        cases.check(&format!("{}: published", names[i]), r.is_ok(), || {
            format!("{r:?}")
        });
    }
    let r = amqp_publish(&ch, &fx, "", b"m-fanout", props(&delays[0])).await;
    cases.check("fanout: published", r.is_ok(), || format!("{r:?}"));
    let r = amqp_publish(&ch, "", &queues[k + 2], b"m-consumed", props(&delays[0])).await;
    cases.check("consumed: published", r.is_ok(), || format!("{r:?}"));

    let d = DELAY as f64;
    until(t0, d - 1.5).await;
    let count = amqp_count(&ch, &queues[0]).await;
    cases.check(
        "2.5 s in, the queue's message count does not count it",
        count.is_ok() && count == count_before,
        || format!("{count:?}, before the publish {count_before:?}"),
    );
    for (i, q) in queues[..k + 2].iter().enumerate() {
        let got = amqp_get_all(&ch, q, 1).await;
        cases.check(
            &format!("{}: basic.get gives nothing 2.5 s in", names[i]),
            got.as_ref().is_ok_and(|g| g.is_empty()),
            || format!("{got:?}"),
        );
    }
    consumer.drain(10).await;
    cases.check(
        "consumed: nothing 2.5 s in",
        consumer.got.is_empty(),
        || format!("{} messages", consumer.got.len()),
    );
    let at = first_gets(&ch, &queues[..k + 2], t0, d + 5.0).await;
    for (i, a) in at.iter().enumerate() {
        cases.check(
            &format!("{}: basic.get gives it by {:.0} s", names[i], d + 5.0),
            a.is_some_and(|x| x >= d - 1.0),
            || format!("first given at {a:?} s"),
        );
    }
    consumer
        .drain(((d + 5.0 - t0.elapsed().as_secs_f64()).max(0.0) * 1000.0) as u64 + 1500)
        .await;
    cases.check(
        "consumed: received once by 9 s",
        consumer.got.len() == 1,
        || format!("{} messages", consumer.got.len()),
    );
    for (i, q) in queues[..k + 2].iter().enumerate() {
        let more = amqp_get_all(&ch, q, 3).await;
        cases.check(
            &format!("{}: given once (the queue is then empty)", names[i]),
            more.as_ref().is_ok_and(|g| g.is_empty()),
            || format!("{more:?}"),
        );
    }
    cancel_targets(&queues).await;
    cases.end("amqp_message_with_delay_header_is_delivered_after_its_delay");
}

/// Asks each queue with `basic.get` through `getter` every 300 ms until it gives a message or `secs` after
/// `t0` pass: when (seconds after `t0`) each first gave one, and its body.
async fn first_gets_through(
    getter: &mut AGetter,
    queues: &[String],
    t0: Instant,
    secs: f64,
) -> Vec<Option<(f64, Vec<u8>)>> {
    let mut at: Vec<Option<(f64, Vec<u8>)>> = vec![None; queues.len()];
    while at.iter().any(|a| a.is_none()) && t0.elapsed().as_secs_f64() < secs {
        for (i, q) in queues.iter().enumerate() {
            if at[i].is_none() {
                if let Ok(got) = getter.get_all(q, 1).await {
                    if let Some(m) = got.first() {
                        at[i] = Some((t0.elapsed().as_secs_f64(), m.body.clone()));
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    at
}

/// On a virtual host other than the default. In this repository
/// AMQP's virtual host is the tenant (an empty one the default tenant), and NATS and Kafka publish in the
/// default tenant only, so a vhost is the one way a delayed message has another tenant. A new tenant gets
/// five queues, and the default tenant five of the same names. Through node 1 on the new vhost, messages
/// with `delay` 8: on the default exchange; through a fanout exchange of that vhost bound to two queues;
/// to a queue with a consumer; and to a queue whose message is then cancelled through node 2. The list
/// gives the default exchange's, the consumed and the cancelled message each with the new tenant. 6.5 s in,
/// no queue of either tenant gives anything; then each of the new tenant's queues gives its message once to
/// `basic.get` through node 2, the consumer receives its message once, the cancelled message never comes,
/// the default tenant's queues stay empty, and the list no longer gives any of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn amqp_delayed_message_on_another_vhost_stays_in_its_tenant() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let vhost = make_tenant().await.expect("a tenant of its own");
    let names = [
        "default exchange",
        "fanout, first queue",
        "fanout, second queue",
        "consumed",
        "cancelled",
    ];
    let queues: Vec<String> = names.iter().map(|_| fresh("ddvq")).collect();
    let fx = fresh("ddvx");
    let (_conn, ch) = amqp_on(0, &vhost).await.expect("AMQP on the new vhost");
    let (_dconn, dch) = amqp(0).await.expect("AMQP");
    for q in &queues {
        let r = amqp_queue_on(&ch, 0, &vhost, q, "EngineRocksDB").await;
        cases.check(&format!("{q} made in tenant {vhost}"), r.is_ok(), || {
            format!("{r:?}")
        });
        let r = amqp_queue(&dch, 0, q, "EngineRocksDB").await;
        cases.check(
            &format!("{q} made in the default tenant"),
            r.is_ok(),
            || format!("{r:?}"),
        );
    }
    let r = amqp_exchange(&ch, &fx, lapin::ExchangeKind::Fanout).await;
    cases.check("fanout exchange made on the new vhost", r.is_ok(), || {
        format!("{r:?}")
    });
    for q in &queues[1..3] {
        let r = amqp_bind(&ch, q, &fx, "", lapin::types::FieldTable::default()).await;
        cases.check(&format!("{q} bound"), r.is_ok(), || format!("{r:?}"));
    }
    for q in &queues {
        let r = amqp_warm_on(0, &vhost, q).await;
        cases.check(
            &format!("{q} in tenant {vhost} takes messages"),
            r.is_ok(),
            || format!("{r:?}"),
        );
        let r = amqp_warm(0, q).await;
        cases.check(
            &format!("{q} in the default tenant takes messages"),
            r.is_ok(),
            || format!("{r:?}"),
        );
    }
    let (_cconn, cch) = amqp_on(0, &vhost).await.expect("AMQP on the new vhost");
    let mut consumer = AConsumer::start(&cch, &queues[3]).await.expect("consume");
    consumer.drain(500).await;
    consumer.got.clear();

    let secs = 8u64;
    let d = secs as f64;
    let props = BasicProperties::default()
        .with_headers(table(&[("delay", long_string(&secs.to_string()))]));
    let t0e = epoch();
    let t0 = Instant::now();
    for (exchange, key, body) in [
        ("", queues[0].as_str(), "v-default"),
        (fx.as_str(), "", "v-fanout"),
        ("", queues[3].as_str(), "v-consumed"),
        ("", queues[4].as_str(), "v-cancelled"),
    ] {
        let r = amqp_publish(&ch, exchange, key, body.as_bytes(), props.clone()).await;
        cases.check(&format!("{body}: published"), r.is_ok(), || {
            format!("{r:?}")
        });
    }

    let listed = [queues[0].clone(), queues[3].clone(), queues[4].clone()];
    let entries = listed_once(0, &listed, 5).await;
    cases.check("the three listed once each", entries.is_ok(), || {
        entries.clone().err().unwrap_or_default()
    });
    if let Ok(entries) = &entries {
        for (i, (q, e)) in listed.iter().zip(entries).enumerate() {
            let m = entry_matches_in(e, "AMQP", &vhost, q, t0e + d);
            cases.check(
                &format!(
                    "{}: listed with tenant {vhost}",
                    ["default exchange", "consumed", "cancelled"][i]
                ),
                m.is_ok(),
                || m.clone().err().unwrap_or_default(),
            );
        }
        let (status, v) = cancel(1, &entries[2]["id"]).await;
        cases.check(
            "cancelled: cancelled through node 2",
            !is_error(status, &v),
            || format!("HTTP {status}: {v}"),
        );
    }

    let mut getter = AGetter::on(1, &vhost);
    let mut dgetter = AGetter::new(0);
    if t0.elapsed().as_secs_f64() < d - 2.0 {
        until(t0, d - 1.5).await;
        for (i, q) in queues.iter().enumerate().filter(|(i, _)| *i != 3) {
            let got = getter.get_all(q, 1).await;
            cases.check(
                &format!(
                    "{}: basic.get through node 2 gives nothing 6.5 s in",
                    names[i]
                ),
                got.as_ref().is_ok_and(|g| g.is_empty()),
                || format!("{got:?}"),
            );
        }
        consumer.drain(10).await;
        cases.check(
            "consumed: nothing 6.5 s in",
            consumer.got.is_empty(),
            || format!("{} messages", consumer.got.len()),
        );
    } else {
        println!("the list and the cancel ended {:.1} s after the publishes: \"nothing before its time\" not checked", t0.elapsed().as_secs_f64());
    }
    let at = first_gets_through(&mut getter, &queues[..3], t0, d + 5.0).await;
    for (i, a) in at.iter().enumerate() {
        let want: &[u8] = if i == 0 { b"v-default" } else { b"v-fanout" };
        cases.check(
            &format!(
                "{}: basic.get through node 2 gives it by {:.0} s",
                names[i],
                d + 5.0
            ),
            a.as_ref()
                .is_some_and(|(x, body)| *x >= d - 1.0 && body.as_slice() == want),
            || format!("{a:?}"),
        );
    }
    consumer
        .drain(((d + 5.0 - t0.elapsed().as_secs_f64()).max(0.0) * 1000.0) as u64 + 1500)
        .await;
    cases.check(
        "consumed: received once",
        consumer.got == vec![b"v-consumed".to_vec()],
        || format!("{:?}", consumer.got),
    );
    for (i, q) in queues[..3].iter().enumerate() {
        let more = getter.get_all(q, 3).await;
        cases.check(
            &format!("{}: given once (the queue is then empty)", names[i]),
            more.as_ref().is_ok_and(|g| g.is_empty()),
            || format!("{more:?}"),
        );
    }
    let got = getter.get_all(&queues[4], 3).await;
    cases.check(
        "cancelled: never given",
        got.as_ref().is_ok_and(|g| g.is_empty()),
        || format!("{got:?}"),
    );
    for (i, q) in queues.iter().enumerate() {
        let got = dgetter.get_all(q, 3).await;
        cases.check(
            &format!(
                "{}: the default tenant's queue of that name gives nothing",
                names[i]
            ),
            got.as_ref().is_ok_and(|g| g.is_empty()),
            || format!("{got:?}"),
        );
    }
    let rows = delay_list_all(0).await.unwrap_or_default();
    for (i, q) in listed.iter().enumerate() {
        let e = entries_for(&rows, q);
        cases.check(
            &format!(
                "{}: no longer listed",
                ["default exchange", "consumed", "cancelled"][i]
            ),
            e.is_empty(),
            || format!("{e:?}"),
        );
    }
    cancel_targets(&queues).await;
    cases.end("amqp_delayed_message_on_another_vhost_stays_in_its_tenant");
}

/// In confirm mode the publisher's `basic.ack` for a delayed message comes at once, not when
/// the message is delivered; the message is still held back until its delay ends and then given once.
/// Robustness: a delayed `mandatory` publish to an exchange nothing is bound to gets an answer within
/// 10 s, and the queue then takes and gives an ordinary message.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn amqp_publisher_confirm_comes_at_once() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let (_conn, ch) = amqp(0).await.expect("AMQP");
    let q = fresh("ddconf");
    let r = amqp_queue(&ch, 0, &q, "EngineRocksDB").await;
    cases.check("queue made", r.is_ok(), || format!("{r:?}"));
    let r = amqp_warm(0, &q).await;
    cases.check("queue takes messages", r.is_ok(), || format!("{r:?}"));
    let (_pconn, pch) = amqp(0).await.expect("AMQP");
    amqp_confirm_mode(&pch).await.expect("confirm.select");
    let t0 = Instant::now();
    let props = BasicProperties::default()
        .with_headers(table(&[("delay", long_string(&DELAY.to_string()))]));
    let acked = amqp_publish(&pch, "", &q, b"confirmed", props).await;
    let took = t0.elapsed().as_secs_f64();
    cases.check("the publish is acked", acked == Ok(true), || {
        format!("{acked:?}")
    });
    cases.check("the ack comes at once", took < 2.0, || {
        format!("after {took:.2} s")
    });
    let d = DELAY as f64;
    until(t0, d - 1.5).await;
    let got = amqp_get_all(&ch, &q, 1).await;
    cases.check(
        "basic.get gives nothing 2.5 s in",
        got.as_ref().is_ok_and(|g| g.is_empty()),
        || format!("{got:?}"),
    );
    let at = first_gets(&ch, std::slice::from_ref(&q), t0, d + 5.0).await;
    cases.check(
        "basic.get gives it by 9 s",
        at[0].is_some_and(|x| x >= d - 1.0),
        || format!("first given at {:?} s", at[0]),
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let more = amqp_get_all(&ch, &q, 3).await;
    cases.check(
        "given once (the queue is then empty)",
        more.as_ref().is_ok_and(|g| g.is_empty()),
        || format!("{more:?}"),
    );
    // Robustness: a delayed `mandatory` publish to an exchange with no binding gets an answer
    // (an ack, a nack, a return or a closed channel) within 10 s, and the queue then takes and gives an
    // ordinary message through a new connection.
    let x = fresh("ddunr");
    let r = amqp_exchange(&pch, &x, lapin::ExchangeKind::Fanout).await;
    cases.check("an exchange with no binding made", r.is_ok(), || {
        format!("{r:?}")
    });
    let props = BasicProperties::default()
        .with_headers(table(&[("delay", long_string(&DELAY.to_string()))]));
    let answer = tokio::time::timeout(Duration::from_secs(10), async {
        let c = pch
            .basic_publish(
                &x,
                "",
                lapin::options::BasicPublishOptions {
                    mandatory: true,
                    ..Default::default()
                },
                b"unroutable",
                props,
            )
            .await;
        match c {
            Ok(c) => c.await.map(|_| ()).map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        }
    })
    .await;
    cases.check(
        "a delayed mandatory publish nothing routes gets an answer",
        answer.is_ok(),
        || "no answer in 10 s".to_string(),
    );
    let (_nconn, nch) = amqp(0).await.expect("AMQP");
    let r = amqp_publish(&nch, "", &q, b"after", BasicProperties::default()).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let got = amqp_get_all(&nch, &q, 2).await;
    cases.check(
        "then the queue takes and gives an ordinary message",
        r.is_ok()
            && got
                .as_ref()
                .is_ok_and(|g| g.iter().any(|m| m.body == b"after")),
        || format!("{r:?}, {got:?}"),
    );
    cancel_targets(&[q]).await;
    cases.end("amqp_publisher_confirm_comes_at_once");
}

/// A publish whose `delay` is not a whole number of seconds (a long string
/// `abc`, a long string `5.5`, a long string `-5`, an integer -5 of each signed width, a boolean, a table, a
/// double 5.5), each on a connection of its own in confirm mode, is refused as an invalid message: the
/// channel or the connection closed with PRECONDITION_FAILED (406) or SYNTAX_ERROR (502). A `basic.nack`
/// carries no reason (in confirm mode it means the broker failed to handle the message), and INTERNAL_ERROR
/// (541) and the other codes say something else. It leaves nothing behind: its queue gives nothing, and the
/// admin list shows nothing for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn amqp_invalid_delay_is_refused_with_an_error() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let values = [
        ("long string abc", long_string("abc")),
        ("long string 5.5", long_string("5.5")),
        ("long string -5", long_string("-5")),
        ("long integer -5", AMQPValue::LongInt(-5)),
        ("short-short integer -5", AMQPValue::ShortShortInt(-5)),
        ("short integer -5", AMQPValue::ShortInt(-5)),
        ("long-long integer -5", AMQPValue::LongLongInt(-5)),
        ("boolean", AMQPValue::Boolean(true)),
        (
            "table",
            AMQPValue::FieldTable(lapin::types::FieldTable::default()),
        ),
        ("double 5.5", AMQPValue::Double(5.5)),
    ];
    let (_conn, ch) = amqp(0).await.expect("AMQP");
    let queues: Vec<String> = values.iter().map(|_| fresh("ddabad")).collect();
    for q in &queues {
        let r = amqp_queue(&ch, 0, q, "EngineRocksDB").await;
        cases.check(&format!("queue {q} made"), r.is_ok(), || format!("{r:?}"));
        let r = amqp_warm(0, q).await;
        cases.check(&format!("{q} takes messages"), r.is_ok(), || {
            format!("{r:?}")
        });
    }
    for ((name, v), q) in values.iter().zip(&queues) {
        let (refused, answer) = match amqp(0).await {
            Ok((_c, pch)) => match amqp_confirm_mode(&pch).await {
                Ok(()) => {
                    let props =
                        BasicProperties::default().with_headers(table(&[("delay", v.clone())]));
                    let r = tokio::time::timeout(
                        Duration::from_secs(10),
                        amqp_publish(&pch, "", q, b"bad", props),
                    )
                    .await;
                    // A close fails the waiting confirm with the close's error, whose text names the code:
                    // "protocol error: AMQP soft error: PRECONDITION-FAILED: ...", or "AMQP hard error:
                    // SYNTAX-ERROR: ..." for a connection closed with 502. Ok(Ok(false)) is a nack.
                    let invalid = matches!(&r, Ok(Err(e)) if e.contains("PRECONDITION-FAILED") || e.contains("SYNTAX-ERROR"));
                    (invalid, format!("{r:?}"))
                }
                Err(e) => (false, format!("confirm.select failed: {e}")),
            },
            Err(e) => (false, format!("connect failed: {e}")),
        };
        cases.check(
            &format!("{name}: refused, closed with PRECONDITION_FAILED or SYNTAX_ERROR"),
            refused,
            || answer.clone(),
        );
    }
    tokio::time::sleep(Duration::from_secs(DELAY + 3)).await;
    let (_conn2, ch2) = amqp(0).await.expect("AMQP");
    for ((name, _), q) in values.iter().zip(&queues) {
        let got = amqp_get_all(&ch2, q, 1).await;
        cases.check(
            &format!("{name}: the queue gives nothing"),
            got.as_ref().is_ok_and(|g| g.is_empty()),
            || format!("{got:?}"),
        );
    }
    match delay_list_all(0).await {
        Ok(rows) => {
            for ((name, _), q) in values.iter().zip(&queues) {
                let e = entries_for(&rows, q);
                cases.check(&format!("{name}: nothing listed"), e.is_empty(), || {
                    format!("{e:?}")
                });
            }
        }
        Err(e) => cases.check("the admin list answers", false, || e),
    }
    cancel_targets(&queues).await;
    cases.end("amqp_invalid_delay_is_refused_with_an_error");
}

/// On Kafka (NATS and AMQP: the next test). Twenty records with the same delay to one
/// partition: ten in one Produce request, then ten in requests of one record each, back to back, every
/// request to node 1 (ties accepted on different nodes have no defined order; a
/// client library would send to the partition's leader). They come in the order published, none before its
/// time. On another topic, a record delayed 5 s, then, 2 s after it was accepted, one delayed 3 s: both are
/// due at the same second where due times are whole seconds, and the second is due no earlier where they are
/// finer (either is allowed), so they come in the order published either way.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn kafka_records_due_together_keep_publish_order() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let (many, pair) = (fresh("ddord"), fresh("ddpair"));
    for t in [&many, &pair] {
        if let Err(e) = make_topic(0, t, "EngineRocksDB", "Kafka", 1).await {
            cases.check("topic made", false, || e);
            return cases.end("kafka_records_due_together_keep_publish_order");
        }
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    for t in [&many, &pair] {
        let held = kafka_ready(0, t, &[0]).await;
        cases.check(&format!("{t} takes records"), held.is_ok(), || {
            format!("{held:?}")
        });
    }
    let d = DELAY as f64;
    let w_many = kafka_watch(0, many.clone(), vec![0], d + 9.0);
    let w_pair = kafka_watch(0, pair.clone(), vec![0], d + 9.0);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let delay = DELAY.to_string();
    let t0e = epoch();
    let first = produce(0, &pair, 0, &[Out::delayed("first", "5")], "all").await;
    let first_at = Instant::now();
    cases.check("first written", first.is_ok(), || format!("{first:?}"));
    let batch: Vec<Out> = (0..10)
        .map(|i| Out::delayed(&format!("o{i:02}"), &delay))
        .collect();
    let t = many.clone();
    let answer = tokio::task::spawn_blocking(move || raw_produce(0, &t, 0, &batch))
        .await
        .expect("produce");
    cases.check(
        "o00 to o09 written in one request",
        matches!(answer, Ok((0, _))),
        || format!("{answer:?}"),
    );
    for i in 10..20 {
        let one = vec![Out::delayed(&format!("o{i:02}"), &delay)];
        let t = many.clone();
        let r = tokio::task::spawn_blocking(move || raw_produce(0, &t, 0, &one))
            .await
            .expect("produce");
        cases.check(&format!("o{i:02} written"), matches!(r, Ok((0, _))), || {
            format!("{r:?}")
        });
    }
    until(first_at, 2.0).await;
    let second = produce(0, &pair, 0, &[Out::delayed("second", "3")], "all").await;
    cases.check(
        "second written 2 s after the first was accepted",
        second.is_ok(),
        || format!("{second:?}"),
    );

    let wm = w_many.await.expect("watch");
    let wp = w_pair.await.expect("watch");
    let order = |w: &[(Rec, f64)]| -> Vec<String> {
        w.iter()
            .filter_map(|(r, _)| {
                r.value
                    .as_ref()
                    .map(|v| String::from_utf8_lossy(v).to_string())
            })
            .filter(|v| v != "warm")
            .collect()
    };
    let want: Vec<String> = (0..20).map(|i| format!("o{i:02}")).collect();
    cases.eq(
        "twenty records due together: partition order",
        &want,
        &order(&wm),
    );
    let early: Vec<f64> = wm
        .iter()
        .filter(|(r, _)| r.value.as_deref() != Some(b"warm"))
        .map(|(_, at)| at - t0e)
        .filter(|x| *x < d - 1.0)
        .collect();
    cases.check(
        "twenty records due together: none before 3 s",
        early.is_empty(),
        || format!("read at {early:.2?} s"),
    );
    cases.eq(
        "two records due at the same second: partition order",
        &vec!["first".to_string(), "second".to_string()],
        &order(&wp),
    );
    let early: Vec<f64> = wp
        .iter()
        .filter(|(r, _)| r.value.as_deref() != Some(b"warm"))
        .map(|(_, at)| at - t0e)
        .filter(|x| *x < 4.0)
        .collect();
    cases.check(
        "two records due at the same second: neither before 4 s",
        early.is_empty(),
        || format!("read at {early:.2?} s"),
    );
    cancel_targets(&[many, pair]).await;
    cases.end("kafka_records_due_together_keep_publish_order");
}

/// On NATS and AMQP: twelve messages with `delay: 4` to one subject of one partition, and twelve
/// with `delay` "4" to one queue of one partition, each set published back to back through node 1 (ties
/// accepted on different nodes have no defined order). The subject's subscriber and the queue's consumer, both on node
/// 1, receive nothing by 2.5 s, then their twelve once each, in the order published. The queue is read with
/// `basic.consume`: currently `basic.get` can give a message again when a queue holds several.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn nats_and_amqp_messages_due_together_keep_publish_order() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let (subject, queue) = (fresh("ddnord"), fresh("ddaord"));
    let made = make_topic(0, &subject, "EngineRocksDB", "NATS", 1).await;
    cases.check("subject made, one partition", made.is_ok(), || {
        format!("{made:?}")
    });
    let (_conn, ch) = amqp(0).await.expect("AMQP");
    let made = amqp_queue(&ch, 0, &queue, "EngineRocksDB").await;
    cases.check("queue made, one partition", made.is_ok(), || {
        format!("{made:?}")
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    let sub = nats(0).await;
    let mut tap = Tap::new(
        "subject",
        &subject,
        sub.subscribe(subject.clone()).await.expect("subscribe"),
    );
    sub.flush().await.expect("flush");
    let pubc = nats(0).await;
    let missing = nats_warm(&[(&pubc, subject.clone())], &mut [&mut tap]).await;
    cases.check("the subject takes messages", missing.is_empty(), || {
        format!("never warm: {missing:?}")
    });
    let warm = amqp_warm(0, &queue).await;
    cases.check("the queue takes messages", warm.is_ok(), || {
        format!("{warm:?}")
    });
    let (_cconn, cch) = amqp(0).await.expect("AMQP");
    let mut consumer = AConsumer::start(&cch, &queue).await.expect("consume");
    consumer.drain(500).await;
    consumer.got.clear();
    drain(&mut [&mut tap], 500).await;
    tap.got.clear();

    let n = 12usize;
    let delay = DELAY.to_string();
    let props = BasicProperties::default().with_headers(table(&[("delay", long_string(&delay))]));
    let t0 = Instant::now();
    for i in 0..n {
        let r = pubc
            .publish_with_headers(
                subject.clone(),
                nats_headers(&[("delay", &delay)]),
                bytes::Bytes::from(format!("n{i:02}")),
            )
            .await;
        cases.check(&format!("n{i:02} published"), r.is_ok(), || {
            format!("{r:?}")
        });
    }
    pubc.flush().await.expect("flush");
    for i in 0..n {
        let r = amqp_publish(
            &ch,
            "",
            &queue,
            format!("a{i:02}").as_bytes(),
            props.clone(),
        )
        .await;
        cases.check(&format!("a{i:02} published"), r.is_ok(), || {
            format!("{r:?}")
        });
    }
    let real = |tap: &Tap| -> Vec<String> { tap.real().iter().map(|m| m.text()).collect() };
    let bodies = |got: &[Vec<u8>]| -> Vec<String> {
        got.iter()
            .map(|b| String::from_utf8_lossy(b).to_string())
            .filter(|s| !s.starts_with("warm"))
            .collect()
    };
    let d = DELAY as f64;
    while t0.elapsed().as_secs_f64() < d - 1.5 {
        drain(&mut [&mut tap], 100).await;
        consumer.drain(100).await;
    }
    let (early_n, early_a) = (real(&tap), bodies(&consumer.got));
    cases.check("NATS: nothing by 2.5 s", early_n.is_empty(), || {
        format!("received {early_n:?}")
    });
    cases.check("AMQP: nothing by 2.5 s", early_a.is_empty(), || {
        format!("received {early_a:?}")
    });
    while t0.elapsed().as_secs_f64() < d + 8.0
        && (real(&tap).len() < n || bodies(&consumer.got).len() < n)
    {
        drain(&mut [&mut tap], 150).await;
        consumer.drain(150).await;
    }
    drain(&mut [&mut tap], 1500).await;
    consumer.drain(1500).await;
    let want = |p: &str| -> Vec<String> { (0..n).map(|i| format!("{p}{i:02}")).collect() };
    cases.eq(
        "NATS: twelve messages due together, once each, in the order published",
        &want("n"),
        &real(&tap),
    );
    cases.eq(
        "AMQP: twelve messages due together, once each, in the order published",
        &want("a"),
        &bodies(&consumer.got),
    );
    cancel_targets(&[subject, queue]).await;
    cases.end("nats_and_amqp_messages_due_together_keep_publish_order");
}

/// How many messages the subject's storage holds with this payload, through the admin API's message
/// read (each delivery of a NATS message is written to its subject).
async fn stored(subject: &str, payload: &str) -> Result<usize, String> {
    admin_read(0, subject)
        .await
        .map(|m| m.iter().filter(|c| c.as_str() == payload).count())
}

/// Waits up to `secs` for `done` to hold, asking every 500 ms.
async fn wait_for<F, Fut>(secs: f64, mut done: F)
where
    F: FnMut() -> Fut,
    Fut: ::std::future::Future<Output = bool>,
{
    let deadline = Instant::now() + Duration::from_secs_f64(secs.max(0.0));
    while !done().await && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn values(recs: &[Rec]) -> Vec<String> {
    recs.iter()
        .filter_map(|r| {
            r.value
                .as_ref()
                .map(|v| String::from_utf8_lossy(v).to_string())
        })
        .filter(|v| v != "warm")
        .collect()
}

/// (protocol, target, due time in whole seconds) of an entry, to compare a list before a restart with one
/// after it.
fn shape(e: &Value) -> (String, String, i64) {
    (
        field(e, "protocol").to_lowercase(),
        field(e, "target"),
        due_secs(e).map(|d| d.round() as i64).unwrap_or(-1),
    )
}

/// Messages published through node
/// 1 before all three nodes are stopped and started again. Due while the brokers are down (10 s): a NATS
/// message, five Kafka records in one request after an undelayed record, 150 Kafka records (past the
/// 100 a recovery reads at a time), an AMQP message; each is delivered once soon after the start, the
/// five in their order and after the undelayed record. Due after the start (40 s): a NATS message, a
/// Kafka record to a topic on EngineMemory, an AMQP message; each is held back until its time and then
/// delivered once. A NATS message cancelled before the stop is never delivered. Through each node after
/// the start, the list gives each message still waiting once, as before the stop. A check whose moment
/// a slow start has passed (the list after the start, or "not before its time") is left out with a note.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn delayed_messages_survive_a_restart_of_every_node() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let (n_a, n_b, n_c) = (fresh("ddrna"), fresh("ddrnb"), fresh("ddrnc"));
    let (k_a, k_b, k_many) = (fresh("ddrka"), fresh("ddrkb"), fresh("ddrkm"));
    let (q_a, q_b) = (fresh("ddrqa"), fresh("ddrqb"));
    let (a_secs, b_secs) = (10u64, 40u64);
    // Every topic at once, then one pause before any is used.
    let specs = [
        (&n_a, "EngineRocksDB", "NATS", 3u32),
        (&n_b, "EngineRocksDB", "NATS", 3),
        (&n_c, "EngineRocksDB", "NATS", 3),
        (&k_a, "EngineRocksDB", "Kafka", 3),
        (&k_b, "EngineMemory", "Kafka", 1),
        (&k_many, "EngineRocksDB", "Kafka", 1),
    ];
    let made = futures::future::join_all(
        specs
            .iter()
            .map(|(t, e, src, p)| make_topic(0, t, e, src, *p)),
    )
    .await;
    for ((t, ..), r) in specs.iter().zip(&made) {
        cases.check(&format!("{t} made"), r.is_ok(), || format!("{r:?}"));
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let sub = nats(0).await;
    let mut taps: Vec<Tap> = Vec::new();
    for s in [&n_a, &n_b, &n_c] {
        taps.push(Tap::new(
            s,
            s,
            sub.subscribe(s.clone()).await.expect("subscribe"),
        ));
    }
    sub.flush().await.expect("flush");
    {
        let pubs: Vec<(&async_nats::Client, String)> = [&n_a, &n_b, &n_c]
            .iter()
            .map(|s| (&sub, (*s).clone()))
            .collect();
        let mut refs: Vec<&mut Tap> = taps.iter_mut().collect();
        let missing = nats_warm(&pubs, &mut refs).await;
        cases.check(
            "the NATS subjects take messages",
            missing.is_empty(),
            || format!("never warm: {missing:?}"),
        );
    }
    let parts = [(&k_a, 1i32), (&k_b, 0), (&k_many, 0)];
    let ready = futures::future::join_all(
        parts
            .iter()
            .map(|(t, p)| kafka_ready(0, t, ::std::slice::from_ref(p))),
    )
    .await;
    for ((t, _), r) in parts.iter().zip(&ready) {
        cases.check(&format!("{t} takes records"), r.is_ok(), || {
            format!("{r:?}")
        });
    }
    let (_conn, ch) = amqp(0).await.expect("AMQP");
    for q in [&q_a, &q_b] {
        let r = amqp_queue(&ch, 0, q, "EngineRocksDB").await;
        cases.check(&format!("{q} made"), r.is_ok(), || format!("{r:?}"));
        let r = amqp_warm(0, q).await;
        cases.check(&format!("{q} takes messages"), r.is_ok(), || {
            format!("{r:?}")
        });
    }
    tokio::time::sleep(Duration::from_secs(1)).await;

    let (a, b) = (a_secs.to_string(), b_secs.to_string());
    let t0 = Instant::now();
    for (s, delay, payload) in [(&n_a, &a, "na"), (&n_b, &b, "nb"), (&n_c, &a, "nc")] {
        let r = sub
            .publish_with_headers(
                s.clone(),
                nats_headers(&[("delay", delay)]),
                bytes::Bytes::from(payload),
            )
            .await;
        cases.check(&format!("{payload}: published"), r.is_ok(), || {
            format!("{r:?}")
        });
    }
    sub.flush().await.expect("flush");
    let five: Vec<Out> = (0..5)
        .map(|i| Out::delayed(&format!("ka{i}"), &a))
        .collect();
    let t = k_a.clone();
    let r = tokio::task::spawn_blocking(move || raw_produce(0, &t, 1, &five))
        .await
        .expect("produce");
    cases.check(
        "ka0 to ka4: written in one request",
        matches!(r, Ok((0, _))),
        || format!("{r:?}"),
    );
    for chunk in 0..3 {
        let recs: Vec<Out> = (0..50)
            .map(|i| Out::delayed(&format!("km{:03}", chunk * 50 + i), &a))
            .collect();
        let t = k_many.clone();
        let r = tokio::task::spawn_blocking(move || raw_produce(0, &t, 0, &recs))
            .await
            .expect("produce");
        cases.check(
            &format!("150 records: request {} of 3 written", chunk + 1),
            matches!(r, Ok((0, _))),
            || format!("{r:?}"),
        );
    }
    let r = produce(0, &k_b, 0, &[Out::delayed("kb", &b)], "all").await;
    cases.check("kb: written", r.is_ok(), || format!("{r:?}"));
    for (q, delay, payload) in [(&q_a, &a, "qa"), (&q_b, &b, "qb")] {
        let props =
            BasicProperties::default().with_headers(table(&[("delay", long_string(delay))]));
        let r = amqp_publish(&ch, "", q, payload.as_bytes(), props).await;
        cases.check(&format!("{payload}: published"), r.is_ok(), || {
            format!("{r:?}")
        });
    }
    until(t0, 1.0).await;
    let r = produce(0, &k_a, 1, &[Out::value("kw")], "all").await;
    cases.check("kw: written while the five wait", r.is_ok(), || {
        format!("{r:?}")
    });

    let waiting = [n_b.clone(), k_b.clone(), q_b.clone()];
    // One message a target here; the five records on ka's topic and the 150 are counted on their own.
    let mut all: Vec<String> = vec![n_a.clone(), n_c.clone(), q_a.clone()];
    all.extend(waiting.iter().cloned());
    let before = listed_once(0, &all, 5).await;
    let rows = delay_list_all(0).await.unwrap_or_default();
    let (five, many) = (
        entries_for(&rows, &k_a).len(),
        entries_for(&rows, &k_many).len(),
    );
    cases.check(
        "ka0 to ka4 and the 150 records: each listed before the restart",
        five == 5 && many == 150,
        || format!("ka's topic {five} times, the 150's topic {many} times"),
    );
    cases.check(
        "each message listed once before the restart",
        before.is_ok(),
        || before.clone().err().unwrap_or_default(),
    );
    if let Ok(entries) = &before {
        let (status, v) = cancel(0, &entries[1]["id"]).await;
        cases.check(
            "nc cancelled before the restart",
            !is_error(status, &v),
            || format!("HTTP {status}: {v}"),
        );
    }
    let shapes_before: Vec<(String, String, i64)> = before
        .as_ref()
        .map(|e| e[3..].iter().map(shape).collect())
        .unwrap_or_default();
    drop(taps);

    let mut stopped = Vec::new();
    for i in 0..3 {
        let (cwd, exe) = stop_node(i).await;
        stopped.push((i, cwd, exe));
    }
    let down_at = t0.elapsed().as_secs_f64();
    println!("all nodes stopped {down_at:.1} s after the publishes");
    until(t0, a_secs as f64 + 2.0).await;
    start_nodes(&stopped).await;
    let up_at = t0.elapsed().as_secs_f64();
    println!("all nodes serving {up_at:.1} s after the publishes");
    if down_at >= a_secs as f64 {
        println!("the last node stopped only {down_at:.1} s after the publishes: the {a_secs} s messages fell due before every node was down");
    }

    // The list through each node, first: each message still waiting once, as before the stop.
    let b_f = b_secs as f64;
    if t0.elapsed().as_secs_f64() < b_f - 6.0 {
        for node in 0..3 {
            match listed_once(node, &waiting, 5).await {
                Ok(entries) => {
                    let shapes: Vec<(String, String, i64)> = entries.iter().map(shape).collect();
                    for (k, (b, a)) in shapes_before.iter().zip(&shapes).enumerate() {
                        let same = b.0 == a.0 && b.1 == a.1 && (b.2 - a.2).abs() <= 1;
                        cases.check(
                            &format!(
                                "{}: listed through node {} after the restart as before",
                                waiting[k],
                                node + 1
                            ),
                            same,
                            || format!("before {b:?}, after {a:?}"),
                        );
                    }
                }
                Err(e) => cases.check(
                    &format!(
                        "each waiting message listed once through node {} after the restart",
                        node + 1
                    ),
                    false,
                    || e,
                ),
            }
        }
    } else {
        println!("the cluster served again only {up_at:.1} s after the publishes, near the {b_secs} s messages' time: the list after the start not asked");
    }

    // Due while down: delivered once soon after the start.
    let sub = nats(0).await;
    let mut t_b = Tap::new(
        "nb, after the start",
        &n_b,
        sub.subscribe(n_b.clone()).await.expect("subscribe"),
    );
    sub.flush().await.expect("flush");
    let w_b = kafka_watch(
        0,
        k_b.clone(),
        vec![0],
        (b_secs as f64 + 7.0 - t0.elapsed().as_secs_f64())
            .max(up_at + 12.0 - t0.elapsed().as_secs_f64())
            .max(5.0),
    );
    let r = produce(0, &k_b, 0, &[Out::value("kb-control")], "all").await;
    cases.check(
        "kb's topic (EngineMemory) takes a record after the start",
        r.is_ok(),
        || format!("{r:?}"),
    );
    wait_for(20.0, || async {
        stored(&n_a, "na").await.is_ok_and(|n| n > 0)
    })
    .await;
    let t = k_a.clone();
    let recs_a = tokio::task::spawn_blocking(move || kafka_records(0, &t, &[1], 6, 20))
        .await
        .expect("read");
    let t = k_many.clone();
    let recs_many = tokio::task::spawn_blocking(move || kafka_records(0, &t, &[0], 150, 25))
        .await
        .expect("read");
    let (_conn2, ch2) = amqp(0).await.expect("AMQP");
    let mut got_qa = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while got_qa.is_empty() && Instant::now() < deadline {
        got_qa = amqp_get_all(&ch2, &q_a, 1).await.unwrap_or_default();
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let na = stored(&n_a, "na").await;
    cases.check("na: delivered once after the start", na == Ok(1), || {
        format!("stored {na:?} times")
    });
    let ka: Vec<String> = values(&recs_a);
    cases.eq(
        "ka0 to ka4: once each, in order, after kw",
        &["kw", "ka0", "ka1", "ka2", "ka3", "ka4"]
            .map(String::from)
            .to_vec(),
        &ka,
    );
    let km = values(&recs_many);
    let mut sorted = km.clone();
    sorted.sort();
    sorted.dedup();
    cases.check(
        "150 records: each delivered once",
        km.len() == 150 && sorted.len() == 150,
        || format!("{} records, {} distinct", km.len(), sorted.len()),
    );
    let more_qa = amqp_get_all(&ch2, &q_a, 3).await.unwrap_or_default();
    cases.check(
        "qa: delivered once after the start",
        got_qa.len() == 1 && more_qa.is_empty(),
        || format!("{} then {} more", got_qa.len(), more_qa.len()),
    );

    let rows = delay_list_all(0).await.unwrap_or_default();
    for t in [&n_a, &n_c, &k_a, &q_a] {
        let e = entries_for(&rows, t);
        cases.check(&format!("{t}: no longer listed"), e.is_empty(), || {
            format!("{e:?}")
        });
    }

    // Due after the start: held back until its time, then delivered once.
    if t0.elapsed().as_secs_f64() < b_f - 1.5 {
        until(t0, b_f - 1.5).await;
        drain(&mut [&mut t_b], 10).await;
        let nb = stored(&n_b, "nb").await;
        cases.check(
            "nb: not delivered before its time",
            t_b.with("nb").is_empty() && nb == Ok(0),
            || format!("subscriber {}, stored {nb:?}", t_b.with("nb").len()),
        );
        let qb = amqp_get_all(&ch2, &q_b, 1).await;
        cases.check(
            "qb: not delivered before its time",
            qb.as_ref().is_ok_and(|g| g.is_empty()),
            || format!("{qb:?}"),
        );
    } else {
        println!("the cluster served again only {up_at:.1} s after the publishes: \"not before its time\" for the {b_secs} s messages not checked");
    }
    let end = (b_f + 5.0).max(t0.elapsed().as_secs_f64() + 10.0);
    drain_until(&mut [&mut t_b], end - t0.elapsed().as_secs_f64(), |t| {
        !t[0].with("nb").is_empty()
    })
    .await;
    let mut got_qb = Vec::new();
    while got_qb.is_empty() && t0.elapsed().as_secs_f64() < end {
        got_qb = amqp_get_all(&ch2, &q_b, 1).await.unwrap_or_default();
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    drain(&mut [&mut t_b], 1500).await;
    let nb = stored(&n_b, "nb").await;
    cases.check(
        "nb: delivered once",
        t_b.with("nb").len() == 1 && nb == Ok(1),
        || format!("subscriber {}, stored {nb:?}", t_b.with("nb").len()),
    );
    let more_qb = amqp_get_all(&ch2, &q_b, 3).await.unwrap_or_default();
    cases.check(
        "qb: delivered once",
        got_qb.len() == 1 && more_qb.is_empty(),
        || format!("{} then {} more", got_qb.len(), more_qb.len()),
    );
    let wb = w_b.await.expect("watch");
    let ctl = wb
        .iter()
        .filter(|(r, _)| r.value.as_deref() == Some(b"kb-control"))
        .count();
    cases.check(
        "kb's topic (EngineMemory) gives its record after the start",
        ctl == 1,
        || format!("{ctl} times"),
    );
    let kb: Vec<f64> = wb
        .iter()
        .filter(|(r, _)| r.value.as_deref() == Some(b"kb"))
        .map(|(_, at)| *at)
        .collect();
    cases.check("kb (EngineMemory): delivered once", kb.len() == 1, || {
        format!("{} times", kb.len())
    });
    let nc = stored(&n_c, "nc").await;
    cases.check(
        "nc, cancelled before the restart: never delivered",
        nc == Ok(0),
        || format!("stored {nc:?} times"),
    );
    cases.end("delayed_messages_survive_a_restart_of_every_node");
}

/// A NATS message, a Kafka record and an AMQP message published through
/// node 1 with a delay of 28 s, and an AMQP message on the virtual host of a tenant of its own to a queue
/// whose name the default tenant also has; node 2 (which did not accept them) is stopped and started again,
/// then node 1 (which did). The list then gives each once, the last with its own tenant (left out with a
/// note when the restarts end near the due time), and each is delivered once; the default tenant's queue of
/// the last one's name gets nothing. (Its own tenant's queue is not read: currently a node that starts
/// loads the AMQP queues, exchanges and bindings of the default tenant alone, `load_amqp_cache` in
/// src/broker-server/src/load_cache.rs, and a restarted node answers `basic.get` on another vhost's queue
/// with INTERNAL_ERROR.)
/// Robustness: the list asked while node 2 is down gets an answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn restarting_one_node_delivers_each_message_once() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let (subject, topic, queue, secs) = (fresh("ddone"), fresh("ddonek"), fresh("ddoneq"), 28u64);
    // Both topics at once, then one pause before either is used.
    let (r, rk) = futures::future::join(
        make_topic(0, &subject, "EngineRocksDB", "NATS", 3),
        make_topic(0, &topic, "EngineRocksDB", "Kafka", 1),
    )
    .await;
    cases.check("the NATS subject made", r.is_ok(), || format!("{r:?}"));
    cases.check("the Kafka topic made", rk.is_ok(), || format!("{rk:?}"));
    tokio::time::sleep(Duration::from_secs(2)).await;
    let sub = nats(0).await;
    let mut tap = Tap::new(
        "before",
        &subject,
        sub.subscribe(subject.clone()).await.expect("subscribe"),
    );
    sub.flush().await.expect("flush");
    let missing = nats_warm(&[(&sub, subject.clone())], &mut [&mut tap]).await;
    cases.check(
        "the NATS subject takes messages",
        missing.is_empty(),
        || "never warm".to_string(),
    );
    let r = kafka_ready(0, &topic, &[0]).await;
    cases.check("the Kafka topic takes records", r.is_ok(), || {
        format!("{r:?}")
    });
    let (_conn, ch) = amqp(0).await.expect("AMQP");
    let r = amqp_queue(&ch, 0, &queue, "EngineRocksDB").await;
    cases.check("the AMQP queue made", r.is_ok(), || format!("{r:?}"));
    let r = amqp_warm(0, &queue).await;
    cases.check("the AMQP queue takes messages", r.is_ok(), || {
        format!("{r:?}")
    });
    let vhost = make_tenant().await.expect("a tenant of its own");
    let vqueue = fresh("ddonev");
    let (_vconn, vch) = amqp_on(0, &vhost).await.expect("AMQP on the new vhost");
    let r = amqp_queue_on(&vch, 0, &vhost, &vqueue, "EngineRocksDB").await;
    cases.check("the queue in the new tenant made", r.is_ok(), || {
        format!("{r:?}")
    });
    let r = amqp_queue(&ch, 0, &vqueue, "EngineRocksDB").await;
    cases.check(
        "the default tenant's queue of that name made",
        r.is_ok(),
        || format!("{r:?}"),
    );
    for v in [vhost.as_str(), ""] {
        let r = amqp_warm_on(0, v, &vqueue).await;
        cases.check(
            &format!(
                "the queue of that name in tenant {:?} takes messages",
                if v.is_empty() { TENANT } else { v }
            ),
            r.is_ok(),
            || format!("{r:?}"),
        );
    }

    let s = secs.to_string();
    let t0 = Instant::now();
    let r = sub
        .publish_with_headers(
            subject.clone(),
            nats_headers(&[("delay", &s)]),
            bytes::Bytes::from("once"),
        )
        .await;
    cases.check("NATS: published", r.is_ok(), || format!("{r:?}"));
    sub.flush().await.expect("flush");
    let r = produce(0, &topic, 0, &[Out::delayed("once", &s)], "all").await;
    cases.check("Kafka: written", r.is_ok(), || format!("{r:?}"));
    let props = BasicProperties::default().with_headers(table(&[("delay", long_string(&s))]));
    let r = amqp_publish(&ch, "", &queue, b"once", props.clone()).await;
    cases.check("AMQP: published", r.is_ok(), || format!("{r:?}"));
    let r = amqp_publish(&vch, "", &vqueue, b"once-vhost", props).await;
    cases.check("AMQP on the new vhost: published", r.is_ok(), || {
        format!("{r:?}")
    });
    drop(tap);
    drop(sub);
    drop(ch);
    drop(_conn);
    drop(vch);
    drop(_vconn);
    tokio::time::sleep(Duration::from_secs(1)).await;

    let (cwd, exe) = stop_node(1).await;
    // Robustness: the list asked through node 1 while node 2 is down gets an answer within 30 s.
    let answer = tokio::time::timeout(
        Duration::from_secs(30),
        admin_call(0, "GET", "/cluster/delay-message/list", None, &[]),
    )
    .await;
    cases.check(
        "the list asked while node 2 is down answers",
        answer.as_ref().is_ok_and(|(status, _)| *status != 0),
        || format!("{answer:?}"),
    );
    start_nodes(&[(1, cwd, exe)]).await;
    println!(
        "node 2 serving again {:.1} s after the publishes",
        t0.elapsed().as_secs_f64()
    );
    restart_node(0).await;
    let up_at = t0.elapsed().as_secs_f64();
    println!("node 1 serving again {up_at:.1} s after the publishes");
    let targets = [
        subject.clone(),
        topic.clone(),
        queue.clone(),
        vqueue.clone(),
    ];
    if up_at < secs as f64 - 6.0 {
        let listed = listed_once(0, &targets, 5).await;
        cases.check(
            "each listed once after the restarts",
            listed.is_ok(),
            || listed.clone().err().unwrap_or_default(),
        );
        if let Ok(entries) = &listed {
            let t = field(&entries[3], "tenant");
            cases.check(
                &format!("AMQP on the new vhost: listed with tenant {vhost} after the restarts"),
                t == vhost,
                || format!("tenant {t:?}: {}", entries[3]),
            );
        }
    } else {
        println!("the restarts ended {up_at:.1} s after the publishes, near the {secs} s due time: the list after them not asked");
    }

    let sub = nats(0).await;
    let mut tap = Tap::new(
        "after the restarts",
        &subject,
        sub.subscribe(subject.clone()).await.expect("subscribe"),
    );
    sub.flush().await.expect("flush");
    let end = (secs as f64 + 5.0).max(up_at + 10.0);
    drain_until(&mut [&mut tap], end - t0.elapsed().as_secs_f64(), |t| {
        !t[0].with("once").is_empty()
    })
    .await;
    until(t0, end).await;
    drain(&mut [&mut tap], 1500).await;
    let n = stored(&subject, "once").await;
    cases.check(
        "NATS: delivered once",
        tap.with("once").len() == 1 && n == Ok(1),
        || format!("subscriber {}, stored {n:?}", tap.with("once").len()),
    );
    let t = topic.clone();
    let recs = tokio::task::spawn_blocking(move || kafka_records(0, &t, &[0], 1000, 3))
        .await
        .expect("read");
    let k = recs
        .iter()
        .filter(|r| r.value.as_deref() == Some(b"once"))
        .count();
    cases.check("Kafka: delivered once", k == 1, || format!("{k} times"));
    let (_conn2, ch2) = amqp(0).await.expect("AMQP");
    let got = amqp_get_all(&ch2, &queue, 3).await;
    cases.check(
        "AMQP: delivered once",
        got.as_ref().is_ok_and(|g| g.len() == 1),
        || format!("{got:?}"),
    );
    let got = AGetter::new(0).get_all(&vqueue, 3).await;
    cases.check(
        "AMQP on the new vhost: the default tenant's queue of that name gives nothing",
        got.as_ref().is_ok_and(|g| g.is_empty()),
        || format!("{got:?}"),
    );
    cancel_targets(&targets).await;
    cases.end("restarting_one_node_delivers_each_message_once");
}

/// A message of each protocol left waiting `secs` seconds, each published through the node named: NATS
/// through node 2, Kafka through node 3, AMQP through node 1. Returns (protocol, target) for each, in that
/// order, and the clients that must live as long as the messages are asked about.
struct Waiting {
    targets: Vec<(&'static str, String)>,
    _nats: async_nats::Client,
    _amqp: (lapin::Connection, lapin::Channel),
}

async fn leave_waiting(cases: &mut Cases, secs: u64) -> (Waiting, f64) {
    let (subject, topic, queue) = (fresh("ddlsn"), fresh("ddlsk"), fresh("ddlsa"));
    let n2 = nats(1).await;
    let mut tap = Tap::new(
        "NATS subject",
        &subject,
        n2.subscribe(subject.clone()).await.expect("subscribe"),
    );
    n2.flush().await.expect("flush");
    let missing = nats_warm(&[(&n2, subject.clone())], &mut [&mut tap]).await;
    cases.check(
        "the NATS subject takes messages",
        missing.is_empty(),
        || "never warm".to_string(),
    );
    let r = make_topic(2, &topic, "EngineRocksDB", "Kafka", 1).await;
    cases.check("the Kafka topic made", r.is_ok(), || format!("{r:?}"));
    tokio::time::sleep(Duration::from_secs(2)).await;
    let r = kafka_ready(2, &topic, &[0]).await;
    cases.check("the Kafka topic takes records", r.is_ok(), || {
        format!("{r:?}")
    });
    let (conn, ch) = amqp(0).await.expect("AMQP");
    let r = amqp_queue(&ch, 0, &queue, "EngineRocksDB").await;
    cases.check("the AMQP queue made", r.is_ok(), || format!("{r:?}"));
    let r = amqp_warm(0, &queue).await;
    cases.check("the AMQP queue takes messages", r.is_ok(), || {
        format!("{r:?}")
    });
    tokio::time::sleep(Duration::from_secs(2)).await;

    let s = secs.to_string();
    let t0e = epoch();
    let r = n2
        .publish_with_headers(
            subject.clone(),
            nats_headers(&[("delay", &s)]),
            bytes::Bytes::from("waiting"),
        )
        .await;
    cases.check("NATS: published", r.is_ok(), || format!("{r:?}"));
    n2.flush().await.expect("flush");
    let r = produce(2, &topic, 0, &[Out::delayed("waiting", &s)], "all").await;
    cases.check("Kafka: written", r.is_ok(), || format!("{r:?}"));
    let props = BasicProperties::default().with_headers(table(&[("delay", long_string(&s))]));
    let r = amqp_publish(&ch, "", &queue, b"waiting", props).await;
    cases.check("AMQP: published", r.is_ok(), || format!("{r:?}"));
    let targets = vec![("NATS", subject), ("Kafka", topic), ("AMQP", queue)];
    (
        Waiting {
            targets,
            _nats: n2,
            _amqp: (conn, ch),
        },
        t0e,
    )
}

/// Three messages left waiting 30 s, one of each protocol (NATS through node 2,
/// Kafka through node 3, AMQP through node 1), and a NATS message delayed 4 s. Right after the publishes, the list through node 1 gives each once, with its protocol
/// (any case), its tenant, its target and its due time (in seconds or milliseconds); through nodes 2
/// and 3 it gives the same entries. Once the 4 s message has been delivered it is no longer listed.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn admin_list_gives_every_waiting_message_on_every_node() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let long = 30;
    let short = fresh("ddlss");
    let sub = nats(0).await;
    let mut t_short = Tap::new(
        "short",
        &short,
        sub.subscribe(short.clone()).await.expect("subscribe"),
    );
    sub.flush().await.expect("flush");
    let missing = nats_warm(&[(&sub, short.clone())], &mut [&mut t_short]).await;
    cases.check(
        "the short subject takes messages",
        missing.is_empty(),
        || "never warm".to_string(),
    );
    let (w, t0e) = leave_waiting(&mut cases, long).await;
    let t0 = Instant::now();
    let t0e_short = epoch();
    let r = sub
        .publish_with_headers(
            short.clone(),
            nats_headers(&[("delay", &DELAY.to_string())]),
            bytes::Bytes::from("short"),
        )
        .await;
    cases.check("short: published", r.is_ok(), || format!("{r:?}"));
    sub.flush().await.expect("flush");

    let mut names: Vec<String> = w.targets.iter().map(|(_, t)| t.clone()).collect();
    names.push(short.clone());
    let first = listed_once(0, &names, 3).await;
    match &first {
        Ok(entries) => {
            for ((protocol, target), e) in w.targets.iter().zip(entries) {
                let r = entry_matches(e, protocol, target, t0e + long as f64);
                cases.check(
                    &format!("{protocol}: listed through node 1 right after the publish"),
                    r.is_ok(),
                    || r.clone().err().unwrap_or_default(),
                );
            }
            let r = entry_matches(&entries[3], "NATS", &short, t0e_short + DELAY as f64);
            cases.check("the 4 s message: listed through node 1", r.is_ok(), || {
                r.clone().err().unwrap_or_default()
            });
        }
        Err(e) => cases.check("each message listed once through node 1", false, || {
            e.clone()
        }),
    }
    for node in [1, 2] {
        let other = listed_once(node, &names[..3], 3).await;
        match (&first, &other) {
            (Ok(a), Ok(b)) => {
                for (k, (protocol, _)) in w.targets.iter().enumerate() {
                    cases.eq(
                        &format!("{protocol}: node {} lists what node 1 does", node + 1),
                        &a[k],
                        &b[k],
                    );
                }
            }
            (_, Err(e)) => cases.check(
                &format!("each message listed once through node {}", node + 1),
                false,
                || e.clone(),
            ),
            _ => {}
        }
    }
    drain_until(
        &mut [&mut t_short],
        (DELAY as f64 + 5.0 - t0.elapsed().as_secs_f64()).max(1.5),
        |t| !t[0].with("short").is_empty(),
    )
    .await;
    cases.check(
        "the 4 s message delivered",
        !t_short.with("short").is_empty(),
        || "never delivered".to_string(),
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    let gone = loop {
        let rows = delay_list_all(0).await.unwrap_or_default();
        let left = entries_for(&rows, &short).len();
        if left == 0 || Instant::now() > deadline {
            break left == 0;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    cases.check(
        "the 4 s message is no longer listed once delivered",
        gone,
        || "still listed 3 s after its delivery".to_string(),
    );
    cancel_targets(&names).await;
    cases.end("admin_list_gives_every_waiting_message_on_every_node");
}

/// The list through node 1 with these parameters, twice until the two answers agree (another message
/// can fall due between two asks): the entries and `total_count`.
async fn steady(query: &[(&str, &str)]) -> Result<(Vec<Value>, Option<u64>), String> {
    let mut last = delay_list(0, query).await?;
    for _ in 0..5 {
        let again = delay_list(0, query).await?;
        if again == last {
            return Ok(again);
        }
        last = again;
    }
    Ok(last)
}

fn ids(rows: &[Value]) -> Vec<String> {
    rows.iter().map(|e| field(e, "id")).collect()
}

/// Eleven NATS messages left waiting, due 30 s apart, on subjects named so that their
/// order by name is their order by due time. With `sort_field=id&sort_by=asc`, a page (`page`, `limit`)
/// is the matching slice of the whole list: page 2 of 3, page 1, page 0 (the first page), no `limit`
/// and `limit=0` (10 entries), a page past the end (empty); `total_count` is the whole list's length.
/// Sorted by `due_time` the list rises with `sort_by=asc` and falls with `desc` and with no `sort_by`;
/// sorted by `target` ascending, the eleven come in their names' order.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn admin_list_pages_and_sorts_like_the_other_lists() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let base = fresh("ddsort");
    let subjects: Vec<String> = "abcdefghijk"
        .chars()
        .map(|c| format!("{base}-{c}"))
        .collect();
    let sub = nats(0).await;
    let mut taps: Vec<Tap> = Vec::new();
    for s in &subjects {
        taps.push(Tap::new(
            s,
            s,
            sub.subscribe(s.clone()).await.expect("subscribe"),
        ));
    }
    sub.flush().await.expect("flush");
    let pubs: Vec<(&async_nats::Client, String)> =
        subjects.iter().map(|s| (&sub, s.clone())).collect();
    {
        let mut refs: Vec<&mut Tap> = taps.iter_mut().collect();
        let missing = nats_warm(&pubs, &mut refs).await;
        cases.check("the subjects take messages", missing.is_empty(), || {
            format!("never warm: {missing:?}")
        });
    }
    for (i, s) in subjects.iter().enumerate() {
        let delay = (600 + 30 * i).to_string();
        let r = sub
            .publish_with_headers(
                s.clone(),
                nats_headers(&[("delay", &delay)]),
                bytes::Bytes::from("sorted"),
            )
            .await;
        cases.check(&format!("{s}: published"), r.is_ok(), || format!("{r:?}"));
    }
    sub.flush().await.expect("flush");
    let listed = listed_once(0, &subjects, 5).await;
    cases.check("the eleven are listed", listed.is_ok(), || {
        listed.clone().err().unwrap_or_default()
    });

    let by_id = [
        ("limit", "100000"),
        ("sort_field", "id"),
        ("sort_by", "asc"),
    ];
    match steady(&by_id).await {
        Ok((all, total)) => {
            let n = all.len();
            cases.check(
                "total_count is the whole list's length",
                total == Some(n as u64),
                || format!("total_count {total:?}, {n} entries"),
            );
            let all_ids = ids(&all);
            for (name, q, want) in [
                (
                    "page 2 of 3",
                    vec![("page", "2"), ("limit", "3")],
                    all_ids[3.min(n)..6.min(n)].to_vec(),
                ),
                (
                    "page 1 of 3",
                    vec![("page", "1"), ("limit", "3")],
                    all_ids[..3.min(n)].to_vec(),
                ),
                (
                    "page 0 of 3, the first page",
                    vec![("page", "0"), ("limit", "3")],
                    all_ids[..3.min(n)].to_vec(),
                ),
                (
                    "no limit: 10 entries",
                    vec![],
                    all_ids[..10.min(n)].to_vec(),
                ),
                (
                    "limit 0: 10 entries",
                    vec![("limit", "0")],
                    all_ids[..10.min(n)].to_vec(),
                ),
                (
                    "a page past the end",
                    vec![("page", "1000"), ("limit", "3")],
                    Vec::new(),
                ),
            ] {
                let mut query = vec![("sort_field", "id"), ("sort_by", "asc")];
                query.extend(q);
                match steady(&query).await {
                    Ok((rows, t)) => {
                        cases.eq(&format!("{name}: its entries"), &want, &ids(&rows));
                        cases.check(
                            &format!("{name}: total_count is the whole list's"),
                            t == Some(n as u64),
                            || format!("{t:?}, not {n}"),
                        );
                    }
                    Err(e) => cases.check(&format!("{name}: answered"), false, || e),
                }
            }
        }
        Err(e) => cases.check("the whole list sorted by id", false, || e),
    }
    for (name, by, rising) in [
        ("due_time asc", Some("asc"), true),
        ("due_time desc", Some("desc"), false),
        ("due_time, no sort_by", None, false),
    ] {
        let mut query = vec![("limit", "100000"), ("sort_field", "due_time")];
        if let Some(b) = by {
            query.push(("sort_by", b));
        }
        match steady(&query).await {
            Ok((rows, _)) => {
                let dues: Vec<f64> = rows
                    .iter()
                    .map(|e| due_secs(e).unwrap_or(f64::NAN))
                    .collect();
                let ordered = dues
                    .windows(2)
                    .all(|w| if rising { w[0] <= w[1] } else { w[0] >= w[1] });
                cases.check(&format!("{name}: the whole list in order"), ordered, || {
                    format!("{dues:?}")
                });
                let ours: Vec<String> = rows
                    .iter()
                    .map(|e| field(e, "target"))
                    .filter_map(|t| subjects.iter().find(|s| t.contains(s.as_str())).cloned())
                    .collect();
                let mut want = subjects.clone();
                if !rising {
                    want.reverse();
                }
                cases.eq(&format!("{name}: the eleven in order"), &want, &ours);
            }
            Err(e) => cases.check(&format!("{name}: answered"), false, || e),
        }
    }
    match steady(&[
        ("limit", "100000"),
        ("sort_field", "target"),
        ("sort_by", "asc"),
    ])
    .await
    {
        Ok((rows, _)) => {
            let ours: Vec<String> = rows
                .iter()
                .map(|e| field(e, "target"))
                .filter_map(|t| subjects.iter().find(|s| t.contains(s.as_str())).cloned())
                .collect();
            cases.eq(
                "target asc: the eleven in their names' order",
                &subjects,
                &ours,
            );
        }
        Err(e) => cases.check("target asc: answered", false, || e),
    }
    cancel_targets(&subjects).await;
    cases.end("admin_list_pages_and_sorts_like_the_other_lists");
}

/// A message of each protocol left waiting 6 s (NATS through node 1,
/// Kafka through node 2, AMQP through node 3), each cancelled by its `id` through a node other than the
/// one that accepted it. Each cancel succeeds; the message is no longer
/// listed and is never delivered, while a NATS message beside them that is not cancelled is. A second
/// cancel of the same id, a cancel of the delivered message's id, of an id never issued (a string and
/// a number), of an empty id, of a body without `id` and of a body that is not JSON each answer an
/// error (an HTTP error status or a non-zero `code`). An MQTT `$delayed/4/` message and
/// an mq9 `mq9-delay: 4` message that nobody cancels work as before (`mqtt_delayed_publish_as_before`,
/// `mq9_delay_header_as_before`).
/// Robustness: a NATS message delayed 3 s whose cancel is asked at its due time; the cancel gets an
/// answer and the message comes at most once.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn admin_cancel_stops_a_waiting_message_from_any_node() {
    wait_cluster().await;
    let mut cases = Cases::default();
    // First: an MQTT and an mq9 delayed message that nobody cancels work as before.
    let (m, q) = tokio::join!(
        mqtt_delayed_publish_as_before(),
        mq9_delay_header_as_before()
    );
    cases.absorb(m);
    cases.absorb(q);
    let (subject, topic, queue, kept) = (
        fresh("ddcn"),
        fresh("ddck"),
        fresh("ddca"),
        fresh("ddckeep"),
    );
    let sub = nats(0).await;
    let mut t_n = Tap::new(
        "NATS",
        &subject,
        sub.subscribe(subject.clone()).await.expect("subscribe"),
    );
    let mut t_kept = Tap::new(
        "not cancelled",
        &kept,
        sub.subscribe(kept.clone()).await.expect("subscribe"),
    );
    let race = fresh("ddcrace");
    let mut t_race = Tap::new(
        "cancel racing",
        &race,
        sub.subscribe(race.clone()).await.expect("subscribe"),
    );
    sub.flush().await.expect("flush");
    let missing = nats_warm(
        &[
            (&sub, subject.clone()),
            (&sub, kept.clone()),
            (&sub, race.clone()),
        ],
        &mut [&mut t_n, &mut t_kept, &mut t_race],
    )
    .await;
    cases.check(
        "the NATS subjects take messages",
        missing.is_empty(),
        || "never warm".to_string(),
    );
    let r = make_topic(1, &topic, "EngineRocksDB", "Kafka", 1).await;
    cases.check("the Kafka topic made", r.is_ok(), || format!("{r:?}"));
    tokio::time::sleep(Duration::from_secs(2)).await;
    let r = kafka_ready(1, &topic, &[0]).await;
    cases.check("the Kafka topic takes records", r.is_ok(), || {
        format!("{r:?}")
    });
    let (_c3, ch3) = amqp(2).await.expect("AMQP");
    let r = amqp_queue(&ch3, 2, &queue, "EngineRocksDB").await;
    cases.check("the AMQP queue made", r.is_ok(), || format!("{r:?}"));
    let r = amqp_warm(2, &queue).await;
    cases.check("the AMQP queue takes messages", r.is_ok(), || {
        format!("{r:?}")
    });
    tokio::time::sleep(Duration::from_secs(2)).await;

    let delay = 6u64;
    let s = delay.to_string();
    let t0 = Instant::now();
    let r = sub
        .publish_with_headers(
            subject.clone(),
            nats_headers(&[("delay", &s)]),
            bytes::Bytes::from("cancelled"),
        )
        .await;
    cases.check("NATS: published", r.is_ok(), || format!("{r:?}"));
    let r = sub
        .publish_with_headers(
            kept.clone(),
            nats_headers(&[("delay", &s)]),
            bytes::Bytes::from("kept"),
        )
        .await;
    cases.check("the message not cancelled: published", r.is_ok(), || {
        format!("{r:?}")
    });
    let r = sub
        .publish_with_headers(
            race.clone(),
            nats_headers(&[("delay", "3")]),
            bytes::Bytes::from("race"),
        )
        .await;
    cases.check(
        "the message whose cancel races its due time: published",
        r.is_ok(),
        || format!("{r:?}"),
    );
    sub.flush().await.expect("flush");
    let r = produce(1, &topic, 0, &[Out::delayed("cancelled", &s)], "all").await;
    cases.check("Kafka: written", r.is_ok(), || format!("{r:?}"));
    let props = BasicProperties::default().with_headers(table(&[("delay", long_string(&s))]));
    let r = amqp_publish(&ch3, "", &queue, b"cancelled", props).await;
    cases.check("AMQP: published", r.is_ok(), || format!("{r:?}"));

    // Each through a node other than the one that accepted it.
    let plan: [(&str, &String, usize); 3] = [
        ("NATS", &subject, 1),
        ("Kafka", &topic, 2),
        ("AMQP", &queue, 0),
    ];
    let targets: Vec<String> = plan
        .iter()
        .map(|(_, t, _)| (*t).clone())
        .chain([kept.clone()])
        .collect();
    let listed = listed_once(0, &targets, 3).await;
    let race_id = delay_list_all(1)
        .await
        .ok()
        .and_then(|rows| entries_for(&rows, &race).first().map(|e| e["id"].clone()));
    let mut cancelled_ids = Vec::new();
    match &listed {
        Ok(entries) => {
            for ((protocol, _, node), e) in plan.iter().zip(entries) {
                let (status, v) = cancel(*node, &e["id"]).await;
                cases.check(
                    &format!("{protocol}: cancelled through node {}", node + 1),
                    !is_error(status, &v),
                    || format!("HTTP {status}: {v}"),
                );
                cancelled_ids.push((*protocol, e["id"].clone()));
            }
        }
        Err(e) => cases.check("each message listed once", false, || e.clone()),
    }
    // Robustness: a cancel asked as the message falls due gets an answer, and the message comes at most once.
    until(t0, 3.0).await;
    if let Some(id) = race_id {
        let (status, v) = cancel(1, &id).await;
        cases.check("a cancel racing the due time answers", status != 0, || {
            format!("HTTP {status}: {v}")
        });
    }
    let rows = delay_list_all(0).await.unwrap_or_default();
    for (protocol, t, _) in &plan {
        let left = entries_for(&rows, t);
        cases.check(
            &format!("{protocol}: no longer listed"),
            left.is_empty(),
            || format!("{left:?}"),
        );
    }
    for (protocol, id) in &cancelled_ids {
        let (status, v) = cancel(0, id).await;
        cases.check(
            &format!("{protocol}: a second cancel answers an error"),
            is_error(status, &v),
            || format!("HTTP {status}: {v}"),
        );
    }
    for (name, body) in [
        ("an id never issued", json!({"id": fresh("no-such-")})),
        ("a number never issued", json!({"id": 987654321987u64})),
        ("an empty id", json!({"id": ""})),
        ("a body without id", json!({})),
    ] {
        let (status, v) =
            admin_call(1, "POST", "/cluster/delay-message/cancel", Some(body), &[]).await;
        cases.check(
            &format!("{name}: answers an error"),
            is_error(status, &v),
            || format!("HTTP {status}: {v}"),
        );
    }
    let (status, v) = admin_post_text(2, "/cluster/delay-message/cancel", "{\"id\":").await;
    cases.check(
        "a body that is not JSON: answers an error",
        is_error(status, &v),
        || format!("HTTP {status}: {v}"),
    );

    let d = delay as f64;
    drain_until(
        &mut [&mut t_n, &mut t_kept],
        d + 5.0 - t0.elapsed().as_secs_f64(),
        |t| !t[1].with("kept").is_empty(),
    )
    .await;
    until(t0, d + 5.0).await;
    drain(&mut [&mut t_n, &mut t_kept, &mut t_race], 1500).await;
    cases.check(
        "the message not cancelled is delivered",
        t_kept.with("kept").len() == 1,
        || format!("{} times", t_kept.with("kept").len()),
    );
    cases.check(
        "the message whose cancel raced its due time came at most once",
        t_race.with("race").len() <= 1,
        || format!("{} times", t_race.with("race").len()),
    );
    cases.check(
        "NATS: never delivered",
        t_n.with("cancelled").is_empty(),
        || format!("{} times", t_n.with("cancelled").len()),
    );
    let t = topic.clone();
    let recs = tokio::task::spawn_blocking(move || kafka_records(1, &t, &[0], 1000, 3))
        .await
        .expect("read");
    let delivered = recs
        .iter()
        .filter(|r| r.value.as_deref() == Some(b"cancelled"))
        .count();
    cases.check("Kafka: never delivered", delivered == 0, || {
        format!("{delivered} times")
    });
    let got = amqp_get_all(&ch3, &queue, 3).await;
    cases.check(
        "AMQP: never delivered",
        got.as_ref().is_ok_and(|g| g.is_empty()),
        || format!("{got:?}"),
    );
    if let Ok(entries) = &listed {
        let (status, v) = cancel(0, &entries[3]["id"]).await;
        cases.check(
            "a cancel of the delivered message's id answers an error",
            is_error(status, &v),
            || format!("HTTP {status}: {v}"),
        );
    }
    cases.end("admin_cancel_stops_a_waiting_message_from_any_node");
}

// What stays as it is: MQTT's `$delayed/` topics and mq9's `mq9-delay` header. These cases run inside
// the cancel test, where they are delayed messages that nobody cancelled.

/// MQTT's `$delayed/4/<topic>` works as before. The message is delivered on `/<topic>`,
/// once, no earlier than 1 s before the delay ends and no later than 5 s after it, with the four user
/// properties the repository's own `delay_publish_test.rs` asserts: `delay_message_flag` = `true`
/// first, then three whole numbers (received, target and saved times), the saved one not before the
/// target one.
async fn mqtt_delayed_publish_as_before() -> Cases {
    let mut cases = Cases::default();
    let name = fresh("ddmqtt");
    let sub = MqttSub::start(&format!("/{name}")).expect("MQTT subscriber");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let t0 = Instant::now();
    let topic = format!("$delayed/{DELAY}/{name}");
    let r = tokio::task::spawn_blocking(move || mqtt_publish(&topic, "m-delayed"))
        .await
        .expect("mqtt");
    cases.check(
        "MQTT $delayed/4, not cancelled: published",
        r.is_ok(),
        || format!("{r:?}"),
    );
    let d = DELAY as f64;
    let deadline = t0 + Duration::from_secs_f64(d + 5.0);
    while sub.got().is_empty() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let got: Vec<MMsg> = sub
        .got()
        .into_iter()
        .filter(|m| m.payload == "m-delayed")
        .collect();
    let at: Vec<f64> = got
        .iter()
        .map(|m| m.at.saturating_duration_since(t0).as_secs_f64())
        .collect();
    cases.check(
        "MQTT $delayed/4, not cancelled: delivered once, on time",
        at.len() == 1 && at[0] >= d - 1.0 && at[0] <= d + 5.0,
        || format!("received at {at:.2?} s"),
    );
    if let Some(m) = got.first() {
        cases.eq(
            "MQTT $delayed/4, not cancelled: delivered on /<topic>",
            &format!("/{name}"),
            &m.topic,
        );
        let p = &m.user_props;
        let ok = p.len() == 4
            && p[0] == ("delay_message_flag".to_string(), "true".to_string())
            && p[1..].iter().all(|(_, v)| v.parse::<i64>().is_ok())
            && p[3].1.parse::<i64>().ok() >= p[2].1.parse::<i64>().ok();
        cases.check(
            "MQTT $delayed/4, not cancelled: four user properties as before",
            ok,
            || format!("{p:?}"),
        );
    }
    sub.stop();
    cases
}

/// Mq9's `mq9-delay` header works as before. A message sent with `mq9-delay: 4` is not in
/// the mailbox 2.5 s later and is there once by 9 s; one sent with `mq9-delay: abc` is accepted and is in
/// the mailbox at once (mq9 ignores a value it cannot read).
async fn mq9_delay_header_as_before() -> Cases {
    let mut cases = Cases::default();
    let c = nats(0).await;
    let mail = match mq9_mailbox(&c).await {
        Ok(m) => m,
        Err(e) => {
            cases.check("mq9 mailbox made", false, || e);
            return cases;
        }
    };
    tokio::time::sleep(Duration::from_secs(3)).await;
    let t0 = Instant::now();
    let r = mq9_send(&c, &mail, &[("mq9-delay", &DELAY.to_string())], "m-later").await;
    cases.check(
        "mq9, not cancelled: delayed send accepted",
        r.as_ref()
            .is_ok_and(|v| v["error"].as_str().unwrap_or_default().is_empty()),
        || format!("{r:?}"),
    );
    let r = mq9_send(&c, &mail, &[("mq9-delay", "abc")], "m-now").await;
    cases.check(
        "mq9: send with mq9-delay abc accepted",
        r.as_ref()
            .is_ok_and(|v| v["error"].as_str().unwrap_or_default().is_empty()),
        || format!("{r:?}"),
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let early = mq9_payloads(&c, &mail).await;
    cases.check(
        "mq9: mq9-delay abc: in the mailbox at once",
        early
            .as_ref()
            .is_ok_and(|p| p.iter().filter(|x| *x == "m-now").count() == 1),
        || format!("{early:?}"),
    );
    let d = DELAY as f64;
    until(t0, d - 1.5).await;
    let before = mq9_payloads(&c, &mail).await;
    cases.check(
        "mq9, not cancelled: mq9-delay 4: not in the mailbox 2.5 s in",
        before
            .as_ref()
            .is_ok_and(|p| !p.iter().any(|x| x == "m-later")),
        || format!("{before:?}"),
    );
    let deadline = t0 + Duration::from_secs_f64(d + 5.0);
    let mut later = Ok(Vec::new());
    while Instant::now() < deadline {
        later = mq9_payloads(&c, &mail).await;
        if later
            .as_ref()
            .is_ok_and(|p| p.iter().any(|x| x == "m-later"))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    cases.check(
        "mq9, not cancelled: mq9-delay 4: in the mailbox once by 9 s",
        later
            .as_ref()
            .is_ok_and(|p| p.iter().filter(|x| *x == "m-later").count() == 1),
        || format!("{later:?}"),
    );
    cases
}

// The comparison tests. Each row has two targets made alike: the delayed message goes to one, and the
// same message without the `delay` header goes to the other at the moment the delay ends (a delayed message must come "as if
// it had been published at that moment"). The undelayed side runs through code the feature does not
// change. Around some rows, undelayed messages are written to both targets before, during and after the
// delay. Every row also checks that the delayed message came once, no earlier than 1 s before its
// time and no later than 10 s after it (15 s in the AMQP table, read by gets): a slower machine
// delivers and reads later, and the comparison is the tables' point (in the Kafka rows with undelayed
// records around the delay, the order against the one written 6 s after the due time still bounds the
// delivery itself). The NATS table reads on until every message has come. A message's `delay` header
// is left out of the comparison (the text leaves it free).

/// One case of a table: its name, whether it held, and what was seen when it did not.
type Outcome = (String, bool, String);

fn record(out: &mut Vec<Outcome>, case: String, ok: bool, detail: impl FnOnce() -> String) {
    let d = if ok { String::new() } else { detail() };
    let shown: String = d.chars().take(300).collect();
    println!(
        "{} {case}{}",
        if ok { "ok  " } else { "FAIL" },
        if ok {
            String::new()
        } else {
            format!(": {shown}")
        }
    );
    out.push((case, ok, d));
}

fn report(cases: &mut Cases, outcomes: Vec<Outcome>) {
    for (case, ok, detail) in outcomes {
        if !ok {
            cases.check(&case, false, || detail);
        }
    }
}

fn body(kind: &str) -> Vec<u8> {
    match kind {
        "empty" => Vec::new(),
        "1b" => b"x".to_vec(),
        "900k" => (0..921_600).map(|i| b'a' + (i % 26) as u8).collect(),
        "100k" => (0..102_400).map(|i| b'a' + (i % 26) as u8).collect(),
        "bin" => (0..=255u8).collect(),
        other => other.as_bytes().to_vec(),
    }
}

fn row_words(line: &str) -> Vec<&str> {
    line.split_whitespace().collect()
}

// ---------------------------------------------------------------------------------------------------------
// NATS

/// For NATS: body (empty; 1 byte; 900 KiB, under the 1 MiB `max_payload`); headers beside `delay`
/// (none; one; a repeated name with a mixed-case name); a reply subject (none; one); the subject's engine
/// (made through the admin API, 3 partitions); the subscriber's node (the publisher's, node 1; another,
/// node 2); undelayed messages around the delay (none; before, during and after). Every combination of
/// three values. Compared: the messages each subscriber received, as a set of (payload, header block
/// without `delay`, reply subject) (a set: the broker sends a subject's partitions in turn, not in
/// publish order).
const NATS_ROWS: &str = "
1b delay-only none EngineSegment same alone
1b delay-only reply EngineMemory other around
1b delay-only none EngineRocksDB other around
1b one none EngineMemory other alone
1b one reply EngineRocksDB same around
1b one reply EngineSegment other alone
1b repeated-mixed-case none EngineMemory same around
1b repeated-mixed-case reply EngineRocksDB other alone
1b repeated-mixed-case none EngineSegment other around
900k delay-only none EngineRocksDB same alone
900k delay-only reply EngineSegment same around
900k delay-only reply EngineMemory same alone
900k delay-only none EngineMemory other around
900k one none EngineSegment other around
900k one reply EngineRocksDB other alone
900k one reply EngineMemory same around
900k repeated-mixed-case none EngineSegment same alone
900k repeated-mixed-case reply EngineRocksDB same around
900k repeated-mixed-case reply EngineMemory other alone
empty delay-only none EngineSegment other alone
empty delay-only reply EngineRocksDB same around
empty delay-only reply EngineMemory other alone
empty one none EngineRocksDB same alone
empty one reply EngineSegment other around
empty one none EngineMemory same around
empty repeated-mixed-case none EngineRocksDB other alone
empty repeated-mixed-case reply EngineSegment same around
empty repeated-mixed-case none EngineMemory same alone
1b one none EngineSegment same around
";

struct NRow {
    name: String,
    body: Vec<u8>,
    headers: Vec<(&'static str, &'static str)>,
    reply: Option<String>,
    engine: String,
    pub_node: usize,
    sub_node: usize,
    around: bool,
}

fn nats_rows() -> Vec<NRow> {
    NATS_ROWS
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let w = row_words(l);
            let headers = match w[1] {
                "one" => vec![("x-a", "1")],
                "repeated-mixed-case" => vec![("x-a", "1"), ("x-a", "2"), ("X-B", "v")],
                _ => Vec::new(),
            };
            NRow {
                name: format!("NATS {}", w.join(" ")),
                body: body(w[0]),
                headers,
                reply: (w[2] == "reply").then(|| fresh("ddreply.")),
                engine: w[3].to_string(),
                pub_node: 0,
                sub_node: if w[4] == "other" { 1 } else { 0 },
                around: w[5] == "around",
            }
        })
        .collect()
}

/// A received message as compared: payload, headers without `delay`, reply subject.
fn nats_view(m: &NMsg) -> (Vec<u8>, NHeaders, Option<String>) {
    (
        m.payload.clone(),
        m.headers
            .iter()
            .filter(|(k, _)| !k.eq_ignore_ascii_case("delay"))
            .cloned()
            .collect(),
        m.reply.clone(),
    )
}

async fn nats_publish(
    c: &async_nats::Client,
    subject: &str,
    headers: &[(&str, &str)],
    reply: &Option<String>,
    payload: &[u8],
) -> Result<(), String> {
    let p = bytes::Bytes::from(payload.to_vec());
    let r = match (headers.is_empty(), reply) {
        (true, None) => c.publish(subject.to_string(), p).await,
        (true, Some(r)) => {
            c.publish_with_reply(subject.to_string(), r.clone(), p)
                .await
        }
        (false, None) => {
            c.publish_with_headers(subject.to_string(), nats_headers(headers), p)
                .await
        }
        (false, Some(r)) => {
            c.publish_with_reply_and_headers(
                subject.to_string(),
                r.clone(),
                nats_headers(headers),
                p,
            )
            .await
        }
    };
    r.map_err(|e| e.to_string())
}

async fn run_nats(rows: Vec<NRow>) -> Vec<Outcome> {
    let mut out = Vec::new();
    let names: Vec<(String, String)> = rows
        .iter()
        .map(|_| (fresh("ddsd"), fresh("ddsu")))
        .collect();
    let topics: Vec<(String, String, &str, u32)> = rows
        .iter()
        .zip(&names)
        .flat_map(|(r, (d, u))| {
            [
                (d.clone(), r.engine.clone(), "NATS", 3),
                (u.clone(), r.engine.clone(), "NATS", 3),
            ]
        })
        .collect();
    let failed = make_topics(0, &topics).await;
    record(
        &mut out,
        "NATS table: subjects made".to_string(),
        failed.is_empty(),
        || format!("{failed:?}"),
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    let mut subs = Vec::new();
    let mut pubs = Vec::new();
    for n in 0..3 {
        subs.push(nats(n).await);
        pubs.push(nats(n).await);
    }
    let mut taps: Vec<Tap> = Vec::new();
    for (r, (d, u)) in rows.iter().zip(&names) {
        taps.push(Tap::new(
            &format!("{} delayed", r.name),
            d,
            subs[r.sub_node]
                .subscribe(d.clone())
                .await
                .expect("subscribe"),
        ));
        taps.push(Tap::new(
            &format!("{} undelayed", r.name),
            u,
            subs[r.sub_node]
                .subscribe(u.clone())
                .await
                .expect("subscribe"),
        ));
    }
    for s in &subs {
        s.flush().await.expect("flush");
    }
    {
        let warm: Vec<(&async_nats::Client, String)> = rows
            .iter()
            .zip(&names)
            .flat_map(|(r, (d, u))| {
                [
                    (&pubs[r.pub_node], d.clone()),
                    (&pubs[r.pub_node], u.clone()),
                ]
            })
            .collect();
        let mut refs: Vec<&mut Tap> = taps.iter_mut().collect();
        let missing = nats_warm(&warm, &mut refs).await;
        record(
            &mut out,
            "NATS table: subjects take messages".to_string(),
            missing.is_empty(),
            || format!("never warm: {missing:?}"),
        );
    }
    let delay = DELAY.to_string();
    let t0 = Instant::now();
    let mut begun = Vec::new();
    for (r, (d, u)) in rows.iter().zip(&names) {
        let c = &pubs[r.pub_node];
        if r.around {
            let _ = nats_publish(c, d, &[], &None, b"w1").await;
            let _ = nats_publish(c, u, &[], &None, b"w1").await;
        }
        begun.push(t0.elapsed().as_secs_f64());
        let mut h = r.headers.clone();
        h.push(("delay", delay.as_str()));
        let p = nats_publish(c, d, &h, &r.reply, &r.body).await;
        if p.is_err() {
            record(&mut out, format!("{}: published", r.name), false, || {
                format!("{p:?}")
            });
        }
    }
    for c in &pubs {
        let _ = c.flush().await;
    }
    let written = t0.elapsed().as_secs_f64();
    let d_f = DELAY as f64;
    let mut stage = 0;
    // Read the subscriptions throughout; write the undelayed side and the messages around at their times.
    loop {
        let now = t0.elapsed().as_secs_f64();
        if stage == 0 && now >= 1.0 {
            for (r, (d, u)) in rows.iter().zip(&names).filter(|(r, _)| r.around) {
                let _ = nats_publish(&pubs[r.pub_node], d, &[], &None, b"w2").await;
                let _ = nats_publish(&pubs[r.pub_node], u, &[], &None, b"w2").await;
            }
            stage = 1;
        }
        if stage == 1 && now >= d_f {
            for (r, (_, u)) in rows.iter().zip(&names) {
                let _ = nats_publish(&pubs[r.pub_node], u, &r.headers, &r.reply, &r.body).await;
            }
            for c in &pubs {
                let _ = c.flush().await;
            }
            stage = 2;
        }
        if stage == 2 && now >= d_f + 5.0 {
            for (r, (d, u)) in rows.iter().zip(&names).filter(|(r, _)| r.around) {
                let _ = nats_publish(&pubs[r.pub_node], d, &[], &None, b"w3").await;
                let _ = nats_publish(&pubs[r.pub_node], u, &[], &None, b"w3").await;
            }
            for c in &pubs {
                let _ = c.flush().await;
            }
            stage = 3;
        }
        if stage == 3 && now >= d_f + 7.0 {
            break;
        }
        let mut refs: Vec<&mut Tap> = taps.iter_mut().collect();
        drain(&mut refs, 100).await;
    }
    // Then on, until each side holds all its messages (one, or four with those around), or 10 s past the
    // delay counted from when the publishes were written; then 1 s more for a second copy.
    {
        let want: Vec<usize> = rows.iter().map(|r| if r.around { 4 } else { 1 }).collect();
        let mut refs: Vec<&mut Tap> = taps.iter_mut().collect();
        let left = written + d_f + 10.5 - t0.elapsed().as_secs_f64();
        drain_until(&mut refs, left, |t| {
            want.iter()
                .enumerate()
                .all(|(i, w)| t[2 * i].real().len() >= *w && t[2 * i + 1].real().len() >= *w)
        })
        .await;
        drain(&mut refs, 1000).await;
    }
    println!(
        "NATS table: delayed side written {written:.1} s after t0; reading ended {:.1} s after t0",
        t0.elapsed().as_secs_f64()
    );
    let (mut both_empty, mut compared) = (0, 0);
    for (i, r) in rows.iter().enumerate() {
        let (td, tu) = (&taps[2 * i], &taps[2 * i + 1]);
        let at: Vec<f64> = td
            .real()
            .iter()
            .filter(|m| m.payload == r.body)
            .map(|m| m.at.saturating_duration_since(t0).as_secs_f64())
            .collect();
        // No earlier than 1 s before the delay ends counted from the row's publish (due times are whole seconds), and
        // no later than 10 s after it counted from when every publish was written.
        let (early, late) = (begun[i] + d_f - 1.0, written + d_f + 10.0);
        record(
            &mut out,
            format!("{}: delivered once, on time", r.name),
            at.len() == 1 && at[0] >= early && at[0] <= late,
            || format!("received at {at:.2?} s, its window {early:.2} to {late:.2} s"),
        );
        let mut dv: Vec<_> = td.real().into_iter().map(nats_view).collect();
        let mut uv: Vec<_> = tu.real().into_iter().map(nats_view).collect();
        dv.sort();
        uv.sort();
        if dv.is_empty() && uv.is_empty() {
            both_empty += 1;
        }
        compared += 1;
        let same = dv == uv;
        record(
            &mut out,
            format!("{}: as if published at its time", r.name),
            same,
            || {
                let short = |v: &Vec<(Vec<u8>, NHeaders, Option<String>)>| {
                    v.iter()
                        .map(|(p, h, r)| {
                            (
                                p.len(),
                                String::from_utf8_lossy(&p[..p.len().min(12)]).to_string(),
                                h.clone(),
                                r.clone(),
                            )
                        })
                        .collect::<Vec<_>>()
                };
                format!(
                    "delayed side {:?}, undelayed side {:?}",
                    short(&dv),
                    short(&uv)
                )
            },
        );
    }
    println!("NATS table: {compared} rows compared, {both_empty} with nothing on either side");
    out
}

// ---------------------------------------------------------------------------------------------------------
// Kafka

/// For Kafka: body (empty; 1 byte; 900 KiB); a key (none; one); headers beside `delay` (none; one; a
/// null value; a value that is not UTF-8); the topic's engine; the partition (1 partition, partition 0;
/// 3 partitions, partition 2); acks (0, 1, all); the reader's node (the producer's, node 1; another,
/// node 2); undelayed records around the delay (none; before, during and after). Every combination of
/// three values. Compared: every partition's records in offset order, each as (partition, key, value,
/// headers without `delay`), and each record's timestamp within 3 s of its twin's. One loosening: the
/// row's own record may carry its headers as published in place of its twin's. Currently an undelayed
/// record's null value comes back empty and bytes that are not UTF-8 as lossy UTF-8, so
/// for those two "remaining headers, should be unaltered" and "as though originally sent at the time of
/// delivery" give different answers, and either is right.
const KAFKA_ROWS: &str = "
1b key delay-only EngineSegment 1p0 0 same around
1b key non-utf8 EngineRocksDB 3p2 all other alone
1b key null-value EngineMemory 3p2 1 same alone
1b key one EngineMemory 1p0 all other around
1b none delay-only EngineSegment 3p2 1 other around
1b none non-utf8 EngineMemory 1p0 0 same alone
1b none null-value EngineRocksDB 1p0 all same around
1b none one EngineRocksDB 3p2 0 other alone
1b none delay-only EngineMemory 1p0 all other alone
1b key delay-only EngineRocksDB 1p0 1 other alone
1b none non-utf8 EngineSegment 3p2 all same around
1b key non-utf8 EngineRocksDB 1p0 1 same around
1b key null-value EngineSegment 1p0 0 other alone
1b none one EngineSegment 1p0 1 same alone
900k key delay-only EngineMemory 3p2 0 same around
900k key non-utf8 EngineSegment 1p0 all other alone
900k key null-value EngineRocksDB 3p2 all other around
900k key one EngineSegment 3p2 1 same around
900k none delay-only EngineRocksDB 1p0 0 same alone
900k none non-utf8 EngineMemory 3p2 1 other around
900k none null-value EngineSegment 3p2 0 same alone
900k none one EngineMemory 1p0 all same alone
900k key delay-only EngineSegment 3p2 all same alone
900k none delay-only EngineRocksDB 3p2 1 same around
900k key delay-only EngineRocksDB 1p0 0 other around
900k none non-utf8 EngineRocksDB 3p2 0 same around
900k none null-value EngineMemory 1p0 1 other around
900k key one EngineRocksDB 1p0 0 same around
900k key one EngineMemory 3p2 1 other alone
empty key delay-only EngineMemory 3p2 all other around
empty key non-utf8 EngineSegment 1p0 0 same alone
empty key null-value EngineRocksDB 1p0 1 other alone
empty key one EngineRocksDB 3p2 1 same around
empty none delay-only EngineRocksDB 1p0 all same alone
empty none non-utf8 EngineMemory 3p2 0 other around
empty none null-value EngineSegment 3p2 1 same around
empty none one EngineSegment 1p0 all other around
empty key delay-only EngineSegment 3p2 1 other alone
empty none delay-only EngineMemory 1p0 0 same alone
empty none non-utf8 EngineRocksDB 1p0 1 other alone
empty key non-utf8 EngineMemory 3p2 all same around
empty key null-value EngineMemory 3p2 0 other around
empty key null-value EngineMemory 1p0 all other alone
empty key one EngineMemory 1p0 0 other alone
empty key delay-only EngineMemory 1p0 1 same around
empty none null-value EngineRocksDB 1p0 0 same around
900k key non-utf8 EngineSegment 3p2 1 same around
1b key null-value EngineSegment 3p2 all other alone
1b key one EngineRocksDB 3p2 all same alone
900k key one EngineSegment 3p2 0 other alone
";

struct KRow {
    name: String,
    rec: Out,
    engine: String,
    parts: u32,
    partition: i32,
    acks: &'static str,
    pub_node: usize,
    read_node: usize,
    around: bool,
}

fn kafka_rows() -> Vec<KRow> {
    KAFKA_ROWS
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let w = row_words(l);
            let headers: Vec<KHeader> = match w[2] {
                "one" => vec![("x-a".to_string(), Some(b"1".to_vec()))],
                "null-value" => vec![("x-n".to_string(), None)],
                "non-utf8" => vec![("x-b".to_string(), Some(vec![0xff, 0xfe, 0x41]))],
                _ => Vec::new(),
            };
            let (parts, partition) = if w[4] == "3p2" { (3, 2) } else { (1, 0) };
            let acks = match w[5] {
                "0" => "0",
                "1" => "1",
                _ => "all",
            };
            KRow {
                name: format!("Kafka {}", w.join(" ")),
                rec: Out {
                    key: (w[1] == "key").then(|| b"k1".to_vec()),
                    headers,
                    value: body(w[0]),
                },
                engine: w[3].to_string(),
                parts,
                partition,
                acks,
                pub_node: 0,
                read_node: if w[6] == "other" { 1 } else { 0 },
                around: w[7] == "around",
            }
        })
        .collect()
}

/// One AMQP route of a comparison row: exchange, routing key and its queues.
type AmqpRoute = (String, String, Vec<String>);

/// A record as compared: partition, key, value, headers without `delay`.
type KafkaView = (i32, Option<Vec<u8>>, Option<Vec<u8>>, Vec<KHeader>);

fn kafka_view(r: &Rec) -> KafkaView {
    (
        r.partition,
        r.key.clone(),
        r.value.clone(),
        r.headers
            .iter()
            .filter(|(k, _)| !k.eq_ignore_ascii_case("delay"))
            .cloned()
            .collect(),
    )
}

fn is_w(r: &Rec) -> bool {
    matches!(
        r.value.as_deref(),
        Some(b"warm") | Some(b"w1") | Some(b"w2") | Some(b"w3")
    )
}

async fn run_kafka(rows: Vec<KRow>) -> Vec<Outcome> {
    let mut out = Vec::new();
    let started = Instant::now();
    let names: Vec<(String, String)> = rows
        .iter()
        .map(|_| (fresh("ddkd"), fresh("ddku")))
        .collect();
    let topics: Vec<(String, String, &str, u32)> = rows
        .iter()
        .zip(&names)
        .flat_map(|(r, (d, u))| {
            [
                (d.clone(), r.engine.clone(), "Kafka", r.parts),
                (u.clone(), r.engine.clone(), "Kafka", r.parts),
            ]
        })
        .collect();
    let failed = make_topics(0, &topics).await;
    record(
        &mut out,
        "Kafka table: topics made".to_string(),
        failed.is_empty(),
        || format!("{failed:?}"),
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    let jobs: Vec<(String, i32, usize)> = rows
        .iter()
        .zip(&names)
        .flat_map(|(r, (d, u))| {
            [
                (d.clone(), r.partition, r.pub_node),
                (u.clone(), r.partition, r.pub_node),
            ]
        })
        .collect();
    let mut not_ready = Vec::new();
    for chunk in jobs.chunks(25) {
        let done = futures::future::join_all(
            chunk
                .iter()
                .map(|(t, p, n)| kafka_ready(*n, t, ::std::slice::from_ref(p))),
        )
        .await;
        not_ready.extend(done.into_iter().filter_map(|r| r.err()));
    }
    record(
        &mut out,
        "Kafka table: topics take records".to_string(),
        not_ready.is_empty(),
        || format!("{not_ready:?}"),
    );
    println!(
        "Kafka table: topics ready {:.1} s after the start",
        started.elapsed().as_secs_f64()
    );
    let d_f = DELAY as f64;
    // Producers shared by every row: one for each (node, acks).
    let mut producers: ::std::collections::HashMap<
        (usize, &'static str),
        rdkafka::producer::FutureProducer,
    > = ::std::collections::HashMap::new();
    for r in &rows {
        for acks in [r.acks, "all"] {
            producers
                .entry((r.pub_node, acks))
                .or_insert_with(|| producer(r.pub_node, acks).expect("producer"));
        }
    }
    let read_nodes: Vec<usize> = (0..3)
        .filter(|n| rows.iter().any(|r| r.read_node == *n))
        .collect();
    let topics_of = |n: usize| -> Vec<(String, Vec<i32>)> {
        rows.iter()
            .zip(&names)
            .filter(|(r, _)| r.read_node == n)
            .flat_map(|(r, (d, u))| {
                [
                    (d.clone(), (0..r.parts as i32).collect::<Vec<i32>>()),
                    (u.clone(), (0..r.parts as i32).collect()),
                ]
            })
            .collect()
    };
    // One consumer for each node the rows read through, assigned every partition of their topics: it
    // gives the time each record is first read.
    let watch_secs = 1.5 + d_f + 14.0;
    let watches: Vec<_> = read_nodes
        .iter()
        .map(|n| kafka_watch_many(*n, topics_of(*n), watch_secs))
        .collect();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let delay = DELAY.to_string();
    let t0 = Instant::now();
    // Each row on its own timeline: w1 to both targets; the delayed record (its sending and acceptance
    // times kept); w2 to both; at acceptance + delay the same record without the header to the twin; 6 s
    // later w3 to both.
    let timelines = rows.iter().zip(&names).map(|(r, (d, u))| {
        let producers = &producers;
        let delay = delay.clone();
        async move {
            let mut fails = Vec::new();
            let all = &producers[&(r.pub_node, "all")];
            let mine = &producers[&(r.pub_node, r.acks)];
            let both = |w: &'static str| async move {
                let a = produce_with(all, d, r.partition, &[Out::value(w)]).await;
                let b = produce_with(all, u, r.partition, &[Out::value(w)]).await;
                [a, b]
                    .into_iter()
                    .filter_map(|x| x.err())
                    .map(|e| format!("{} ({w}): {e}", r.name))
                    .collect::<Vec<_>>()
            };
            if r.around {
                fails.extend(both("w1").await);
            }
            let mut rec = r.rec.clone();
            rec.headers
                .push(("delay".to_string(), Some(delay.as_bytes().to_vec())));
            let sent = epoch();
            if let Err(e) = produce_with(mine, d, r.partition, &[rec]).await {
                fails.push(format!("{} (delayed): {e}", r.name));
            }
            let accepted = epoch();
            if r.around {
                fails.extend(both("w2").await);
            }
            let wait = accepted + d_f - epoch();
            tokio::time::sleep(Duration::from_secs_f64(wait.max(0.0))).await;
            if let Err(e) = produce_with(mine, u, r.partition, std::slice::from_ref(&r.rec)).await {
                fails.push(format!("{} (undelayed): {e}", r.name));
            }
            if r.around {
                let wait = accepted + d_f + 6.0 - epoch();
                tokio::time::sleep(Duration::from_secs_f64(wait.max(0.0))).await;
                fails.extend(both("w3").await);
            }
            (fails, sent, accepted)
        }
    });
    let lines = futures::future::join_all(timelines).await;
    let fails: Vec<String> = lines.iter().flat_map(|(f, _, _)| f.clone()).collect();
    let slowest = lines.iter().map(|(_, s, a)| a - s).fold(0.0, f64::max);
    println!("Kafka table: writes done {:.1} s after t0; the slowest delayed record took {slowest:.2} s to be accepted", t0.elapsed().as_secs_f64());
    record(
        &mut out,
        "Kafka table: every write accepted".to_string(),
        fails.is_empty(),
        || fails.join("; "),
    );
    let mut arrivals: Vec<(String, Rec, f64)> = Vec::new();
    for w in watches {
        arrivals.extend(w.await.expect("watch"));
    }
    // The comparison reads every record afresh: every row's warm records, its w1, w2, w3, and D or U.
    let mut all: Vec<(String, Rec)> = Vec::new();
    for &n in &read_nodes {
        let topics = topics_of(n);
        let want: usize = rows
            .iter()
            .filter(|r| r.read_node == n)
            .map(|r| 2 * (2 + if r.around { 3 } else { 0 }))
            .sum();
        let read = tokio::task::spawn_blocking(move || kafka_read_many(n, &topics, want, 30.0))
            .await
            .expect("read");
        all.extend(read);
    }
    let of = |t: &str| -> Vec<(Rec, f64)> {
        all.iter()
            .filter(|(x, _)| x == t)
            .map(|(_, r)| (r.clone(), 0.0))
            .collect()
    };
    let seen: Vec<Vec<(Rec, f64)>> = names.iter().flat_map(|(d, u)| [of(d), of(u)]).collect();
    let (mut both_empty, mut compared) = (0, 0);
    for (i, r) in rows.iter().enumerate() {
        let (wd, wu) = (&seen[2 * i], &seen[2 * i + 1]);
        let (_, sent, accepted) = &lines[i];
        let at: Vec<f64> = arrivals
            .iter()
            .filter(|(t, x, _)| {
                *t == names[i].0 && !is_w(x) && x.value.as_deref() == Some(&r.rec.value[..])
            })
            .map(|(_, _, at)| at - sent)
            .collect();
        let window = accepted - sent;
        record(
            &mut out,
            format!("{}: delivered once, on time", r.name),
            at.len() == 1 && at[0] >= d_f - 1.0 && at[0] <= window + d_f + 10.0,
            || format!("read at {at:.2?} s after it was sent, accepted {window:.2} s after"),
        );
        let dr: Vec<&Rec> = wd
            .iter()
            .map(|(x, _)| x)
            .filter(|x| x.value.as_deref() != Some(b"warm"))
            .collect();
        let ur: Vec<&Rec> = wu
            .iter()
            .map(|(x, _)| x)
            .filter(|x| x.value.as_deref() != Some(b"warm"))
            .collect();
        let dv: Vec<_> = dr.iter().map(|x| kafka_view(x)).collect();
        let uv: Vec<_> = ur.iter().map(|x| kafka_view(x)).collect();
        if dv.is_empty() && uv.is_empty() {
            both_empty += 1;
        }
        compared += 1;
        // The undelayed side with the row's own record given its headers as published (the loosening above).
        let sent: Vec<KHeader> = r
            .rec
            .headers
            .iter()
            .filter(|(k, _)| !k.eq_ignore_ascii_case("delay"))
            .cloned()
            .collect();
        let uv_sent: Vec<_> = ur
            .iter()
            .map(|x| {
                let mut v = kafka_view(x);
                if !is_w(x) {
                    v.3 = sent.clone();
                }
                v
            })
            .collect();
        let same = dv == uv || dv == uv_sent;
        record(
            &mut out,
            format!("{}: as if produced at its time", r.name),
            same,
            || {
                let short = |v: &Vec<KafkaView>| {
                    v.iter()
                        .map(|(p, k, val, h)| {
                            (*p, k.clone(), val.as_ref().map(|x| x.len()), h.clone())
                        })
                        .collect::<Vec<_>>()
                };
                format!(
                    "delayed side {:?}, undelayed side {:?}",
                    short(&dv),
                    short(&uv)
                )
            },
        );
        if same {
            let scale = if ur
                .iter()
                .any(|x| x.timestamp.unwrap_or(0) > 100_000_000_000)
            {
                1000
            } else {
                1
            };
            let far: Vec<(Option<i64>, Option<i64>)> = dr
                .iter()
                .zip(&ur)
                .map(|(a, b)| (a.timestamp, b.timestamp))
                .filter(|(a, b)| {
                    matches!((a, b), (Some(x), Some(y)) if (x - y).abs() > 3 * scale)
                        || a.is_none() != b.is_none()
                })
                .collect();
            record(
                &mut out,
                format!("{}: timestamps as if produced at its time", r.name),
                far.is_empty(),
                || format!("pairs more than 3 s apart: {far:?}"),
            );
        }
    }
    println!("Kafka table: {compared} rows compared, {both_empty} with nothing on either side");
    out
}

// ---------------------------------------------------------------------------------------------------------
// AMQP

/// For AMQP: body (1 byte; 100 KiB; the 256 byte values). Not larger than 128 KiB and not empty: at the
/// pin a delivered body goes out as one frame whatever its size, also when empty, and the client closes
/// the connection on a frame over the frame_max of 128 KiB or on an empty one. Headers beside `delay` (none; a long string, a long int,
/// a long-long int, a double and a boolean); the basic properties (none; every one but `expiration` and
/// `user_id`); `delay` as a long string, a long int or a long-long int; the queue's engine; the route
/// (the default exchange; direct; fanout to two queues; topic; headers); the reader's node (the
/// publisher's, node 1; another, node 2). Every combination of three values. Compared: what `basic.get`
/// gives on each queue until it answers empty (at most 4), as (body, properties, headers without
/// `delay`, each header by its text: `header_text`). One message a queue: currently a queue's `basic.get` can give a message again when the
/// queue holds several.
const AMQP_ROWS: &str = "
1b delay-only all longlong EngineMemory default same
1b delay-only none string EngineSegment direct other
1b delay-only all long EngineRocksDB headers other
1b delay-only none longlong EngineRocksDB fanout2 same
1b delay-only all string EngineSegment topic same
1b typed all string EngineMemory fanout2 other
1b typed none long EngineMemory headers same
1b typed none longlong EngineRocksDB topic other
1b typed all long EngineSegment default other
1b typed all string EngineRocksDB direct same
1b typed none longlong EngineSegment default same
1b delay-only none long EngineMemory direct other
1b delay-only all long EngineSegment fanout2 same
1b delay-only all long EngineMemory topic other
1b delay-only all longlong EngineSegment direct other
1b typed all longlong EngineSegment headers same
1b delay-only none string EngineRocksDB default other
1b delay-only none string EngineMemory headers same
100k delay-only all longlong EngineRocksDB topic same
100k delay-only none long EngineMemory fanout2 other
100k delay-only all string EngineSegment headers other
100k delay-only none long EngineRocksDB default same
100k delay-only none longlong EngineMemory direct same
100k typed all long EngineRocksDB direct other
100k typed none string EngineSegment fanout2 same
100k typed none longlong EngineMemory headers other
100k typed all string EngineMemory default other
100k typed none long EngineSegment topic other
100k typed all longlong EngineRocksDB fanout2 other
100k typed none long EngineRocksDB headers same
100k typed none longlong EngineSegment direct same
100k typed all longlong EngineRocksDB default other
100k typed none string EngineRocksDB topic same
100k typed all string EngineMemory direct other
100k delay-only none long EngineMemory topic same
100k delay-only all string EngineSegment default same
bin delay-only all longlong EngineMemory headers other
bin delay-only none long EngineRocksDB direct same
bin delay-only none string EngineSegment topic other
bin delay-only all long EngineSegment default same
bin delay-only none string EngineMemory fanout2 same
bin typed all long EngineRocksDB fanout2 other
bin typed none longlong EngineMemory topic same
bin typed none string EngineSegment headers same
bin typed none long EngineMemory default other
bin typed all string EngineMemory direct other
bin typed all long EngineRocksDB topic same
bin delay-only all long EngineRocksDB headers other
bin typed none longlong EngineRocksDB default other
bin delay-only none longlong EngineSegment fanout2 other
bin typed none longlong EngineRocksDB direct other
bin typed none string EngineRocksDB headers same
bin delay-only all string EngineRocksDB default same
bin typed none long EngineSegment direct other
bin delay-only all long EngineSegment headers same
bin typed none longlong EngineMemory fanout2 same
100k delay-only none longlong EngineRocksDB headers same
100k delay-only none longlong EngineSegment topic other
1b typed all string EngineMemory topic other
1b delay-only all string EngineRocksDB fanout2 same
";

struct ARow {
    name: String,
    body: Vec<u8>,
    typed: bool,
    all_props: bool,
    delay: AMQPValue,
    engine: String,
    route: String,
    pub_node: usize,
    get_node: usize,
}

fn amqp_rows() -> Vec<ARow> {
    AMQP_ROWS
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let w = row_words(l);
            let delay = match w[3] {
                "long" => AMQPValue::LongInt(DELAY as i32),
                "longlong" => AMQPValue::LongLongInt(DELAY as i64),
                _ => long_string(&DELAY.to_string()),
            };
            ARow {
                name: format!("AMQP {}", w.join(" ")),
                body: body(w[0]),
                typed: w[1] == "typed",
                all_props: w[2] == "all",
                delay,
                engine: w[4].to_string(),
                route: w[5].to_string(),
                pub_node: 0,
                get_node: if w[6] == "other" { 1 } else { 0 },
            }
        })
        .collect()
}

/// The properties of a row's message, with the `delay` header when `delay` is given.
fn amqp_message_props(r: &ARow, delay: Option<&AMQPValue>) -> BasicProperties {
    let mut h: Vec<(&str, AMQPValue)> = Vec::new();
    if r.typed {
        h.extend([
            ("s", long_string("str")),
            ("i", AMQPValue::LongInt(5)),
            ("ll", AMQPValue::LongLongInt(7)),
            ("d", AMQPValue::Double(5.5)),
            ("b", AMQPValue::Boolean(true)),
        ]);
    }
    if r.route == "headers" {
        h.push(("r", long_string("1")));
    }
    if let Some(v) = delay {
        h.push(("delay", v.clone()));
    }
    let mut p = BasicProperties::default();
    if !h.is_empty() {
        p = p.with_headers(table(&h));
    }
    if r.all_props {
        p = p
            .with_content_type("text/plain".into())
            .with_content_encoding("utf-8".into())
            .with_delivery_mode(2)
            .with_priority(3)
            .with_correlation_id("c1".into())
            .with_reply_to("rq".into())
            .with_message_id("m1".into())
            .with_timestamp(1_700_000_000)
            .with_type("t1".into())
            .with_app_id("a1".into())
            .with_cluster_id("k1".into());
    }
    p
}

/// A row's route for one side: the exchange, the routing key, and its queues (made, bound and warmed).
/// Prints a step of a row's setup that took more than 3 s.
fn slow(row: &str, step: &str, since: Instant) {
    let secs = since.elapsed().as_secs_f64();
    if secs > 3.0 {
        println!("slow: {row}: {step} in {secs:.1} s");
    }
}

/// A row's queue names for one side: two for a fanout, one otherwise.
fn amqp_queue_names(r: &ARow) -> Vec<String> {
    (0..if r.route == "fanout2" { 2 } else { 1 })
        .map(|_| fresh("ddsq"))
        .collect()
}

/// A row's route for one side, on queues whose topics are made: the exchange, the routing key, and its
/// queues (declared, bound and warmed). `ch` is a channel to node 1.
async fn amqp_route(
    ch: &lapin::Channel,
    r: &ARow,
    queues: Vec<String>,
) -> Result<AmqpRoute, String> {
    let t = Instant::now();
    for q in &queues {
        ch.queue_declare(
            q,
            lapin::options::QueueDeclareOptions::default(),
            lapin::types::FieldTable::default(),
        )
        .await
        .map_err(|e| format!("declare {q}: {e}"))?;
    }
    slow(&r.name, "queues declared", t);
    let x = fresh("ddsx");
    let (exchange, key) = match r.route.as_str() {
        "default" => (String::new(), queues[0].clone()),
        "direct" => {
            amqp_exchange(ch, &x, lapin::ExchangeKind::Direct).await?;
            amqp_bind(
                ch,
                &queues[0],
                &x,
                "rk",
                lapin::types::FieldTable::default(),
            )
            .await?;
            (x, "rk".to_string())
        }
        "fanout2" => {
            amqp_exchange(ch, &x, lapin::ExchangeKind::Fanout).await?;
            for q in &queues {
                amqp_bind(ch, q, &x, "", lapin::types::FieldTable::default()).await?;
            }
            (x, String::new())
        }
        "topic" => {
            amqp_exchange(ch, &x, lapin::ExchangeKind::Topic).await?;
            amqp_bind(
                ch,
                &queues[0],
                &x,
                "a.*",
                lapin::types::FieldTable::default(),
            )
            .await?;
            (x, "a.b".to_string())
        }
        _ => {
            amqp_exchange(ch, &x, lapin::ExchangeKind::Headers).await?;
            amqp_bind(
                ch,
                &queues[0],
                &x,
                "",
                table(&[("x-match", long_string("any")), ("r", long_string("1"))]),
            )
            .await?;
            (x, String::new())
        }
    };
    let t = Instant::now();
    for q in &queues {
        amqp_warm(0, q).await?;
    }
    slow(&r.name, "queues warm", t);
    Ok((exchange, key, queues))
}

/// `basic.get` until empty (at most `max`), given up after 30 s.
async fn amqp_get_t(g: &mut AGetter, q: &str, max: usize) -> Result<Vec<AMsg>, String> {
    tokio::time::timeout(Duration::from_secs(30), g.get_all(q, max))
        .await
        .unwrap_or_else(|_| Err(format!("get on {q}: no answer in 30 s")))
}

/// Gets from `q` until it gives a message or `by` seconds after `t0` have passed, half a second apart:
/// currently a queue can give a message some seconds after it was accepted, under load. The first get is
/// the one the comparison takes when the message is already there.
async fn amqp_get_by(
    g: &mut AGetter,
    q: &str,
    max: usize,
    t0: Instant,
    by: f64,
) -> Result<Vec<AMsg>, String> {
    loop {
        let got = amqp_get_t(g, q, max).await?;
        if !got.is_empty() || t0.elapsed().as_secs_f64() >= by {
            return Ok(got);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// A publish, given up after 30 s.
async fn amqp_publish_t(
    ch: &lapin::Channel,
    x: &str,
    k: &str,
    body: &[u8],
    props: BasicProperties,
) -> Result<bool, String> {
    tokio::time::timeout(Duration::from_secs(30), amqp_publish(ch, x, k, body, props))
        .await
        .unwrap_or_else(|_| Err("publish: no answer in 30 s".to_string()))
}

async fn run_amqp(rows: Vec<ARow>) -> Vec<Outcome> {
    let mut out = Vec::new();
    let started = Instant::now();
    // Each row's two routes, made on channels of their own, ten rows at a time, each ten on a connection
    // of their own; a step that takes more than two minutes counts as failed.
    let mut routes: Vec<Option<(AmqpRoute, AmqpRoute)>> = Vec::new();
    let qnames: Vec<(Vec<String>, Vec<String>)> = rows
        .iter()
        .map(|r| (amqp_queue_names(r), amqp_queue_names(r)))
        .collect();
    let topics: Vec<(String, String, &str, u32)> = rows
        .iter()
        .zip(&qnames)
        .flat_map(|(r, (d, u))| {
            d.iter()
                .chain(u)
                .map(|q| (q.clone(), r.engine.clone(), "AMQP", 1))
                .collect::<Vec<_>>()
        })
        .collect();
    let failed = make_topics(0, &topics).await;
    println!(
        "AMQP table: {} queues' topics made {:.1} s after the start",
        topics.len(),
        started.elapsed().as_secs_f64()
    );
    record(
        &mut out,
        "AMQP table: queues' topics made".to_string(),
        failed.is_empty(),
        || format!("{failed:?}"),
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    let mut setup_conns = Vec::new();
    let mut next = 0;
    for chunk in rows.chunks(10) {
        let names_of_chunk = &qnames[next..next + chunk.len()];
        next += chunk.len();
        let (conn, _) = match amqp(0).await {
            Ok(c) => c,
            Err(e) => {
                for r in chunk {
                    record(&mut out, format!("{}: queues made", r.name), false, || {
                        format!("connection: {e:?}")
                    });
                    routes.push(None);
                }
                continue;
            }
        };
        let made =
            futures::future::join_all(chunk.iter().zip(names_of_chunk).map(|(r, (dq, uq))| {
                let conn = &conn;
                async move {
                    let steps = async {
                        let ch = conn
                            .create_channel()
                            .await
                            .map_err(|e| format!("channel: {e}"))?;
                        let d = amqp_route(&ch, r, dq.clone()).await?;
                        let u = amqp_route(&ch, r, uq.clone()).await?;
                        Ok::<_, String>((d, u))
                    };
                    tokio::time::timeout(Duration::from_secs(120), steps)
                        .await
                        .unwrap_or_else(|_| Err("not done in 120 s".to_string()))
                }
            }))
            .await;
        setup_conns.push(conn);
        println!(
            "AMQP table: rows to {} set up {:.1} s after the start",
            routes.len() + chunk.len(),
            started.elapsed().as_secs_f64()
        );
        for (r, m) in chunk.iter().zip(made) {
            if let Err(e) = &m {
                record(&mut out, format!("{}: queues made", r.name), false, || {
                    e.clone()
                });
            }
            routes.push(m.ok());
        }
    }
    // Currently an AMQP connection never reports a heartbeat, and the server drops it 180 s after it
    // opened: the connections that publish and get are opened now, after the setup.
    drop(setup_conns);
    let mut conns = Vec::new();
    for n in 0..3 {
        match amqp(n).await {
            Ok(c) => conns.push(c),
            Err(e) => {
                record(
                    &mut out,
                    "AMQP table: connections opened".to_string(),
                    false,
                    || format!("{e:?}"),
                );
                return out;
            }
        }
    }
    let mut pub_ch = Vec::new();
    for (c, _) in &conns {
        match tokio::time::timeout(Duration::from_secs(20), c.create_channel()).await {
            Ok(Ok(a)) => pub_ch.push(a),
            other => {
                record(
                    &mut out,
                    "AMQP table: channels opened".to_string(),
                    false,
                    || format!("{other:?}"),
                );
                return out;
            }
        }
    }
    // The gets go through connections of their own, opened again after an error (`AGetter`).
    let mut getters: Vec<AGetter> = (0..3).map(AGetter::new).collect();
    let d_f = DELAY as f64;
    let t0 = Instant::now();
    // The delayed side, row by row; beside it, each row's early get on each of its queues, 1.5 s after the
    // row's publish began. A get counts when it ends 1 s before the row's message may come (the publish's
    // start and the delay, less one second, as due times are whole seconds). Under load a get can end later: a message it gives is
    // then the delivered one, which the comparison takes (`kept`, the third of each row's `early`).
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(usize, f64)>();
    let publishing = async {
        let (mut begun, mut failed) = (Vec::new(), Vec::new());
        for (i, (r, route)) in rows.iter().zip(&routes).enumerate() {
            let b = t0.elapsed().as_secs_f64();
            begun.push(b);
            if let Some(((x, k, _), _)) = route {
                let _ = tx.send((i, b));
                let p = amqp_publish_t(
                    &pub_ch[r.pub_node],
                    x,
                    k,
                    &r.body,
                    amqp_message_props(r, Some(&r.delay)),
                )
                .await;
                if p.is_err() {
                    failed.push((i, format!("{p:?}")));
                }
            }
        }
        drop(tx);
        (begun, failed, t0.elapsed().as_secs_f64())
    };
    let getting = async {
        let mut early: Vec<(bool, Vec<AMsg>, Vec<Vec<AMsg>>)> = (0..rows.len())
            .map(|_| (false, Vec::new(), Vec::new()))
            .collect();
        let mut errors = Vec::new();
        while let Some((i, b)) = rx.recv().await {
            let Some(((_, _, qs), _)) = &routes[i] else {
                continue;
            };
            until(t0, b + d_f - 2.5).await;
            for q in qs {
                let mut after = Vec::new();
                match amqp_get_t(&mut getters[rows[i].get_node], q, 1).await {
                    Ok(g) if t0.elapsed().as_secs_f64() <= b + d_f - 1.0 => {
                        early[i].0 = true;
                        early[i].1.extend(g);
                    }
                    Ok(g) => after = g,
                    Err(e) => errors.push((i, e)),
                }
                early[i].2.push(after);
            }
        }
        (early, errors)
    };
    let ((begun, pub_failed, published), (early, get_errors)) = tokio::join!(publishing, getting);
    for (i, e) in pub_failed {
        record(
            &mut out,
            format!("{}: published", rows[i].name),
            false,
            || e,
        );
    }
    for (i, e) in get_errors {
        record(
            &mut out,
            format!("{}: early get answered", rows[i].name),
            false,
            || e,
        );
    }
    let early_checked = early.iter().filter(|(c, _, _)| *c).count();
    println!("AMQP table: delayed side published in {published:.1} s; early gets in time on {early_checked} of {} rows", rows.len());
    until(t0, d_f).await;
    for (r, route) in rows.iter().zip(&routes) {
        if let Some((_, (x, k, _))) = route {
            let p = amqp_publish_t(
                &pub_ch[r.pub_node],
                x,
                k,
                &r.body,
                amqp_message_props(r, None),
            )
            .await;
            if p.is_err() {
                record(
                    &mut out,
                    format!("{}: published without the header", r.name),
                    false,
                    || format!("{p:?}"),
                );
            }
        }
    }
    until(t0, d_f + 5.0).await;
    let (mut both_empty, mut compared) = (0, 0);
    for (i, ((r, route), (checked, e, kept))) in rows.iter().zip(&routes).zip(&early).enumerate() {
        let Some(((_, _, dq), (_, _, uq))) = route else {
            continue;
        };
        if *checked {
            record(
                &mut out,
                format!("{}: nothing given 1 s before its time", r.name),
                e.is_empty(),
                || format!("{} messages", e.len()),
            );
        }
        // As the Kafka table, a side not given yet is read again until 15 s after the row's time: the
        // comparison is the table's point.
        let by = begun[i] + d_f + 15.0;
        for (k, (a, b)) in dq.iter().zip(uq).enumerate() {
            let before = kept.get(k).cloned().unwrap_or_default();
            let dv = if before.is_empty() {
                amqp_get_by(&mut getters[r.get_node], a, 4, t0, by).await
            } else {
                amqp_get_t(&mut getters[r.get_node], a, 4)
                    .await
                    .map(|more| before.into_iter().chain(more).collect())
            };
            let uv = amqp_get_by(&mut getters[r.get_node], b, 4, t0, by).await;
            let (dv, uv) = match (dv, uv) {
                (Ok(dv), Ok(uv)) => (dv, uv),
                other => {
                    record(
                        &mut out,
                        format!("{}: queue {}: gets answered", r.name, k + 1),
                        false,
                        || format!("{other:?}"),
                    );
                    continue;
                }
            };
            if dv.is_empty() && uv.is_empty() {
                both_empty += 1;
            }
            compared += 1;
            record(
                &mut out,
                format!("{}: queue {}: given within 15 s of its time", r.name, k + 1),
                !dv.is_empty(),
                || "nothing".to_string(),
            );
            record(
                &mut out,
                format!("{}: queue {}: as if published at its time", r.name, k + 1),
                dv == uv,
                || {
                    let short = |v: &Vec<AMsg>| {
                        v.iter()
                            .map(|m| {
                                (
                                    m.body.len(),
                                    m.props
                                        .iter()
                                        .filter(|(_, x)| x != "None")
                                        .cloned()
                                        .collect::<Vec<_>>(),
                                )
                            })
                            .collect::<Vec<_>>()
                    };
                    format!(
                        "delayed side {:?}, undelayed side {:?}",
                        short(&dv),
                        short(&uv)
                    )
                },
            );
        }
    }
    println!("AMQP table: {compared} queues compared, {both_empty} with nothing on either side");
    out
}

/// For NATS: see `NATS_ROWS`.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn nats_delayed_message_arrives_as_if_published_then() {
    wait_cluster().await;
    let mut cases = Cases::default();
    report(&mut cases, run_nats(nats_rows()).await);
    cases.end("nats_delayed_message_arrives_as_if_published_then");
}

/// For Kafka: see `KAFKA_ROWS`.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn kafka_delayed_record_arrives_as_if_produced_then() {
    wait_cluster().await;
    let mut cases = Cases::default();
    report(&mut cases, run_kafka(kafka_rows()).await);
    cases.end("kafka_delayed_record_arrives_as_if_produced_then");
}

/// For AMQP: see `AMQP_ROWS`.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn amqp_delayed_message_arrives_as_if_published_then() {
    wait_cluster().await;
    let mut cases = Cases::default();
    report(&mut cases, run_amqp(amqp_rows()).await);
    cases.end("amqp_delayed_message_arrives_as_if_published_then");
}

/// For each of NATS, Kafka and AMQP, each of the nine pairs of the
/// publisher's node and the subscriber's, consumer's or reader's node: the delayed message comes once,
/// on time, as the same message published without the header at its time through the same two nodes.
/// The three protocols run side by side.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn delay_holds_whichever_node_publisher_and_consumers_use() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let pairs: Vec<(usize, usize)> = (0..3).flat_map(|p| (0..3).map(move |c| (p, c))).collect();
    let n: Vec<NRow> = pairs
        .iter()
        .map(|(p, c)| NRow {
            name: format!(
                "NATS published through node {}, received through node {}",
                p + 1,
                c + 1
            ),
            body: b"any-node".to_vec(),
            headers: vec![("x-a", "1")],
            reply: None,
            engine: "EngineRocksDB".to_string(),
            pub_node: *p,
            sub_node: *c,
            around: false,
        })
        .collect();
    let k: Vec<KRow> = pairs
        .iter()
        .map(|(p, c)| KRow {
            name: format!(
                "Kafka produced through node {}, read through node {}",
                p + 1,
                c + 1
            ),
            rec: Out {
                key: Some(b"k".to_vec()),
                headers: vec![("x-a".to_string(), Some(b"1".to_vec()))],
                value: b"any-node".to_vec(),
            },
            engine: "EngineRocksDB".to_string(),
            parts: 3,
            partition: 1,
            acks: "all",
            pub_node: *p,
            read_node: *c,
            around: false,
        })
        .collect();
    let a: Vec<ARow> = pairs
        .iter()
        .map(|(p, c)| ARow {
            name: format!(
                "AMQP published through node {}, got through node {}",
                p + 1,
                c + 1
            ),
            body: b"any-node".to_vec(),
            typed: false,
            all_props: false,
            delay: long_string(&DELAY.to_string()),
            engine: "EngineRocksDB".to_string(),
            route: "default".to_string(),
            pub_node: *p,
            get_node: *c,
        })
        .collect();
    let (on, ok, oa) = tokio::join!(run_nats(n), run_kafka(k), run_amqp(a));
    report(&mut cases, on);
    report(&mut cases, ok);
    report(&mut cases, oa);
    cases.end("delay_holds_whichever_node_publisher_and_consumers_use");
}

/// What becomes of the deleted targets' own messages is not defined, beyond doing no harm; the
/// other messages are "delivered once after the end of this period". An AMQP queue and a
/// Kafka topic are each deleted while a message delayed 4 s waits for it. A message delayed 8 s to a live
/// queue and a record delayed 8 s to a live topic, published beside them, are listed while they wait, are
/// held until their time and are then delivered once, no earlier than 1 s before their delay ends and no
/// later than 5 s after it; and every node answers. It runs alone and after every other test (see
/// `.config/nextest.toml`): a delay store that a deleted target stops would fail every test after it or beside it.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn target_deleted_under_a_waiting_message_harms_no_other() {
    wait_cluster().await;
    let mut cases = Cases::default();
    let (gone_q, live_q, gone_t, live_t) =
        (fresh("ddgq"), fresh("ddlq"), fresh("ddgt"), fresh("ddlt"));
    let (_conn, ch) = amqp(0).await.expect("AMQP");
    for q in [&gone_q, &live_q] {
        let r = amqp_queue(&ch, 0, q, "EngineRocksDB").await;
        cases.check(&format!("queue {q} made"), r.is_ok(), || format!("{r:?}"));
        let r = amqp_warm(0, q).await;
        cases.check(&format!("{q} takes messages"), r.is_ok(), || {
            format!("{r:?}")
        });
    }
    let topics = [&gone_t, &live_t];
    let made = futures::future::join_all(
        topics
            .iter()
            .map(|t| make_topic(0, t, "EngineRocksDB", "Kafka", 1)),
    )
    .await;
    for (t, r) in topics.iter().zip(&made) {
        cases.check(&format!("topic {t} made"), r.is_ok(), || format!("{r:?}"));
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let ready = futures::future::join_all(topics.iter().map(|t| kafka_ready(0, t, &[0]))).await;
    for (t, r) in topics.iter().zip(&ready) {
        cases.check(&format!("{t} takes records"), r.is_ok(), || {
            format!("{r:?}")
        });
    }
    let late = DELAY + 4;
    let d = late as f64;
    let watch = kafka_watch(0, live_t.clone(), vec![0], d + 5.0 + 3.0);
    tokio::time::sleep(Duration::from_millis(500)).await;

    let t0 = Instant::now();
    let t0e = epoch();
    let delay = |s: u64| {
        BasicProperties::default().with_headers(table(&[("delay", long_string(&s.to_string()))]))
    };
    let r = amqp_publish(&ch, "", &gone_q, b"gone", delay(DELAY)).await;
    cases.check(
        "to the queue that is then deleted: published",
        r.is_ok(),
        || format!("{r:?}"),
    );
    let r = produce(
        0,
        &gone_t,
        0,
        &[Out::delayed("gone", &DELAY.to_string())],
        "all",
    )
    .await;
    cases.check(
        "to the topic that is then deleted: written",
        r.is_ok(),
        || format!("{r:?}"),
    );
    let r = amqp_publish(&ch, "", &live_q, b"live", delay(late)).await;
    cases.check("to the live queue: published", r.is_ok(), || {
        format!("{r:?}")
    });
    let r = produce(
        0,
        &live_t,
        0,
        &[Out::delayed("live", &late.to_string())],
        "all",
    )
    .await;
    cases.check("to the live topic: written", r.is_ok(), || format!("{r:?}"));
    let r = ch
        .queue_delete(&gone_q, lapin::options::QueueDeleteOptions::default())
        .await;
    cases.check("the queue deleted", r.is_ok(), || format!("{r:?}"));
    let v = admin(
        0,
        "POST",
        "/cluster/topic/delete",
        Some(json!({"tenant": TENANT, "topic_name": gone_t})),
        &[],
    )
    .await;
    cases.check("the topic deleted", v["code"] == 0, || v.to_string());

    // The deleted targets' messages fall due at 4 s; the live ones wait until 8 s.
    until(t0, d - 2.5).await;
    let listed = listed_once(0, &[live_q.clone(), live_t.clone()], 2).await;
    cases.check(
        "the live queue's and topic's messages listed while they wait",
        listed.is_ok(),
        || listed.clone().err().unwrap_or_default(),
    );
    let got = amqp_get_all(&ch, &live_q, 1).await;
    cases.check(
        "the live queue gives nothing 1.5 s before its message is due",
        got.as_ref().is_ok_and(|g| g.is_empty()),
        || format!("{got:?}"),
    );
    let at = first_gets(&ch, std::slice::from_ref(&live_q), t0, d + 5.0).await;
    cases.check(
        "the live queue gives its message by 13 s",
        at[0].is_some_and(|x| x >= d - 1.0),
        || format!("first given at {:?} s", at[0]),
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let more = amqp_get_all(&ch, &live_q, 3).await;
    cases.check(
        "given once (the live queue is then empty)",
        more.as_ref().is_ok_and(|g| g.is_empty()),
        || format!("{more:?}"),
    );
    let w = watch.await.expect("watch");
    let read: Vec<f64> = w
        .iter()
        .filter(|(r, _)| r.value.as_deref() == Some(b"live"))
        .map(|(_, at)| at - t0e)
        .collect();
    cases.check(
        "the live topic's record read once, on time",
        read.len() == 1 && read[0] >= d - 1.0 && read[0] <= d + 5.0,
        || format!("read at {read:.2?} s"),
    );
    let alive = nodes_answer().await;
    cases.check("every node answers", alive.is_ok(), || {
        alive.clone().err().unwrap_or_default()
    });
    cancel_targets(&[gone_q, live_q, gone_t, live_t]).await;
    cases.end("target_deleted_under_a_waiting_message_harms_no_other");
}
