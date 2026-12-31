//! What one fenced pool reconcile did at the provider.
//!
//! The trace lists every mutation the reconcile attempted, in order and
//! whatever its result, and the decision it reached for the pool object with
//! the values it read to reach it. A refusal is recorded where it is decided,
//! so a deleting pool, a greater fence and a written pool stay distinct.

use crate::CreateDisposition;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("v2_trace_spec.rs");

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
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures pool_write_refusal_rule(pool_uid, deleting, held_fence, observed_fence, result)
    ))]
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
        match observed_fence {
            Some(observed_fence) if observed_fence > held_fence => Some(Self::RefusedStaleFence {
                pool_uid,
                held_fence,
                observed_fence,
            }),
            _ => None,
        }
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
    /// may still apply it. A receipt, definitive refusal or proved failed
    /// connect settles the create. Finding an object of the same name does
    /// not show which write created it.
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

    /// Answer only the last outstanding Create, using its classified response.
    // formal: core — Apply the exact Create settlement rule to this trace's outstanding writes. | agent_sandbox::pool::v2_trace::settle_pool_create
    pub fn create_answered(&mut self, create: ProviderWrite, disposition: CreateDisposition) {
        settle_pool_create(&mut self.creates_unanswered, create, disposition);
    }

    // Rule — Render every attempted provider write in order, separated by commas.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_trace_rendering_rule(self.writes_attempted@, result@)))]
    pub fn writes_label(&self) -> String {
        let writes = &self.writes_attempted;
        if writes.is_empty() {
            return "none".to_owned();
        }
        let mut output = String::new();
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= writes.len(),
                output@ == pool_trace_labels(writes@, index as int),
            decreases writes.len() - index,
        ))]
        for index in 0..writes.len() {
            #[cfg(verus_keep_ghost)]
            let previous: Ghost<Seq<char>> = verus_exec_expr!(Ghost(output@));
            if index > 0 {
                output.push_str(",");
            }
            let label = writes[index].as_str();
            output.push_str(label);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                reveal_strlit(",");
                assert(","@ =~= seq![',']);
                reveal_with_fuel(pool_trace_labels, 2);
                assert(label@ == pool_provider_label(writes@[index as int]));
                if index == 0 {
                    assert(previous@ =~= Seq::<char>::empty());
                } else {
                    assert(previous@ == pool_trace_labels(writes@, index as int));
                }
                assert(output@ =~= pool_trace_labels(writes@, index as int + 1));
            }
        }
        output
    }
}

// Rule — Remove only the last outstanding Create when its own response is definitive.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures pool_create_trace_rule(old(pending)@, create, disposition, final(pending)@)
))]
pub fn settle_pool_create(
    pending: &mut Vec<ProviderWrite>,
    create: ProviderWrite,
    disposition: CreateDisposition,
) {
    if matches!(disposition, CreateDisposition::Unanswered) || pending.is_empty() {
        return;
    }
    let last = pending[pending.len() - 1];
    if matches!(
        (last, create),
        (
            ProviderWrite::NetworkPolicyCreate,
            ProviderWrite::NetworkPolicyCreate
        ) | (ProviderWrite::TemplateCreate, ProviderWrite::TemplateCreate)
            | (ProviderWrite::PoolCreate, ProviderWrite::PoolCreate)
            | (ProviderWrite::PoolPatch, ProviderWrite::PoolPatch)
    ) {
        pending.pop();
    }
}
