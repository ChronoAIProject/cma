//! Decide the retained binding page and transactional fence outcomes.
use super::binding_key_rules::unique_index;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_fence_rules_spec.rs");

// Rule — Only a page limit from one to two hundred can be sent to MongoDB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_page_limit_rule(limit, result)))]
pub fn binding_page_limit(limit: u16) -> Result<i64, &'static str> {
    if (1..=200).contains(&limit) {
        Ok(i64::from(limit))
    } else {
        Err("binding page limit must be between 1 and 200")
    }
}

/// The retained record family being scanned for pending work.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PendingBindingRecords {
    Bindings,
    Conversations,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PendingBindingFilter {
    PendingOrRecoverable,
    PendingOnly,
}

// Rule — A valid pending scan includes recoverable failures only for bindings and preserves the optional cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pending_binding_page_rule(records, after, limit, result),
))]
pub fn pending_binding_page_inputs(
    records: PendingBindingRecords,
    after: Option<&str>,
    limit: u16,
) -> Result<(PendingBindingFilter, Option<&str>, i64), &'static str> {
    match binding_page_limit(limit) {
        Ok(limit) => {
            let filter = match records {
                PendingBindingRecords::Bindings => PendingBindingFilter::PendingOrRecoverable,
                PendingBindingRecords::Conversations => PendingBindingFilter::PendingOnly,
            };
            Ok((filter, after, limit))
        }
        Err(reason) => Err(reason),
    }
}

// Rule — A retained parent fence authorizes readback only for exactly one matched row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_fence_match_rule(matched, result)))]
pub fn binding_fence_matched(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparationAuthority<'a> {
    pub owner: &'a str,
    pub manager: &'a str,
    pub generation: u64,
    pub revision: u64,
}

// Rule — Preparing a retired binding requires the exact owner, manager, generation and revision that were admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures preparation_authority_rule(observed, intent, matches),
))]
pub fn preparation_authority_matches(
    observed: PreparationAuthority<'_>,
    intent: PreparationAuthority<'_>,
) -> bool {
    observed.owner == intent.owner
        && observed.manager == intent.manager
        && observed.generation == intent.generation
        && observed.revision == intent.revision
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparationParentFence<'a> {
    pub id: &'a str,
    pub revision: u64,
    pub channel_reuse_cleanup_exists: bool,
    pub workspace_cleanup_admission_exists: bool,
    pub increment: i64,
}

// Rule — Fence the observed parent revision with one increment of its preparation counter.
#[cfg_attr(verus_keep_ghost, verus_spec(fence =>
    ensures preparation_parent_fence_rule(id, revision, fence),
))]
pub fn preparation_parent_fence<'a>(id: &'a str, revision: u64) -> PreparationParentFence<'a> {
    PreparationParentFence {
        id,
        revision,
        channel_reuse_cleanup_exists: false,
        workspace_cleanup_admission_exists: false,
        increment: 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ConversationAdmissionState {
    Provisioning,
    Ready,
    Failed,
    Retiring,
    Retired,
}

// Rule — Apply fresh admission to an unoccupied insert in Provisioning or Ready.
#[cfg_attr(verus_keep_ghost, verus_spec(required =>
    ensures conversation_fresh_admission_rule(expected, found, state, required),
))]
pub fn conversation_fresh_admission(
    expected: Option<u64>,
    found: bool,
    state: ConversationAdmissionState,
) -> bool {
    expected.is_none()
        && !found
        && matches!(
            state,
            ConversationAdmissionState::Provisioning | ConversationAdmissionState::Ready
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ConversationWrite {
    Insert,
    Replace(u64),
}

// Rule — Insert when no revision was supplied. Otherwise fence the replacement by that exact revision.
#[cfg_attr(verus_keep_ghost, verus_spec(write =>
    ensures conversation_write_revision_rule(expected, write),
))]
pub fn conversation_write_revision(expected: Option<u64>) -> ConversationWrite {
    match expected {
        None => ConversationWrite::Insert,
        Some(revision) => ConversationWrite::Replace(revision),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingSavePlan<'a> {
    Insert(&'a str),
    Update {
        revision: i64,
        previous_key: &'a str,
        next_key: &'a str,
    },
    Conflict,
}

// Rule — An insert retains only the new key. A revision-fenced update requires the prior key and retains it before the new key.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures binding_save_plan_rule(expected, previous, next, plan),
))]
pub fn binding_save_plan<'a>(
    expected: Option<i64>,
    previous: Option<&'a str>,
    next: &'a str,
) -> BindingSavePlan<'a> {
    match (expected, previous) {
        (None, _) => BindingSavePlan::Insert(next),
        (Some(revision), Some(previous_key)) => BindingSavePlan::Update {
            revision,
            previous_key,
            next_key: next,
        },
        (Some(_), None) => BindingSavePlan::Conflict,
    }
}

// Rule — Capture the first parent, keep equal readbacks and refuse unequal readbacks.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retain_recovery_authority_rule(*old(retained), observed, matches_prior, *final(retained), result),
))]
pub fn retain_recovery_authority<T>(
    retained: &mut Option<T>,
    observed: T,
    matches_prior: bool,
) -> Result<(), &'static str> {
    if retained.is_none() {
        *retained = Some(observed);
    } else if !matches_prior {
        return Err("binding recovery authority changed or is busy");
    }
    Ok(())
}

/// Successful startup observations required by the binding collections.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default)]
pub struct BindingSafety {
    keys: bool,
    associations: bool,
    preparations: bool,
}

impl BindingSafety {
    // Rule — Record the exact named capability while retaining all previous observations.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures binding_index_observation_rule(binding_safety_flags(*old(self)), name, binding_safety_flags(*final(self))),
    ))]
    pub fn observe(&mut self, name: Option<&str>) {
        use super::audit::field_matches;

        self.keys = self.keys || field_matches(name, Some("record.key_sha256_1"));
        self.associations =
            self.associations || field_matches(name, Some("binding_generation_agent"));
        self.preparations =
            self.preparations || field_matches(name, Some("binding_id_1_generation_1"));
    }

    // formal: no decision — Return the retained key-index observation.
    pub fn keys_verified(self) -> bool {
        self.keys
    }

    // formal: no decision — Return the retained association-index observation.
    pub fn associations_verified(self) -> bool {
        self.associations
    }
}

// Rule — Authorize the key operation exactly when its own index was observed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_key_index_rule(state, result)))]
pub fn check_key_index(state: BindingSafety) -> Result<(), &'static str> {
    unique_index(state.keys)
}

// Rule — Authorize the association operation exactly when its own index was observed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_association_index_rule(state, result)))]
pub fn check_association_index(state: BindingSafety) -> Result<(), &'static str> {
    unique_index(state.associations)
}

// Rule — Authorize the preparation operation exactly when its own index was observed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_preparation_index_rule(state, result)))]
pub fn check_preparation_index(state: BindingSafety) -> Result<(), &'static str> {
    unique_index(state.preparations)
}
