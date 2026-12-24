//! Definitions that move to `cma-sandbox-ops`.

use super::*;

pub(super) const MAX_HELD_UPDATES: usize = 1024;

pub(super) const MAX_REQUEST_ID_LEN: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RuntimeUpdateAdmissionHint {
    pub sandbox_id: SandboxId,
    pub request_id: String,
}

#[derive(Default)]
pub(super) struct HeldUpdates {
    pub(super) queue: VecDeque<RuntimeUpdateAdmissionHint>,
    pub(super) seen: BTreeSet<(SandboxId, String)>,
}

pub(super) type OutboundKey = (String, SandboxId, String);

#[derive(Default)]
pub(crate) struct RuntimeUpdateHandoff {
    pub(super) held: Mutex<HeldUpdates>,
    pub(super) wake: Arc<Notify>,
    pub(super) outbound: Mutex<BTreeSet<OutboundKey>>,
}

impl RuntimeUpdateHandoff {
    pub(crate) fn wake(&self) -> Arc<Notify> {
        Arc::clone(&self.wake)
    }

    pub(crate) fn enqueue_local(&self, hint: RuntimeUpdateAdmissionHint) -> bool {
        if !valid_hint(&hint) {
            return false;
        }
        let key = (hint.sandbox_id.clone(), hint.request_id.clone());
        {
            let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            if held.seen.contains(&key) {
                drop(held);
                self.wake.notify_one();
                return true;
            }
            if held.queue.len() >= MAX_HELD_UPDATES {
                return false;
            }
            held.seen.insert(key);
            held.queue.push_back(hint);
        }
        self.wake.notify_one();
        true
    }

    pub(crate) fn drain(&self) -> Vec<RuntimeUpdateAdmissionHint> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.seen.clear();
        held.queue.drain(..).collect()
    }
}

pub(super) fn valid_hint(hint: &RuntimeUpdateAdmissionHint) -> bool {
    !hint.sandbox_id.as_str().is_empty()
        && !hint.request_id.is_empty()
        && hint.request_id.len() <= MAX_REQUEST_ID_LEN
        && !hint.request_id.chars().any(char::is_control)
}
