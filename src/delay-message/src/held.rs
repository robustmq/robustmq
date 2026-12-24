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

//! The delayed messages one node holds, kept in the admin list's order (due second, publish
//! order, id), so a page of the list costs its own length rather than a read of the whole
//! shared index. A page sorted by another field reads the set in place and copies only its own
//! rows.

use metadata_struct::delay_info::DelayMessageIndexInfo;
use std::cmp;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A message's place in the list: due second, publish order, id.
type ListKey = (u64, u64, String);

/// What the list shows of a held message, besides its place.
#[derive(Clone, Debug, PartialEq)]
struct HeldEntry {
    tenant: String,
    protocol: String,
    target: String,
    partition: Option<u32>,
}

#[derive(Default)]
struct Held {
    by_order: BTreeMap<ListKey, HeldEntry>,
    order_of: HashMap<String, (u64, u64)>,
}

/// A held message as the list reads it, borrowed from the set.
pub struct HeldView<'a> {
    pub id: &'a str,
    pub tenant: &'a str,
    /// Empty for an entry saved before the index named its protocol.
    pub protocol: &'a str,
    pub target: &'a str,
    pub partition: Option<u32>,
    pub due: u64,
    pub seq: u64,
}

type Slot<'a> = (&'a ListKey, &'a HeldEntry);

fn view<'a>((key, entry): Slot<'a>) -> HeldView<'a> {
    HeldView {
        id: &key.2,
        tenant: &entry.tenant,
        protocol: &entry.protocol,
        target: &entry.target,
        partition: entry.partition,
        due: key.0,
        seq: key.1,
    }
}

/// A held message with the fields the list shows and its place in it.
fn info((key, entry): Slot<'_>) -> DelayMessageIndexInfo {
    DelayMessageIndexInfo {
        unique_id: key.2.clone(),
        tenant: entry.tenant.clone(),
        target_topic_name: entry.target.clone(),
        target_timestamp: key.0,
        protocol: entry.protocol.clone(),
        partition: entry.partition,
        seq: key.1,
        ..Default::default()
    }
}

/// The first `first` slots in `order`, copied.
fn first_in_order(
    mut slots: Vec<Slot<'_>>,
    first: usize,
    order: impl Fn(&HeldView, &HeldView) -> cmp::Ordering,
) -> Vec<DelayMessageIndexInfo> {
    let by = |a: &Slot<'_>, b: &Slot<'_>| order(&view(*a), &view(*b));
    if first == 0 {
        return Vec::new();
    }
    if first < slots.len() {
        slots.select_nth_unstable_by(first - 1, by);
        slots.truncate(first);
    }
    slots.sort_by(by);
    slots.into_iter().map(info).collect()
}

/// Two numbers in the order of their decimal text ("10" before "9"), as the admin lists compare
/// fields.
pub fn cmp_as_text(a: u64, b: u64) -> cmp::Ordering {
    fn text(mut n: u64, buf: &mut [u8; 20]) -> &[u8] {
        let mut at = buf.len();
        loop {
            at -= 1;
            buf[at] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                return &buf[at..];
            }
        }
    }
    let (mut x, mut y) = ([0u8; 20], [0u8; 20]);
    text(a, &mut x).cmp(text(b, &mut y))
}

fn digits(n: u64) -> u32 {
    n.checked_ilog10().unwrap_or(0) + 1
}

/// The messages this node's queue holds: from the moment one is queued until it is delivered,
/// dropped or cancelled.
#[derive(Default)]
pub struct HeldMessages {
    held: Mutex<Held>,
    /// Set once recovery has queued every message this node held before it started.
    complete: AtomicBool,
    /// Set once a message saved before index entries named their holder is queued. Every node
    /// queues such a message, so one node's set can no longer be added to the others'.
    shared: AtomicBool,
}

impl HeldMessages {
    pub(crate) fn hold(&self, info: &DelayMessageIndexInfo) {
        self.hold_batch(std::slice::from_ref(info));
    }

    pub(crate) fn hold_batch(&self, infos: &[DelayMessageIndexInfo]) {
        if infos.iter().any(|info| info.holder.is_none()) {
            self.shared.store(true, Ordering::SeqCst);
        }
        let mut held = self.lock();
        for info in infos {
            let order = (info.target_timestamp, info.seq);
            let entry = HeldEntry {
                tenant: info.tenant.clone(),
                protocol: info.protocol.clone(),
                target: info.target_topic_name.clone(),
                partition: info.partition,
            };
            if let Some(old) = held.order_of.insert(info.unique_id.clone(), order) {
                held.by_order
                    .remove(&(old.0, old.1, info.unique_id.clone()));
            }
            held.by_order
                .insert((order.0, order.1, info.unique_id.clone()), entry);
        }
    }

    pub(crate) fn release(&self, unique_id: &str) {
        let mut held = self.lock();
        if let Some((due, seq)) = held.order_of.remove(unique_id) {
            held.by_order.remove(&(due, seq, unique_id.to_string()));
        }
    }

