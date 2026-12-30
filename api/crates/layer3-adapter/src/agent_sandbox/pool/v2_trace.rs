//! What one fenced pool reconcile did at the provider.
//!
//! The trace lists every mutation the reconcile attempted, in order and
//! whatever its result, and the decision it reached for the pool object with
//! the values it read to reach it. A refusal is recorded where it is decided,
//! so a deleting pool, a greater fence and a written pool stay distinct.

use cma_sandbox_adapter::{CreateDisposition, CreatePolicy};

use super::super::create_outcome;

/// A provider mutation a reconcile attempted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderWrite {
    NetworkPolicyCreate,
    TemplateCreate,
    PoolCreate,
    PoolPatch,
}

impl ProviderWrite {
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
    pub fn refusal(
        pool_uid: Option<String>,
        deleting: bool,
        held_fence: u64,
        observed_fence: Option<u64>,
    ) -> Option<Self> {
        if deleting {
            return Some(Self::RefusedDeleting { pool_uid });
        }
        observed_fence
            .filter(|observed| *observed > held_fence)
            .map(|observed_fence| Self::RefusedStaleFence {
                pool_uid,
                held_fence,
                observed_fence,
            })
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::RefusedDeleting { .. } => "refused_deleting",
            Self::RefusedStaleFence { .. } => "refused_stale_fence",
            Self::Unchanged { .. } => "unchanged",
            Self::Written { .. } => "written",
        }
    }

    /// The pool object's UID as the decision read it.
    pub fn pool_uid(&self) -> Option<&str> {
        match self {
            Self::RefusedDeleting { pool_uid }
            | Self::RefusedStaleFence { pool_uid, .. }
            | Self::Unchanged { pool_uid }
            | Self::Written { pool_uid } => pool_uid.as_deref(),
        }
    }

    /// The fence the pool object carried, when the decision read one.
    pub fn observed_fence(&self) -> Option<u64> {
        match self {
            Self::RefusedStaleFence { observed_fence, .. } => Some(*observed_fence),
            _ => None,
        }
    }
}

/// The provider side of one fenced pool reconcile. An implementation that
/// cannot observe its provider leaves it empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PoolReconcileTrace {
    /// Every mutation attempted, in order, whatever its result.
    pub writes_attempted: Vec<ProviderWrite>,
    /// `None` when the reconcile ended before deciding the pool write.
    pub pool: Option<PoolWriteDecision>,
    /// NetworkPolicy, template or pool creates sent without a definitive
    /// answer: no response arrived, or the provider answered 408 or 5xx and
    /// may still apply it. A receipt, definitive refusal or proved failed
    /// connect settles the create. Finding an object of the same name does
    /// not show which write created it.
    pub creates_unanswered: Vec<ProviderWrite>,
}

impl PoolReconcileTrace {
    /// Record `create` as attempted and unanswered, before it is sent.
    pub(crate) fn create_sent(&mut self, create: ProviderWrite) {
        self.writes_attempted.push(create);
        self.creates_unanswered.push(create);
    }

    /// Answer the `create` just sent when its own `result` is definitive.
    // formal: core — Use the pool Create outcome and settle the exact last attempted write. | cma_sandbox_adapter::create_disposition
    pub(crate) fn create_answered<T>(
        &mut self,
        create: ProviderWrite,
        result: &Result<T, kube::Error>,
    ) {
        let answered =
            create_outcome::outcome(CreatePolicy::Pool, result) != CreateDisposition::Unanswered;
        if answered && self.creates_unanswered.last() == Some(&create) {
            self.creates_unanswered.pop();
        }
    }

    /// The attempted mutations as a comma-separated list, or `none`.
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
