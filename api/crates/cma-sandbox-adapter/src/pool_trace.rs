//! What one fenced pool reconcile did at the provider.
//!
//! The trace lists every mutation the reconcile attempted, in order and
//! whatever its result, and the decision it reached for the pool object with
//! the values it read to reach it. A refusal is recorded where it is decided,
//! so a deleting pool, a greater fence and a written pool stay distinct.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pool_trace_spec.rs");

/// A provider mutation a reconcile attempted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderWrite {
    NetworkPolicyCreate,
    TemplateCreate,
    PoolCreate,
    PoolPatch,
}

impl ProviderWrite {
    // Rule — Report the exact stable journal label for the attempted mutation.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures write_label_rule(self, result)))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NetworkPolicyCreate => "networkpolicy_create",
            Self::TemplateCreate => "template_create",
            Self::PoolCreate => "pool_create",
            Self::PoolPatch => "pool_patch",
        }
    }
}

/// The reconcile's decision for the pool object.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PoolWriteDecision {
    /// The pool was being deleted; refused before its fence was read.
    RefusedDeleting { pool_uid: Option<String> },
    /// The pool carried a greater fence; refused before any pool write.
    RefusedStaleFence {
        pool_uid: Option<String>,
        held_fence: u64,
        observed_fence: u64,
    },
    /// The pool already carried this fence and target; nothing was written.
    Unchanged { pool_uid: Option<String> },
    /// The pool now carries this attempt's fence and target.
    Written { pool_uid: Option<String> },
}

impl PoolWriteDecision {
    /// The refusal an existing pool imposes on a write at `held_fence`, if
    /// any: a pool being deleted first, then a greater recorded fence.
    // Rule — Refuse deletion first, then a strictly higher observed fence, retaining the supplied evidence.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_write_refusal_rule(pool_uid, deleting, held_fence, observed_fence, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn refusal(
        pool_uid: Option<String>,
        deleting: bool,
        held_fence: u64,
        observed_fence: Option<u64>,
    ) -> Option<Self> {
        if deleting {
            return Some(Self::RefusedDeleting { pool_uid });
        }
        if let Some(observed_fence) = observed_fence {
            if observed_fence > held_fence {
                return Some(Self::RefusedStaleFence {
                    pool_uid,
                    held_fence,
                    observed_fence,
                });
            }
        }
        None
    }

    // Rule — Preserve the exact diagnostic label for each pool decision.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_decision_label_rule(self, result)))]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::RefusedDeleting { .. } => "refused_deleting",
            Self::RefusedStaleFence { .. } => "refused_stale_fence",
            Self::Unchanged { .. } => "unchanged",
            Self::Written { .. } => "written",
        }
    }

    /// The pool object's UID as the decision read it.
    // Rule — Retain the exact original UID, or its absence, across all pool decisions.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_decision_uid_rule(self, result)))]
    pub fn pool_uid(&self) -> Option<&str> {
        match self {
            Self::RefusedDeleting { pool_uid }
            | Self::RefusedStaleFence { pool_uid, .. }
            | Self::Unchanged { pool_uid }
            | Self::Written { pool_uid } => match pool_uid {
                Some(uid) => Some(uid.as_str()),
                None => None,
            },
        }
    }

    /// The fence the pool object carried, when the decision read one.
    // Rule — Retain the observed fence only when a greater fence refused the write.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_observed_fence_rule(self, result)))]
    pub fn observed_fence(&self) -> Option<u64> {
        match self {
            Self::RefusedStaleFence { observed_fence, .. } => Some(*observed_fence),
            _ => None,
        }
    }
}

/// The provider side of one fenced pool reconcile. An implementation that
/// cannot observe its provider leaves it empty.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PoolReconcileTrace {
    /// Every mutation attempted, in order, whatever its result.
    pub writes_attempted: Vec<ProviderWrite>,
    /// `None` when the reconcile ended before deciding the pool write.
    pub pool: Option<PoolWriteDecision>,
    /// NetworkPolicy, template or pool creates sent without a definitive
    /// answer: no response arrived, or the provider answered 408 or 5xx and
    /// may still apply it. Only the provider applying a create or refusing it
    /// outright (another 4xx) answers it; finding an object of the same name
    /// does not show which write created it.
    pub creates_unanswered: Vec<ProviderWrite>,
}

impl PoolReconcileTrace {
    /// Record `create` as attempted and unanswered, before it is sent.
    // Rule — Append the exact write to both journals and preserve the pool decision.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures pool_create_sent_rule(old(self), create, final(self))))]
    pub fn create_sent(&mut self, create: ProviderWrite) {
        self.writes_attempted.push(create);
        self.creates_unanswered.push(create);
    }

    /// Answer the `create` just sent when its own `result` is definitive.
    // formal: core — Project only the Kubernetes response evidence used to settle the outstanding send. | Kubernetes result boundary | Transport failures retain unanswered evidence. | pool_trace::PoolReconcileTrace::record_create_reply
    pub fn create_answered<T>(&mut self, create: ProviderWrite, result: &Result<T, kube::Error>) {
        let reply = match result {
            Ok(_) => PoolCreateReply::Success,
            Err(kube::Error::Api(status)) => PoolCreateReply::Status(status.code),
            Err(_) => PoolCreateReply::NoAnswer,
        };
        self.record_create_reply(create, reply);
    }

    // Rule — Remove exactly the last matching unanswered send after definitive evidence, preserving attempted writes and the pool decision.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures pool_create_reply_rule(old(self), create, reply, final(self))))]
    pub fn record_create_reply(&mut self, create: ProviderWrite, reply: PoolCreateReply) {
        let answered = match reply {
            PoolCreateReply::Success => true,
            PoolCreateReply::Status(code) => 400 <= code && code < 500 && code != 408,
            PoolCreateReply::NoAnswer => false,
        };
        let pending = self.creates_unanswered.len();
        if answered && pending > 0 {
            let last = self.creates_unanswered[pending - 1];
            let same_write = match (last, create) {
                (ProviderWrite::NetworkPolicyCreate, ProviderWrite::NetworkPolicyCreate)
                | (ProviderWrite::TemplateCreate, ProviderWrite::TemplateCreate)
                | (ProviderWrite::PoolCreate, ProviderWrite::PoolCreate)
                | (ProviderWrite::PoolPatch, ProviderWrite::PoolPatch) => true,
                _ => false,
            };
            if same_write {
                self.creates_unanswered.pop();
            }
        }
    }

    /// The attempted mutations as a comma-separated list, or `none`.
    // formal: blocked — Render the journal labels in order with their existing separator and empty label. | standard string join | The formatter consumes the checked labels through the iterator join boundary. | pool_trace_retains_attempt_order_and_unanswered_tail
    pub fn writes_label(&self) -> String {
        if self.writes_attempted.is_empty() {
            return "none".to_owned();
        }
        self.writes_attempted
            .iter()
            .map(|write| write.as_str())
            .collect::<Vec<_>>()
            .join(",")
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PoolCreateReply {
    Success,
    Status(u16),
    NoAnswer,
}