    /// Recovery has queued everything this node held: from now on the set is the whole of it.
    pub(crate) fn set_complete(&self) {
        self.complete.store(true, Ordering::SeqCst);
    }

    /// The first `first` held messages in list order (every one with `None`), and how many are
    /// held. Each carries the fields the list shows and its place in it. `None` while the set
    /// may lack some of what this node holds (recovery has not ended), or when a message is
    /// held by every node.
    pub fn list(&self, first: Option<usize>) -> Option<(Vec<DelayMessageIndexInfo>, usize)> {
        let held = self.read()?;
        let entries = held
            .by_order
            .iter()
            .take(first.unwrap_or(usize::MAX))
            .map(info)
            .collect();
        Some((entries, held.by_order.len()))
    }

    /// As `list`, by due second compared as text, the latest first with `descending`; each
    /// second's messages stay in publish order. While every held due second has as many digits
    /// as the others, text and number agree and only the page is read; otherwise every message.
    pub fn list_by_due(
        &self,
        first: Option<usize>,
        descending: bool,
    ) -> Option<(Vec<DelayMessageIndexInfo>, usize)> {
        let held = self.read()?;
        let total = held.by_order.len();
        let first = first.unwrap_or(usize::MAX);
        let alike = match (
            held.by_order.first_key_value(),
            held.by_order.last_key_value(),
        ) {
            (Some((earliest, _)), Some((latest, _))) => digits(earliest.0) == digits(latest.0),
            _ => true,
        };
        if !alike {
            let order = |a: &HeldView, b: &HeldView| {
                let by_due = cmp_as_text(a.due, b.due);
                let by_due = if descending { by_due.reverse() } else { by_due };
                by_due.then_with(|| (a.seq, a.id).cmp(&(b.seq, b.id)))
            };
            return Some((
                first_in_order(held.by_order.iter().collect(), first, order),
                total,
            ));
        }
        if !descending {
            let entries = held.by_order.iter().take(first).map(info).collect();
            return Some((entries, total));
        }
        // The latest second first: each second is gathered backwards, then turned round.
        let mut slots: Vec<Slot<'_>> = Vec::new();
        let mut second: Vec<Slot<'_>> = Vec::new();
        for slot in held.by_order.iter().rev() {
            if second.last().is_some_and(|last| last.0 .0 != slot.0 .0) {
                slots.extend(second.drain(..).rev());
                if slots.len() >= first {
                    break;
                }
            }
            second.push(slot);
        }
        slots.extend(second.drain(..).rev());
        slots.truncate(first);
        Some((slots.into_iter().map(info).collect(), total))
    }

    /// The first `first` held messages in `order` (every one with `None`), and how many are
    /// held. The set is read in place: only the messages returned are copied. `None` as `list`.
    pub fn list_by(
        &self,
        first: Option<usize>,
        order: impl Fn(&HeldView, &HeldView) -> cmp::Ordering,
    ) -> Option<(Vec<DelayMessageIndexInfo>, usize)> {
        let held = self.read()?;
        let entries = first_in_order(
            held.by_order.iter().collect(),
            first.unwrap_or(usize::MAX),
            order,
        );
        Some((entries, held.by_order.len()))
    }

