use std::collections::{LinkedList, VecDeque};

// Independent node ownership avoids a drained VecDeque retaining uncharged
// capacity. The legacy queue keeps its original representation when disabled.
#[allow(clippy::linkedlist)]
enum Slots<T> {
    Legacy(VecDeque<T>),
    Bounded(LinkedList<T>),
}

/// Unlink each retained frame before returning the reservation it owns.
pub struct OutputQueue<T>(Slots<T>);

impl<T> OutputQueue<T> {
    // formal: blocked — Choose the linked allocation only for bounded delivery. | Standard collections | A removed node does not leave retained queue capacity. | acp_evidence_tests::queue_releases_in_delivery_order
    pub fn new(bounded: bool) -> Self {
        Self(if bounded {
            Slots::Bounded(LinkedList::new())
        } else {
            Slots::Legacy(VecDeque::new())
        })
    }

    // formal: no decision — Preserve the original output memory projection or storage operation in push_back.
    pub fn push_back(&mut self, held: T) {
        match &mut self.0 {
            Slots::Legacy(queue) => queue.push_back(held),
            Slots::Bounded(queue) => queue.push_back(held),
        }
    }

    // formal: no decision — Preserve the original output memory projection or storage operation in pop_front.
    pub fn pop_front(&mut self) -> Option<T> {
        match &mut self.0 {
            Slots::Legacy(queue) => queue.pop_front(),
            Slots::Bounded(queue) => queue.pop_front(),
        }
    }

    // formal: no decision — Preserve the original output memory projection or storage operation in try_for_each.
    pub fn try_for_each<E>(&self, visit: impl FnMut(&T) -> Result<(), E>) -> Result<(), E> {
        match &self.0 {
            Slots::Legacy(queue) => queue.iter().try_for_each(visit),
            Slots::Bounded(queue) => queue.iter().try_for_each(visit),
        }
    }
}

impl<T> Drop for OutputQueue<T> {
    // formal: blocked — Release retained ownership only after unlinking the exact delivered node. | Rust queue and node allocation | Release retained ownership only after unlinking the exact delivered node. | acp_evidence_tests::queue_releases_in_delivery_order
    fn drop(&mut self) {
        // pop_front frees each linked allocation before returning its value;
        // only then may dropping that value release its payload reservation.
        while let Some(held) = self.pop_front() {
            drop(held);
        }
    }
}
