//! Decide the retained binding page and transactional fence outcomes.
use super::{
    audit::{field_matches, replay_fields_match},
    binding_key_rules::unique_index,
};

use cma_kit_mongo::integer::signed_value;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_fence_rules_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ToolAgentIdentityFields<'a> {
    pub agent_id: Option<&'a str>,
    pub owner: (Option<&'a str>, Option<&'a str>),
    pub sandbox_id: (Option<&'a str>, Option<&'a str>),
    pub creation_key: (Option<&'a str>, Option<&'a str>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolAgentIdentity<'a> {
    pub agent_id: &'a str,
    pub owner: &'a str,
    pub sandbox_id: &'a str,
    pub creation_key: &'a str,
}

// Rule — A duplicated identity field must be nonempty and agree in the index and retained record.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures tool_agent_identity_field_rule(fields, result),
))]
pub fn tool_agent_identity_field<'a>(fields: (Option<&'a str>, Option<&str>)) -> Option<&'a str> {
    match fields {
        (Some(indexed), Some(retained)) if !indexed.is_empty() && indexed == retained => {
            Some(indexed)
        }
        _ => None,
    }
}

// Rule — Select the exact Agent, owner, Sandbox and creation key from matching evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures tool_agent_identity_rule(requested, observed, result),
))]
pub fn tool_agent_identity<'a>(
    requested: &'a str,
    observed: ToolAgentIdentityFields<'a>,
) -> Option<ToolAgentIdentity<'a>> {
    if !field_matches(observed.agent_id, Some(requested)) {
        return None;
    }
    Some(ToolAgentIdentity {
        agent_id: requested,
        owner: tool_agent_identity_field(observed.owner)?,
        sandbox_id: tool_agent_identity_field(observed.sandbox_id)?,
        creation_key: tool_agent_identity_field(observed.creation_key)?,
    })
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
pub fn preparation_parent_fence(id: &str, revision: u64) -> PreparationParentFence<'_> {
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
#[derive(Clone, Copy)]
pub enum BindingSavePlan<'a> {
    Insert(&'a str),
    Update {
        revision: i64,
        previous_key: &'a str,
        next_key: &'a str,
    },
    Conflict,
    RevisionOutOfRange,
}

// Rule — A revision must fit BSON before an update can require and retain the prior key.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures binding_save_plan_rule(expected, previous, next, plan),
))]
pub fn binding_save_plan<'a>(
    expected: Option<u64>,
    previous: Option<&'a str>,
    next: &'a str,
) -> BindingSavePlan<'a> {
    let Some(expected) = expected else {
        return BindingSavePlan::Insert(next);
    };
    let Some(revision) = cma_kit_mongo::integer::signed_value(expected) else {
        return BindingSavePlan::RevisionOutOfRange;
    };
    match previous {
        Some(previous_key) => BindingSavePlan::Update {
            revision,
            previous_key,
            next_key: next,
        },
        None => BindingSavePlan::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryRuntime<'a> {
    pub boot_id: Option<&'a str>,
    pub id: &'a str,
    pub version: &'a str,
    pub provision_generation: Option<u64>,
    pub bound_at: &'a str,
}