    /// The set, unless it may lack some of what this node holds (see `list`).
    fn read(&self) -> Option<MutexGuard<'_, Held>> {
        if !self.complete.load(Ordering::SeqCst) || self.shared.load(Ordering::SeqCst) {
            return None;
        }
        Some(self.lock())
    }

    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: &str, due: u64, seq: u64) -> DelayMessageIndexInfo {
        DelayMessageIndexInfo {
            unique_id: id.to_string(),
            tenant: "default".to_string(),
            target_topic_name: format!("t-{id}"),
            target_timestamp: due,
            protocol: "kafka".to_string(),
            holder: Some(1),
            partition: Some(0),
            seq,
            ..Default::default()
        }
    }

    fn ids(list: &[DelayMessageIndexInfo]) -> Vec<&str> {
        list.iter().map(|i| i.unique_id.as_str()).collect()
    }

    #[test]
    fn lists_nothing_until_recovery_is_complete() {
        let held = HeldMessages::default();
        held.hold(&info("a", 10, 1));
        assert!(held.list(None).is_none());
        held.set_complete();
        let (list, total) = held.list(None).unwrap();
        assert_eq!(ids(&list), vec!["a"]);
        assert_eq!(total, 1);
    }

    #[test]
    fn lists_in_due_then_publish_order_and_counts_all() {
        let held = HeldMessages::default();
        held.set_complete();
        held.hold(&info("late", 30, 1));
        held.hold(&info("second", 20, 5));
        held.hold(&info("first", 20, 4));
        held.hold(&info("early", 10, 9));
        let (list, total) = held.list(Some(2)).unwrap();
        assert_eq!(ids(&list), vec!["early", "first"]);
        assert_eq!(total, 4);
        assert_eq!(list[1].target_topic_name, "t-first");
        assert_eq!(list[1].partition, Some(0));
        assert_eq!(list[1].protocol, "kafka");
        let (list, _) = held.list(None).unwrap();
        assert_eq!(ids(&list), vec!["early", "first", "second", "late"]);
    }

    #[test]
    fn release_and_hold_again_keep_one_entry_per_message() {
        let held = HeldMessages::default();
        held.set_complete();
        held.hold(&info("a", 10, 1));
        held.hold(&info("a", 40, 1));
        held.hold(&info("b", 20, 2));
        let (list, total) = held.list(None).unwrap();
        assert_eq!(ids(&list), vec!["b", "a"]);
        assert_eq!(total, 2);
        held.release("a");
        held.release("missing");
        let (list, total) = held.list(None).unwrap();
        assert_eq!(ids(&list), vec!["b"]);
        assert_eq!(total, 1);
    }

    /// Due second as text, then publish order and id: the order `list_by_due` gives.
    fn by_due_text(descending: bool) -> impl Fn(&HeldView, &HeldView) -> cmp::Ordering {
        move |a, b| {
            let by_due = cmp_as_text(a.due, b.due);
            let by_due = if descending { by_due.reverse() } else { by_due };
            by_due.then_with(|| (a.seq, a.id).cmp(&(b.seq, b.id)))
        }
    }

    #[test]
    fn lists_by_due_either_way_as_a_full_sort_does() {
        let held = HeldMessages::default();
        held.set_complete();
        for (i, due) in [30u64, 10, 20, 10, 30, 20, 10, 40].into_iter().enumerate() {
            held.hold(&info(&format!("m{i}"), due, 100 - i as u64));
        }
        for descending in [false, true] {
            let (all, total) = held.list_by(None, by_due_text(descending)).unwrap();
            assert_eq!(total, 8);
            for first in [
                None,
                Some(0),
                Some(1),
                Some(2),
                Some(3),
                Some(5),
                Some(8),
                Some(20),
            ] {
                let (page, total) = held.list_by_due(first, descending).unwrap();
                assert_eq!(total, 8);
                let want = &all[..first.unwrap_or(8).min(8)];
                assert_eq!(ids(&page), ids(want), "{descending} {first:?}");
            }
        }
        let (latest, _) = held.list_by_due(Some(4), true).unwrap();
        assert_eq!(ids(&latest), vec!["m7", "m4", "m0", "m5"]);
    }

    #[test]
    fn due_seconds_of_different_lengths_list_as_text() {
        let held = HeldMessages::default();
        held.set_complete();
        held.hold(&info("nine", 9, 1));
        held.hold(&info("ten", 10, 2));
        held.hold(&info("hundred", 100, 3));
        let (list, _) = held.list_by_due(None, false).unwrap();
        assert_eq!(ids(&list), vec!["ten", "hundred", "nine"]);
        let (list, _) = held.list_by_due(Some(2), true).unwrap();
        assert_eq!(ids(&list), vec!["nine", "hundred"]);
    }

    #[test]
    fn lists_the_first_in_any_order_and_counts_all() {
        let held = HeldMessages::default();
        held.set_complete();
        for i in 0..50u64 {
            held.hold(&info(&format!("m{:02}", (i * 7) % 50), 10 + i % 3, i));
        }
        let by_id_desc = |a: &HeldView, b: &HeldView| b.id.cmp(a.id);
        let (list, total) = held.list_by(Some(3), by_id_desc).unwrap();
        assert_eq!(ids(&list), vec!["m49", "m48", "m47"]);
        assert_eq!(total, 50);
        assert_eq!(list[0].target_topic_name, "t-m49");
        let (list, _) = held.list_by(None, by_id_desc).unwrap();
        assert_eq!(list.len(), 50);
        assert!(held.list_by(Some(0), by_id_desc).unwrap().0.is_empty());
    }

    #[test]
    fn numbers_compare_as_their_text() {
        assert_eq!(cmp_as_text(10, 9), cmp::Ordering::Less);
        assert_eq!(cmp_as_text(9, 10), cmp::Ordering::Greater);
        assert_eq!(cmp_as_text(0, 0), cmp::Ordering::Equal);
        assert_eq!(cmp_as_text(1, 10), cmp::Ordering::Less);
        assert_eq!(cmp_as_text(u64::MAX, 2), cmp::Ordering::Less);
        assert_eq!(cmp_as_text(123, 124), cmp::Ordering::Less);
    }

    #[test]
    fn a_message_without_a_holder_stops_the_list_from_memory() {
        let held = HeldMessages::default();
        held.set_complete();
        let mut old = info("old", 10, 0);
        old.holder = None;
        held.hold(&old);
        assert!(held.list(None).is_none());
        assert!(held.list_by_due(None, true).is_none());
        assert!(held.list_by(None, |a, b| a.id.cmp(b.id)).is_none());
    }
}
