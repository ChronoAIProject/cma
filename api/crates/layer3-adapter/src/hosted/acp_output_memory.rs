//! Own raw payload and queue-node reservations through their actual lifetime.

use std::collections::{LinkedList, VecDeque};
use std::sync::{Arc, OnceLock};

use crate::ingress_budget::diagnostic::text;
use crate::ingress_budget::{IngressBudget, IngressReservation};
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::{AdapterError, ConversationUpdate};

#[path = "retained_output_identity.rs"]
mod retained_output_identity;
use retained_output_identity::{session_id_refusal, SessionIdCheck};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::hosted) struct OutputCapability {
    version: u32,
    stream_id: uuid::Uuid,
}

impl OutputCapability {
    pub(in crate::hosted) fn validate(self) -> crate::Result<uuid::Uuid> {
        if self.version != 1 || self.stream_id.is_nil() {
            return Err(AdapterError::Rejected(text(
                "unsupported runtime output acknowledgement",
            )));
        }
        Ok(self.stream_id)
    }
}

pub(in crate::hosted) struct HeldOutput {
    pub(in crate::hosted) cursor: u64,
    pub(in crate::hosted) payload: Vec<u8>,
    pub(in crate::hosted) decoded: Option<crate::hosted::retained_json::JsonFrame>,
    /// Bootstrap RPCs must run now; their domain effect still owns this cursor.
    pub(in crate::hosted) prepared: Option<Option<ConversationUpdate>>,
    pub(in crate::hosted) sign_in: Option<crate::hosted::sign_in_retention::Admission>,
    pub(in crate::hosted) observation: Option<crate::RuntimeOutputUpdate>,
    // Last field: release only after the payload and queued node are gone.
    pub(in crate::hosted) _storage: Option<IngressReservation>,
}

impl HeldOutput {
    pub(in crate::hosted) fn frame(&self) -> Option<std::borrow::Cow<'_, serde_json::Value>> {
        match &self.decoded {
            Some(frame) => Some(std::borrow::Cow::Borrowed(frame)),
            None => serde_json::from_slice(&self.payload)
                .ok()
                .map(std::borrow::Cow::Owned),
        }
    }

    // formal: core — Project the JSON ID and report the proved refusal. | session_id_refusal
    pub(in crate::hosted) fn validate_session(
        &self,
        session: &str,
        boot_equal: Option<bool>,
    ) -> crate::Result<()> {
        let Some(frame) = self.frame() else {
            return Ok(());
        };
        let method = match frame.get("method").and_then(serde_json::Value::as_str) {
            Some("session/update") => "session/update",
            Some("session/request_permission") => "session/request_permission",
            _ => return Ok(()),
        };
        let id = match frame.pointer("/params/sessionId") {
            None => SessionIdCheck::Missing,
            Some(serde_json::Value::String(id)) => SessionIdCheck::String {
                matches_session: id == session,
            },
            Some(_) => SessionIdCheck::NonString,
        };
        if let Some(session_id_state) = session_id_refusal(id) {
            // receive_output checked the frame stream before holding it. ACP
            // carries no verified earlier-session or child-session lineage.
            tracing::error!(
                method,
                session_id_state,
                earlier_session_match = "unknown",
                child_session_match = "unknown",
                stream_equal = true,
                boot_equal = ?boot_equal,
                cursor = self.cursor,
                "retained output changed the original conversation identity"
            );
            return Err(AdapterError::Rejected(text(
                "retained output changed the original conversation identity",
            )));
        }
        Ok(())
    }
}

const PROCESS_BYTES: usize = 16 * 1024 * 1024;
// A linked node has two pointers plus its value. Include conservative layout
// allowance; this is requested storage accounting, not allocator/RSS telemetry.
const NODE_BYTES: usize = size_of::<HeldOutput>() + 2 * size_of::<usize>() + 128;

pub(super) fn process_budget(enabled: bool) -> Option<Arc<Semaphore>> {
    static BUDGET: OnceLock<Arc<Semaphore>> = OnceLock::new();
    enabled.then(|| {
        BUDGET
            .get_or_init(|| Arc::new(Semaphore::new(PROCESS_BYTES)))
            .clone()
    })
}

pub(super) fn reserve(
    budget: Option<&Arc<Semaphore>>,
    payload_bytes: usize,
    aggregate: Option<&IngressBudget>,
) -> crate::Result<Option<IngressReservation>> {
    let Some(budget) = budget else {
        return Ok(None);
    };
    let weight = payload_bytes.checked_add(NODE_BYTES).ok_or_else(capacity)?;
    IngressReservation::try_acquire(budget, aggregate, weight)
        .map(Some)
        .ok_or_else(capacity)
}

fn capacity() -> AdapterError {
    AdapterError::AtCapacity("retained raw output storage capacity exhausted".into())
}

// Independent node ownership avoids a drained VecDeque retaining uncharged
// capacity. The legacy queue keeps its original representation when disabled.
#[allow(clippy::linkedlist)]
pub(super) enum OutputQueue {
    Legacy(VecDeque<HeldOutput>),
    Bounded(LinkedList<HeldOutput>),
}

impl OutputQueue {
    pub(super) fn new(bounded: bool) -> Self {
        if bounded {
            Self::Bounded(LinkedList::new())
        } else {
            Self::Legacy(VecDeque::new())
        }
    }

    pub(super) fn push_back(&mut self, held: HeldOutput) {
        match self {
            Self::Legacy(queue) => queue.push_back(held),
            Self::Bounded(queue) => queue.push_back(held),
        }
    }

    pub(super) fn pop_front(&mut self) -> Option<HeldOutput> {
        match self {
            Self::Legacy(queue) => queue.pop_front(),
            Self::Bounded(queue) => queue.pop_front(),
        }
    }

    pub(super) fn try_for_each<E>(
        &self,
        visit: impl FnMut(&HeldOutput) -> Result<(), E>,
    ) -> Result<(), E> {
        match self {
            Self::Legacy(queue) => queue.iter().try_for_each(visit),
            Self::Bounded(queue) => queue.iter().try_for_each(visit),
        }
    }
}

impl Drop for OutputQueue {
    fn drop(&mut self) {
        // pop_front frees each linked allocation before returning its value;
        // only then may dropping that value release its payload reservation.
        while let Some(held) = self.pop_front() {
            drop(held);
        }
    }
}

#[cfg(test)]
#[path = "acp_output_memory_tests.rs"]
mod tests;