// Rule — An absent runtime compares equal only to absence. A present runtime must retain all five fields.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures recovery_runtime_match_rule(prior, observed, same),
))]
pub fn recovery_runtime_matches(
    prior: Option<RecoveryRuntime<'_>>,
    observed: Option<RecoveryRuntime<'_>>,
) -> bool {
    match (prior, observed) {
        (None, None) => true,
        (Some(prior), Some(observed)) => {
            field_matches(prior.boot_id, observed.boot_id)
                && prior.id == observed.id
                && prior.version == observed.version
                && prior.provision_generation == observed.provision_generation
                && prior.bound_at == observed.bound_at
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryCredential<'a> {
    pub generation: u64,
    pub key_id: &'a str,
    pub state_version: i64,
    pub issued_at: &'a str,
    pub expires_at: &'a str,
    pub grant_fingerprint: &'a str,
}

// Rule — An absent credential compares equal only to absence. Present credentials must match every stored authority field.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures recovery_credential_match_rule(prior, observed, same),
))]
pub fn recovery_credential_matches(
    prior: Option<RecoveryCredential<'_>>,
    observed: Option<RecoveryCredential<'_>>,
) -> bool {
    match (prior, observed) {
        (None, None) => true,
        (Some(prior), Some(observed)) => {
            prior.generation == observed.generation
                && prior.key_id == observed.key_id
                && prior.state_version == observed.state_version
                && prior.issued_at == observed.issued_at
                && prior.expires_at == observed.expires_at
                && prior.grant_fingerprint == observed.grant_fingerprint
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SandboxRecoveryAuthority<'a> {
    pub runtime: Option<RecoveryRuntime<'a>>,
    pub generation_high_water: u64,
    pub credential: Option<RecoveryCredential<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryPlan {
    Capture,
    Keep,
    Refuse,
}

// Rule — Capture the first Sandbox observation, keep identical authority and refuse any change.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures sandbox_recovery_plan_rule(prior, observed, plan),
))]
pub fn sandbox_recovery_plan(
    prior: Option<SandboxRecoveryAuthority<'_>>,
    observed: SandboxRecoveryAuthority<'_>,
) -> RecoveryPlan {
    let Some(prior) = prior else {
        return RecoveryPlan::Capture;
    };
    if recovery_runtime_matches(prior.runtime, observed.runtime)
        && prior.generation_high_water == observed.generation_high_water
        && recovery_credential_matches(prior.credential, observed.credential)
    {
        RecoveryPlan::Keep
    } else {
        RecoveryPlan::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryAgentProfile<'a> {
    pub id: &'a str,
    pub revision: u32,
}

// Rule — An ordered profile list must retain the same ids and revisions at every position.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures same == recovery_agent_profiles_rule(prior@, observed@),
))]
pub fn recovery_agent_profiles_match(
    prior: &[RecoveryAgentProfile<'_>],
    observed: &[RecoveryAgentProfile<'_>],
) -> bool {
    if prior.len() != observed.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prior.len(), prior.len() == observed.len(),
            forall |i: int| 0 <= i < index ==> recovery_agent_profile_identity(prior@[i])
                == recovery_agent_profile_identity(observed@[i]),
        decreases prior.len() - index
    ))]
    while index < prior.len() {
        let old = prior[index];
        let new = observed[index];
        if old.id != new.id || old.revision != new.revision {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceRecoveryAuthority<'a> {
    pub origin: &'a [Option<&'a str>],
    pub origin_index: Option<u16>,
    pub profile_id: &'a str,
    pub profile_revision: u32,
    pub profile_digest: &'a str,
    pub profile_name: &'a str,
    pub profile_location: &'a [Option<&'a str>],
    pub setup_commands: &'a [Option<&'a str>],
    pub agent_profiles: &'a [RecoveryAgentProfile<'a>],
    pub path: &'a str,
    pub source: &'a [Option<&'a str>],
    pub resolved_commit: Option<&'a str>,
}

// Rule — Capture the first Workspace observation, keep equal authority including the pinned profile, and refuse any change.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures workspace_recovery_plan_rule(prior, observed, plan),
))]
pub fn workspace_recovery_plan(
    prior: Option<WorkspaceRecoveryAuthority<'_>>,
    observed: WorkspaceRecoveryAuthority<'_>,
) -> RecoveryPlan {
    let Some(prior) = prior else {
        return RecoveryPlan::Capture;
    };
    if replay_fields_match(prior.origin, observed.origin)
        && prior.origin_index == observed.origin_index
        && prior.profile_id == observed.profile_id
        && prior.profile_revision == observed.profile_revision
        && prior.profile_digest == observed.profile_digest
        && prior.profile_name == observed.profile_name
        && replay_fields_match(prior.profile_location, observed.profile_location)
        && replay_fields_match(prior.setup_commands, observed.setup_commands)
        && recovery_agent_profiles_match(prior.agent_profiles, observed.agent_profiles)
        && prior.path == observed.path
        && replay_fields_match(prior.source, observed.source)
        && field_matches(prior.resolved_commit, observed.resolved_commit)
    {
        RecoveryPlan::Keep
    } else {
        RecoveryPlan::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingKeepAlive {
    Keep,
    Fence,
    Conflict,
}

// Rule — A retained binding must name the same Sandbox and owner before its keep-alive setting applies.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_keep_alive_rule(
    binding_sandbox, sandbox, binding_owner, owner, setting, result,
)))]
pub fn binding_keep_alive(
    binding_sandbox: &str,
    sandbox: &str,
    binding_owner: &str,
    owner: &str,
    setting: Option<bool>,
) -> BindingKeepAlive {
    if binding_sandbox != sandbox || binding_owner != owner {
        BindingKeepAlive::Conflict
    } else if matches!(setting, Some(true)) {
        BindingKeepAlive::Keep
    } else {
        BindingKeepAlive::Fence
    }
}

// Rule — Only a fresh bound external event needs the retained reset check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_reset_input_rule(
    continuation, binding, event, result,
)))]
pub fn binding_reset_input<B, E>(
    continuation: bool,
    binding: Option<B>,
    event: Option<E>,
) -> Option<(B, E)> {
    match (continuation, binding, event) {
        (false, Some(binding), Some(event)) => Some((binding, event)),
        _ => None,
    }
}

// Rule — A command's binding identifier begins immediately after the exact binding prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_authority_start_rule(
    authority@, result,
)))]
pub fn binding_authority_start(authority: &[u8]) -> Option<usize> {
    #[allow(
        clippy::byte_char_slices,
        reason = "Verus checks the prefix byte by byte"
    )]
    let prefix: &[u8] = &[b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    proof! { assert(prefix@ =~= seq![b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':']); }
    super::provider_keys::key_name_field(authority, 0, prefix)
}

// Rule — A managed binding key requires a tool conversation when either retained endpoint exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures managed_tool_conversation_rule(
    creation_key@, sandbox_endpoint, binding_endpoint, result,
)))]
pub fn managed_tool_conversation_required(
    creation_key: &[u8],
    sandbox_endpoint: bool,
    binding_endpoint: bool,
) -> bool {
    binding_authority_start(creation_key).is_some() && (sandbox_endpoint || binding_endpoint)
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ParentFence<'a> {
    pub id: &'a str,
    pub expected_revision: i64,
    pub schema_version: i64,
    pub advance: i64,
}

/// Fence only the requested parent revision and increment its admission counter by one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_fence_rule(id, revision, schema, result)))]
pub fn parent_fence(id: &str, revision: u64, schema: i64) -> Result<ParentFence<'_>, &'static str> {
    let Some(expected_revision) = signed_value(revision) else {
        return Err("binding version exceeds the BSON integer range");
    };
    Ok(ParentFence {
        id,
        expected_revision,
        schema_version: schema,
        advance: 1,
    })
}

/// Both the parent read and composite child key use the submitted binding identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_address_rule(binding, generation, conversation, result)))]
pub fn conversation_address<'a>(
    binding: &'a str,
    generation: u64,
    conversation: &'a str,
) -> (&'a str, u64, &'a str) {
    (binding, generation, conversation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ConversationPage<'a> {
    pub binding: &'a str,
    pub generation: i64,
    pub after: Option<&'a str>,
    pub limit: i64,
}

/// Select the requested Agent in the exact binding generation after the index gate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_agent_filter_rule(verified, binding, generation, agent, result)))]
pub fn conversation_agent_filter<'a>(
    verified: bool,
    binding: &'a str,
    generation: u64,
    agent: &'a str,
) -> Result<(&'a str, i64, &'a str), ConversationFilterError> {
    if let Err(reason) = unique_index(verified) {
        return Err(ConversationFilterError::Index(reason));
    }
    let Some(generation) = signed_value(generation) else {
        return Err(ConversationFilterError::Generation);
    };
    Ok((binding, generation, agent))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ConversationFilterError {
    Index(&'static str),
    Limit(&'static str),
    Generation,
}

/// Select the trusted page bound before validating the supplied generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_page_filter_rule(binding, generation, after, limit, result)))]
pub fn conversation_page_filter<'a>(
    binding: &'a str,
    generation: u64,
    after: Option<&'a str>,
    limit: u16,
) -> Result<ConversationPage<'a>, ConversationFilterError> {
    let limit = match binding_page_limit(limit) {
        Ok(limit) => limit,
        Err(reason) => return Err(ConversationFilterError::Limit(reason)),
    };
    let Some(generation) = signed_value(generation) else {
        return Err(ConversationFilterError::Generation);
    };
    Ok(ConversationPage {
        binding,
        generation,
        after,
        limit,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AssociationAccess<'a> {
    Page(Option<&'a str>),
    Tool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AssociationScope<'a> {
    pub owner: &'a str,
    pub agent: &'a str,
    pub after: Option<&'a str>,
    pub exclude_borrowed: bool,
}

/// Only a tool lookup excludes borrowed Agents. Only a page accepts a cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures association_scope_rule(owner, agent, access, result)))]
pub fn association_scope<'a>(
    owner: &'a str,
    agent: &'a str,
    access: AssociationAccess<'a>,
) -> AssociationScope<'a> {
    match access {
        AssociationAccess::Page(after) => AssociationScope {
            owner,
            agent,
            after,
            exclude_borrowed: false,
        },
        AssociationAccess::Tool => AssociationScope {
            owner,
            agent,
            after: None,
            exclude_borrowed: true,
        },
    }
}

/// Scoped provider-tool lookups retain both identifiers and use a signed generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tool_generation_scope_rule(binding, generation, agent, result)))]
pub fn tool_generation_scope<'a>(
    binding: &'a str,
    generation: u64,
    agent: &'a str,
) -> Option<(&'a str, i64, &'a str)> {
    let generation = signed_value(generation)?;
    Some((binding, generation, agent))
}

/// Read one lookahead in each bounded scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures association_scan_limit_rule(limit, result)))]
pub fn association_scan_limit(limit: u16) -> u32 {
    u32::from(limit) + 1
}

/// Refuse an association without its requested retained parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures association_parent_rule(parent, result)))]
pub fn association_parent<T>(parent: Option<T>) -> Result<T, &'static str> {
    match parent {
        Some(parent) => Ok(parent),
        None => Err("provider association parent is missing"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConversationAuthorityInput<'a, Authority> {
    pub authority: Authority,
    pub parent: (&'a str, u64),
    pub child: (&'a str, u64, &'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConversationAuthorityRead<'a, Authority> {
    pub authority: Authority,
    pub parent: (&'static str, &'a str, u64),
    pub child: (&'static str, &'a str, u64, &'a str),
}

/// Fence a supplied authority only with verified association uniqueness.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures conversation_authority_read_rule(submitted, verified, plan),
))]
pub fn conversation_authority_read<Authority>(
    submitted: Option<ConversationAuthorityInput<'_, Authority>>,
    verified: bool,
) -> Result<Option<ConversationAuthorityRead<'_, Authority>>, &'static str> {
    let Some(input) = submitted else {
        return Ok(None);
    };
    unique_index(verified)?;
    let (binding, generation, conversation) =
        conversation_address(input.child.0, input.child.1, input.child.2);
    Ok(Some(ConversationAuthorityRead {
        authority: input.authority,
        parent: ("_id", input.parent.0, input.parent.1),
        child: ("_id", binding, generation, conversation),
    }))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures conversation_authority_row_rule(observed, missing, result),
))]
pub fn conversation_authority_row<T, E>(observed: Option<T>, missing: E) -> Result<T, E> {
    match observed {
        Some(row) => Ok(row),
        None => Err(missing),
    }
}
