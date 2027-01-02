use cma_runtime_wire::resource_execution_protocol::identity::{basis_family_rule, receiver_keys_match};
use cma_runtime_wire::resource_execution_protocol::{digest_text, number, opaque_id_text, same_barrier_request_rule};
use vstd::prelude::proof;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn policy_sidecar_result(
    sandbox: &SandboxId, created_at: &str, owner: &ResourceOwner,
    evidence: Option<PolicyOrganizationEvidence<'_>>, revision: u64, valid: bool,
) -> bool {
    let nonblank = |text: Seq<char>| cma_types::resource_access::has_non_whitespace(text);
    let ownership = match (owner, evidence) {
        (ResourceOwner::Person { subject }, None) => nonblank(subject.0@),
        (ResourceOwner::Organization { subject }, Some(observed)) =>
            nonblank(subject.0@) && observed.organization.0@ == subject.0@
                && nonblank(observed.issuer@)
                && !cma_types::clock::utc_text_result(observed.verified_at, None)
                && cma_types::resource_access::ordinary_subject_spec(observed.admitted_by) is Some,
        _ => false,
    };
    valid <==> ownership && nonblank(sandbox.0@)
        && !cma_types::clock::utc_text_result(created_at, None)
        && 1 <= revision <= i64::MAX as u64
}

pub open spec fn policy_incarnation_result(
    retained: PolicyIncarnation<'_>, live_sandbox: &SandboxId,
    live_created_at: &str, live_owner: &SubjectId, out: Option<bool>,
) -> bool {
    let owner = match retained.owner {
        ResourceOwner::Person { subject } | ResourceOwner::Organization { subject } => subject,
    };
    &&& (out is Some <==> retained.sandbox.0@ == live_sandbox.0@
        && retained.created_at@ == live_created_at@ && owner.0@ == live_owner.0@)
    &&& (out is Some ==> out->Some_0 == (retained.owner is Person))
}

pub open spec fn retained_scope_share(scope: &ResourceScope, share: ResourceShare) -> bool {
    cma_types::resource_access::resource_share_validation(&share, true)
        && share_scope_result(&share.owner, Some(&share.selector), scope, true)
}

pub open spec fn retained_scope_shares_result(scope: &ResourceScope, shares: Seq<ResourceShare>, valid: bool) -> bool {
    valid <==> forall |index: int| 0 <= index < shares.len()
        ==> retained_scope_share(scope, #[trigger] shares[index])
}

pub open spec fn scope_share_header_result(
    shares: Seq<ResourceShare>, policy_revision: Option<u64>, out: ScopeShareHeader,
) -> bool {
    let consistent = match policy_revision {
        None => shares.len() == 0,
        Some(revision) =>
            (forall |index: int| 0 <= index < shares.len()
                ==> #[trigger] shares[index].revision <= revision)
            && (forall |left: int, right: int| #![trigger shares[left], shares[right]]
                0 <= left < right < shares.len() ==> shares[left].id@ != shares[right].id@),
    };
    if shares.len() > 128 {
        out is Capacity
    } else if consistent {
        out is Valid
    } else {
        out is Corrupt
    }
}

pub open spec fn personal_snapshot_root_only_result<W, T, A>(
    workspace: Option<&W>, worktree: Option<&T>, agent: Option<&A>, out: bool,
) -> bool {
    out <==> workspace is None && worktree is None && agent is None
}

pub open spec fn personal_scope_root_result(
    target: &ResourceTarget, sandbox: &SandboxId, owner: &SubjectId, revision: u64, valid: bool,
) -> bool {
    let requested = match target {
        ResourceTarget::Sandbox { sandbox_id } => sandbox_id.0@ == sandbox.0@,
        _ => false,
    };
    valid <==> requested && revision > 0
        && cma_types::resource_access::has_non_whitespace(sandbox.0@)
        && cma_types::resource_access::has_non_whitespace(owner.0@)
}

pub open spec fn agent_tool_control_scalar(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn agent_tool_conversation_id_result(value: &str, out: bool) -> bool {
    let content = value@;
    out <==> content.len() > 0 && value.spec_bytes().len() <= 512
        && !content[0].is_whitespace() && !content.last().is_whitespace()
        && forall |i: int| 0 <= i < content.len() ==> !agent_tool_control_scalar(#[trigger] content[i])
}

pub open spec fn agent_tool_worktree_access_result(status: WorktreeStatus, out: AgentToolWorktree) -> bool {
    &&& (out is Ready <==> status is Ready)
    &&& (out is NeedsLiveStartFence <==> status is Creating)
    &&& (out is Unavailable <==> !(status is Ready || status is Creating))
}

pub open spec fn agent_tool_lineage_current_result(lineage: AgentToolLineage<'_>, out: bool) -> bool {
    let attached = lineage.attached_agent;
    let agent_available = match lineage.agent_status {
        AgentStatus::Stopping | AgentStatus::Stopped | AgentStatus::Deleting
        | AgentStatus::Failed | AgentStatus::Deleted => false,
        _ => !lineage.stop_requested && lineage.stopped_at is None && lineage.deleted_at is None,
    };
    let worktree_available = lineage.worktree is Ready
        || (lineage.worktree is NeedsLiveStartFence && lineage.live_start_fence is Some);
    out <==> agent_available && lineage.sandbox_status is Active && lineage.workspace_status is Ready
        && worktree_available && attached is Some && attached->Some_0.0@ == lineage.agent.0@
}

pub open spec fn agent_tool_initial_candidate_result(
    status: AgentStatus, ready_at: Option<&str>, conversation: Option<&str>, out: bool,
) -> bool {
    out <==> status is Starting && ready_at is None && conversation is None
}

pub open spec fn agent_tool_enrollment_fence_result(live_fence: Option<u64>, out: bool) -> bool {
    out <==> live_fence is Some
}

pub open spec fn agent_tool_runtime_current_result(
    stored: &str, requested: &str, generation: Option<u64>, out: bool,
) -> bool {
    out <==> stored@ == requested@ && generation is Some && generation->Some_0 != 0
}

pub open spec fn artifact_page_bounds_result(cursor: Option<&str>, limit: u16, out: (Option<&str>, i64)) -> bool {
    out.0 == cursor && out.1 as int - 1 == limit as int
}

pub open spec fn share_lookup_id_result(change: &ShareChange, proposed_id: &str, out: &str) -> bool {
    match change {
        ShareChange::RedeemLink { share_id, .. }
        | ShareChange::SetMode { share_id, .. }
        | ShareChange::Revoke { share_id } => out@ == share_id@,
        _ => out@ == proposed_id@,
    }
}

pub open spec fn share_recipient_fence_result(change: &ShareChange, out: ShareRecipientFence<'_>) -> bool {
    let named_users = match change {
        ShareChange::CreateLink { audience: AgentShareAudience::Users { subjects }, .. } => Some(subjects@),
        _ => None,
    };
    &&& (out is Users <==> named_users is Some)
    &&& (out is Redeemer <==> change is RedeemLink)
    &&& match (change, out) {
        (_, ShareRecipientFence::Users(users)) => users@ == named_users->Some_0,
        (ShareChange::RedeemLink { subject, .. }, ShareRecipientFence::Redeemer(recipient)) => recipient == subject,
        _ => true,
    }
}

pub open spec fn policy_owner_index_result(owner: &ResourceOwner, out: (&str, &SubjectId)) -> bool {
    &&& (out.0@ == "organization"@ <==> owner is Organization)
    &&& match owner {
        ResourceOwner::Person { subject } => out.0@ == "person"@ && out.1 == subject,
        ResourceOwner::Organization { subject } => out.1 == subject,
    }
}

pub open spec fn share_index_result(share: &cma_types::resource_access::ResourceShare, out: ShareIndex<'_>) -> bool {
    &&& match &share.selector {
        ResourceSelector::Agent { agent_id } =>
            out.selector_kind@ == "agent"@ && out.selector_id@ == agent_id.0@,
        ResourceSelector::Sandbox { sandbox_id } =>
            out.selector_kind@ == "sandbox"@ && out.selector_id@ == sandbox_id.0@,
    }
    &&& (out.revoked <==> share.revoked_at is Some)
    &&& (out.accepted_subjects is Some <==> share.link is Some)
    &&& (share.link is Some ==> out.accepted_subjects->Some_0@ == share.link->Some_0.accepted_subjects@)
}

pub open spec fn projected_index_field_result(field: &str, out: bool) -> bool {
    out <==> field@ != "record"@
}

pub open spec fn index_projection_result(fields: Seq<(&str, bool)>, out: bool) -> bool {
    out <==> forall |index: int| 0 <= index < fields.len()
        ==> (#[trigger] fields[index]).0@ == "record"@ || fields[index].1
}

pub open spec fn manual_startup_authority_result(
    envelope: &StartupEnvelope<'_>, operation: &str, out: bool,
) -> bool {
    let custody = match (envelope.owner, envelope.actor) {
        (ResourceOwner::Person { subject: owner }, ResourceActor::Human { subject }) =>
            owner.0@ == subject.0@,
        (ResourceOwner::Person { subject: owner }, ResourceActor::Api { subject, delegation_id }) =>
            delegation_id is None && owner.0@ == subject.0@,
        _ => false,
    };
    out <==> custody && envelope.api_source && envelope.message
        && envelope.source_reference@ == operation@ && envelope.correlation@ == operation@
        && !envelope.continuation && envelope.grant_revision is None
        && envelope.replay_principal is None
}

pub open spec fn execution_envelope_result(tag: Option<i32>, out: Result<(), ExecutionError>) -> bool {
    &&& (out is Ok <==> tag == Some(1i32))
    &&& (out is Err ==> out->Err_0 is Corrupt)
}

pub open spec fn execution_record_size_result(
    mode: ExecutionRecordMode, bytes: usize, out: Result<(), ExecutionError>,
) -> bool {
    &&& (out is Ok <==> bytes <= 65_536)
    &&& (out is Err ==> {
        &&& (out->Err_0 is Capacity <==> mode is Write)
        &&& (out->Err_0 is Corrupt <==> mode is Read)
    })
}

pub open spec fn erasure_attribution_result(
    owner: &ResourceOwner, actor: Option<&SubjectId>, share: Option<&OpaqueId>,
    out: ErasureAttribution<'_>,
) -> bool {
    &&& out.actor == actor
    &&& out.share == share
    &&& (out.owner is Some <==> owner is Person)
    &&& match owner {
        ResourceOwner::Person { subject } => out.owner->Some_0 == subject,
        ResourceOwner::Organization { .. } => true,
    }
}

pub open spec fn erasure_key_count_result(count: usize, out: bool) -> bool {
    out <==> count <= 4
}

pub open spec fn erasure_key_field_result(name: &str, value: Option<&str>, out: bool) -> bool {
    out <==> name.spec_bytes().len() <= 13
        && (value matches Some(text) && text.spec_bytes().len() <= 128)
}

pub open spec fn retained_erasure_basis_result(
    keys: &RetainedErasureKeys<'_>, basis: &ExecutionBasisV1,
    out: Result<Option<RetainedErasureOwner<'_>>, ExecutionError>,
) -> bool {
    let share_matches = match (keys.share_id, basis_family_rule(basis)) {
        (Some(share), Some(family)) => share@ == opaque_id_text(&family.share_id),
        (None, None) => true,
        _ => false,
    };
    let actor_matches = match basis {
        ExecutionBasisV1::IndependentOwner { .. } =>
            keys.actor_subject is Some && keys.owner_subject is Some
                && keys.actor_subject->Some_0@ == keys.owner_subject->Some_0@,
        ExecutionBasisV1::Independent { authority, .. } =>
            authority is ExternalBinding || keys.actor_subject is Some,
        ExecutionBasisV1::Share { .. } => keys.actor_subject is Some,
    };
    let accepted = share_matches && actor_matches;
    let basis_owner = match basis {
        ExecutionBasisV1::IndependentOwner { owner, .. } | ExecutionBasisV1::Independent { owner, .. } =>
            Some(owner),
        ExecutionBasisV1::Share { .. } => None,
    };
    &&& (!accepted ==> out == Err(ExecutionError::Corrupt))
    &&& (accepted ==> match (keys.owner_subject, basis_owner) {
        (Some(subject), Some(expected)) => out matches Ok(Some(check))
            && check.subject@ == subject@
            && digest_text(check.expected) == digest_text(expected),
        _ => out == Ok(None),
    })
}

pub open spec fn retained_erasure_owner_result(
    owner: &RetainedErasureOwner<'_>, observed: &Digest, out: Result<(), ExecutionError>,
) -> bool {
    if digest_text(observed) == digest_text(owner.expected) {
        out == Ok(())
    } else {
        out == Err(ExecutionError::Corrupt)
    }
}

pub open spec fn retained_grant_keys_result(
    keys: Option<RetainedErasureKeys<'_>>, family: &GrantFamilyKey, out: Result<(), ExecutionError>,
) -> bool {
    let valid = match keys {
        None => true,
        Some(stored) => (stored.actor_subject is None)
            && (stored.share_id is Some)
            && stored.share_id->Some_0@ == opaque_id_text(&family.share_id),
    };
    out == (if valid { Ok(()) } else { Err(ExecutionError::Corrupt) })
}

pub open spec fn retained_grant_pair_result<T>(
    control: Option<&T>, receipt: Option<&T>,
    out: Result<Option<(&T, &T)>, ExecutionError>,
) -> bool {
    &&& (out == Ok(None) <==> control is None && receipt is None)
    &&& (out == Err(ExecutionError::Corrupt) <==> (control is Some) != (receipt is Some))
    &&& (control is Some && receipt is Some ==> out == Ok(Some((control->Some_0, receipt->Some_0))))
}

pub open spec fn retained_grant_origin_result(
    origin: &Digest, family: &GrantFamilyKey, out: Result<(), ExecutionError>,
) -> bool {
    out == (if digest_text(origin) == digest_text(&family.origin) { Ok(()) } else { Err(ExecutionError::Corrupt) })
}

pub open spec fn retained_member_target_result(
    keys: &RetainedErasureKeys<'_>, target: &ResourceTarget, out: Result<(), ExecutionError>,
) -> bool {
    let foreign = target matches ResourceTarget::Sandbox { sandbox_id: requested }
        && keys.sandbox_id@ != requested.0@;
    out == (if foreign { Err(ExecutionError::Corrupt) } else { Ok(()) })
}

pub open spec fn retained_revocation_owner(
    retained: Option<&str>, owner: &ResourceOwner,
) -> bool {
    match owner {
        ResourceOwner::Person { subject } => retained matches Some(text) && text@ == subject.0@,
        ResourceOwner::Organization { .. } => retained is None,
    }
}

pub open spec fn retained_revocation_actor(
    retained: Option<&str>, actor: &ResourceActor,
) -> bool {
    let subject = cma_types::resource_access::ordinary_subject_spec(actor);
    &&& (retained is Some <==> subject is Some)
    &&& (subject is Some ==> retained->Some_0@ == subject->Some_0.0@)
}

pub open spec fn retained_revocation_keys_result(
    keys: &RetainedErasureKeys<'_>, operation: &RevocationKeyV1, sandbox: &SandboxId,
    owner: &ResourceOwner, actor: &ResourceActor, out: Result<(), ExecutionError>,
) -> bool {
    let same_resource = (keys.share_id matches Some(share) && share@ == opaque_id_text(&operation.family.share_id))
        && keys.sandbox_id@ == sandbox.0@
        && retained_revocation_owner(keys.owner_subject, owner);
    let valid = same_resource && retained_revocation_actor(keys.actor_subject, actor);
    out == (if valid { Ok(()) } else { Err(ExecutionError::Corrupt) })
}

pub open spec fn erasure_scope_contains(sandbox_id: &str, scope: Seq<&str>) -> bool {
    exists |i: int| 0 <= i < scope.len() && (#[trigger] scope[i])@ == sandbox_id@
}

pub open spec fn erasure_scope_membership_result(sandbox_id: &str, scope: Seq<&str>, out: bool) -> bool {
    out <==> erasure_scope_contains(sandbox_id, scope)
}

pub open spec fn erasure_owner_result(
    keys: &RetainedErasureKeys<'_>, subject: &str, sandboxes: Seq<&str>, out: bool,
) -> bool {
    let personal = keys.owner_subject is Some && keys.owner_subject->Some_0@ == subject@;
    out <==> personal && erasure_scope_contains(keys.sandbox_id, sandboxes)
}

pub open spec fn erasure_actor_result(
    keys: &RetainedErasureKeys<'_>, subject: &str, organization_sandboxes: Seq<&str>, out: bool,
) -> bool {
    let personal_actor = keys.owner_subject is Some
        && keys.actor_subject is Some && keys.actor_subject->Some_0@ == subject@;
    out <==> personal_actor && !erasure_scope_contains(keys.sandbox_id, organization_sandboxes)
}

pub open spec fn erasure_scope_result(
    left: &RetainedErasureKeys<'_>, right: &RetainedErasureKeys<'_>, out: bool,
) -> bool {
    let same_home = left.sandbox_id@ == right.sandbox_id@
        && (left.owner_subject is Some <==> right.owner_subject is Some)
        && (left.owner_subject is Some ==> left.owner_subject->Some_0@ == right.owner_subject->Some_0@);
    let same_grant = (left.share_id is Some <==> right.share_id is Some)
        && (left.share_id is Some ==> left.share_id->Some_0@ == right.share_id->Some_0@);
    out <==> same_home && same_grant
}

pub open spec fn erasure_execution_fields(key: &ExecutionKey) -> (Seq<char>, Seq<char>, u64, Seq<char>, Seq<char>, Seq<char>, u64) {
    (opaque_id_text(&key.command_id), digest_text(&key.command_fingerprint), number(key.dispatch_sequence),
     opaque_id_text(&key.prompt_id), opaque_id_text(&key.turn_id), opaque_id_text(&key.agent_id), number(key.attempt))
}

pub open spec fn erasure_effect_result(
    effect: ErasureEffectIdentity<'_>, member: ErasureMemberIdentity<'_>, same_attribution: bool,
    sequence: u64, ordinal: u32, outcome: Option<EffectOutcome>, out: ErasureEffect,
) -> bool {
    let execution_matches = match member.member {
        MemberKey::Execution { execution } => {
            erasure_execution_fields(effect.execution) == erasure_execution_fields(execution)
                && receiver_keys_match(&effect.execution.receiver, &execution.receiver)
        },
        MemberKey::Release { .. } => false,
    };
    let same_registration = digest_text(effect.registration) == digest_text(member.registration);
    let other_fields_agree = same_attribution && release_basis(effect.grant) == release_basis(member.basis)
        && execution_matches && ordinal <= member.effect_count && sequence as int == ordinal as int;
    let row_agrees = same_registration && other_fields_agree;
    let settled = outcome == Some(EffectOutcome::CommitConfirmed) || outcome == Some(EffectOutcome::Rejected);
    &&& (out is Corrupt <==> !row_agrees)
    &&& (out is Retained <==> row_agrees && !settled)
    &&& (out is Settled <==> row_agrees && settled)
}

pub open spec fn erasure_effects_complete_result(after: u32, effect_count: u32, out: bool) -> bool {
    out <==> after == effect_count
}

pub open spec fn member_erasure_result(
    owned: bool, family: Option<&GrantFamilyKey>, has_permit: bool, out: MemberErasure<'_>,
) -> bool {
    &&& (out is Family <==> owned && family is Some)
    &&& (out is Retained <==> !owned && family is None && has_permit)
    &&& match out {
        MemberErasure::Family(key) => Some(key) == family,
        MemberErasure::Individual { record_barrier } => record_barrier == (family is Some),
        _ => true,
    }
}

pub open spec fn erasure_family_scan_result(seen: usize, out: FamilyErasureScan) -> bool {
    &&& out.query_limit == 257
    &&& (out.accepts_row <==> seen < 256)
}

pub open spec fn erasure_family_count_result(
    current: u32, recorded: u32, grant_is_open: bool, out: bool,
) -> bool {
    out <==> current == recorded || (!grant_is_open && current < recorded)
}

pub open spec fn erasure_member_generation_result(
    member: &GrantFamilyKey, control: &GrantFamilyKey, out: ErasureMemberGeneration,
) -> bool {
    let same_family = digest_text(&member.origin) == digest_text(&control.origin)
        && opaque_id_text(&member.share_id) == opaque_id_text(&control.share_id);
    let generation = number(member.generation);
    let current = number(control.generation);
    &&& (out is Foreign <==> !same_family || generation > current)
    &&& (out is Earlier <==> same_family && generation < current)
    &&& (out is Current <==> same_family && generation == current)
}

pub open spec fn erasure_operation_origin_result(
    operation: &RevocationKeyV1, control: &GrantFamilyKey, out: bool,
) -> bool {
    out <==> digest_text(&operation.family.origin) == digest_text(&control.origin)
}

pub open spec fn erasure_barrier_result(
    member_epoch: Generation, operation_epoch: Generation, stored: Option<&BarrierRequestV1>,
    expected: &BarrierRequestV1, completed: bool, out: bool,
) -> bool {
    out <==> completed && number(member_epoch) == number(operation_epoch)
        && stored is Some && same_barrier_request_rule(stored->Some_0, expected)
}

pub open spec fn erasure_barrier_update_result(matched: u64, out: bool) -> bool {
    out <==> matched == 1
}

pub open spec fn erasure_effects_deleted_result(removed: u64, expected: u64, out: bool) -> bool {
    out <==> removed == expected
}

pub open spec fn erasure_ids_deleted_result(removed: u64, count: usize, out: bool) -> bool {
    out <==> removed as int == count as int
}

pub open spec fn erasure_operation_observed_result(
    required: Option<&str>, operations: Seq<String>, out: bool,
) -> bool {
    out <==> match required {
        None => true,
        Some(id) => exists |index: int| 0 <= index < operations.len()
            && (#[trigger] operations[index])@ == id@,
    }
}

pub open spec fn discovery_sources_result(
    kind: DiscoveryKind, scope: &DiscoveryScope<'_>, out: Vec<DiscoverySource>,
) -> bool {
    let owned = scope is Organization;
    let visible = kind is Agent || match scope {
        DiscoveryScope::Organization(_) => true,
        DiscoveryScope::Shared { organizations, .. } => organizations@.len() != 0,
    };
    let grant_offset: int = if owned { 1 } else { 0 };
    &&& (out@.len() as int == if visible { grant_offset + if kind is Agent { 2int } else { 1int } } else { 0int })
    &&& (owned ==> out@[0] is Owner)
    &&& (visible ==> out@[grant_offset] is SandboxShare)
    &&& (kind is Agent ==> out@[grant_offset + 1] is AgentShare)
}

pub open spec fn discovery_filter_result(
    kind: DiscoveryKind, scope: &DiscoveryScope<'_>, source: DiscoverySource,
    out: Option<DiscoveryFilter<'_>>,
) -> bool {
    let selector = if source is AgentShare { "agent"@ } else { "sandbox"@ };
    match (scope, out) {
        (DiscoveryScope::Organization(owner), Some(DiscoveryFilter::Owner(observed))) =>
            source is Owner && observed == *owner,
        (DiscoveryScope::Organization(owner), Some(DiscoveryFilter::OrganizationShare {
            organization, selector: observed, revoked,
        })) => !(source is Owner) && organization == *owner && observed@ == selector && !revoked,
        (DiscoveryScope::Shared { recipient, organizations }, Some(DiscoveryFilter::SharedAgent {
            recipient: subject, organizations: members, selector: observed, revoked, direct_audiences,
        })) => kind is Agent && !(source is Owner) && subject == *recipient
            && members@ == organizations@ && observed@ == selector && !revoked
            && direct_audiences.0@ == "public"@ && direct_audiences.1@ == "users"@,
        (DiscoveryScope::Shared { recipient, organizations }, Some(DiscoveryFilter::SharedSandbox {
            recipient: subject, organizations: members, selector: observed, revoked,
        })) => kind is Sandbox && !(source is Owner) && subject == *recipient
            && members@ == organizations@ && observed@ == selector && !revoked,
        (DiscoveryScope::Shared { .. }, None) => source is Owner,
        _ => false,
    }
}

pub open spec fn discovery_join_result(
    kind: DiscoveryKind, source: DiscoverySource, out: (&str, &str, &str),
) -> bool {
    let to_agent = kind is Agent;
    let from_sandbox = !(source is AgentShare);
    &&& out.0@ == if source is Owner { "_id"@ } else { "selector_id"@ }
    &&& out.1@ == if to_agent && from_sandbox { "sandbox_id"@ } else { "_id"@ }
    &&& out.2@ == if to_agent { "agent"@ } else { "sandbox"@ }
}

pub open spec fn discovery_lookahead_result(limit: u16, out: i64) -> bool {
    out as int - 1 == limit as int
}

pub open spec fn sandbox_fence_bounds_result(
    count: usize, out: Option<(usize, i64, u32)>,
) -> bool {
    &&& (out is Some <==> count <= 201)
    &&& (out is Some ==> {
        let (shares, lookahead, batch) = out->Some_0;
        &&& shares as int == count as int * 129
        &&& lookahead as int == shares as int + 1
        &&& batch as int - 64 == (shares as int) + count as int * 3
    })
}

pub open spec fn inventory_fence_count_result(count: usize, out: bool) -> bool {
    out <==> count <= 201
}

pub open spec fn sandbox_fence_share_count_result(count: usize, rows: usize, out: bool) -> bool {
    let cap = count as int * 129;
    out <==> rows <= cap && cap <= usize::MAX
}

pub open spec fn observation_share_count_result(count: usize, rows: usize, out: bool) -> bool {
    let cap = count as int * 129;
    out <==> rows < cap && cap <= usize::MAX
}

pub open spec fn active_share_count_result(rows: usize, out: bool) -> bool {
    out <==> rows <= 128
}

pub open spec fn parent_inventory_rows_result(source: ParentInventoryRows, rows: usize, out: bool) -> bool {
    &&& (source is Ancestry ==> (out <==> rows <= 6))
    &&& (source is Shares ==> (out <==> rows <= 129))
}

pub open spec fn observation_cohort_result(count: usize, out: ObservationCohort) -> bool {
    &&& (out is Read <==> 1 <= count <= 100)
    &&& (out is Empty <==> count == 0)
    &&& (out is OverCapacity <==> count > 100)
}

pub open spec fn observation_budget_result(bytes: usize, row: usize, out: Option<usize>) -> bool {
    let total = bytes as int + row as int;
    &&& (out is Some <==> total <= 67_108_864)
    &&& (out is Some ==> out->Some_0 as int == total)
}

pub open spec fn inventory_share_scan_result(count: usize, out: Option<usize>) -> bool {
    let desired = count as int * 129;
    &&& (out is None <==> desired > usize::MAX as int)
    &&& (out is Some ==> out->Some_0 as int == desired)
}

pub open spec fn lineage_fence_rows_result(
    sandbox: LineageRevision<'_>, workspace: Option<LineageRevision<'_>>,
    worktree: Option<LineageRevision<'_>>, agent: Option<LineageRevision<'_>>,
    out: Seq<(SnapshotRoot, Option<LineageRevision<'_>>)>,
) -> bool {
    out =~= seq![
        (SnapshotRoot::Sandbox, Some(sandbox)),
        (SnapshotRoot::Workspace, workspace),
        (SnapshotRoot::Worktree, worktree),
        (SnapshotRoot::Agent, agent),
    ]
}

pub open spec fn lineage_fence_revision_result(
    revision: u64, schema_version: i64, agent_collection: bool,
    out: Option<LineageFenceRevision>,
) -> bool {
    &&& (out is None <==> revision > i64::MAX as u64)
    &&& match out {
        None => true,
        Some(bound) => {
            &&& bound.revision as int == revision as int
            &&& match bound.schema {
                LineageFenceSchema::Current(version) => !agent_collection && version == schema_version,
                LineageFenceSchema::Agent(versions) =>
                    agent_collection && versions@[0] == schema_version && versions@[1] == 2,
            }
        },
    }
}

pub open spec fn snapshot_route_result(target: &ResourceTarget, out: SnapshotRoute<'_>) -> bool {
    &&& (out.root is Agent <==> target is Agent)
    &&& (out.root is Worktree <==> target is Worktree)
    &&& (out.root is Workspace <==> target is Workspace)
    &&& (out.root is Sandbox <==> target is Sandbox)
    &&& match target {
        ResourceTarget::Agent { agent_id } =>
            out.id@ == agent_id.0@ && out.root_field@ == "agent"@,
        ResourceTarget::Worktree { worktree_id } =>
            out.id@ == worktree_id.0@ && out.root_field@ == "worktree"@,
        ResourceTarget::Workspace { workspace_id } =>
            out.id@ == workspace_id.0@ && out.root_field@ == "workspace"@,
        ResourceTarget::Sandbox { sandbox_id } =>
            out.id@ == sandbox_id.0@ && out.root_field@ == "sandbox"@,
    }
    &&& (out.join_worktree <==> target is Agent)
    &&& (out.join_workspace <==> target is Agent || target is Worktree)
    &&& (out.join_sandbox <==> !(target is Sandbox))
    &&& (out.join_assigned <==> target is Worktree)
}

pub open spec fn snapshot_row_limits(receipt: bool, out: (usize, usize)) -> bool {
    &&& (!receipt ==> out.0 == 6)
    &&& (receipt ==> out.0 == 7)
    &&& out.1 as int - out.0 as int == 129
}

pub open spec fn snapshot_query_rows_result(receipt: bool, rows: usize, out: bool) -> bool {
    out <==> rows <= if receipt { 136usize } else { 135usize }
}

pub open spec fn snapshot_fixed_rows_result(receipt: bool, rows: usize, out: bool) -> bool {
    out <==> rows >= if receipt { 7usize } else { 6usize }
}

pub open spec fn snapshot_row_layout_result(
    command: Option<&cma_types::ids::AgentCommandId>, rows: usize, out: SnapshotRowLayout,
) -> bool {
    let ancestry: int = 6;
    let receipt: int = if command is Some { 1 } else { 0 };
    &&& (out is NotFound <==> rows == 0)
    &&& (out is Corrupt <==> 0 < rows < ancestry + receipt)
    &&& (out is Rows <==> rows >= ancestry + receipt)
    &&& match out {
        SnapshotRowLayout::Rows { receipt_index: index, share_start: first_share } =>
            index == (if command is Some { Some(6usize) } else { None })
                && first_share == ancestry + receipt,
        _ => true,
    }
}

pub open spec fn snapshot_ancestry_result<T>(
    target: &ResourceTarget,
    rows: Seq<T>,
    out: Result<SnapshotAncestry<'_, T>, SnapshotAncestryError>,
) -> bool {
    &&& (out == Err(SnapshotAncestryError::NotFound) <==> rows.len() == 0)
    &&& (out == Err(SnapshotAncestryError::Corrupt) <==> rows.len() != 0 && rows.len() != 6)
    &&& (out is Ok <==> rows.len() == 6)
    &&& (out matches Ok(ancestry) ==> {
        &&& (ancestry.agent is Some <==> target is Agent)
        &&& (ancestry.worktree is Some <==> target is Agent || target is Worktree)
        &&& (ancestry.workspace is Some <==> !(target is Sandbox))
        &&& (ancestry.agent matches Some(row) ==> *row == rows[0])
        &&& (ancestry.worktree matches Some(row) ==> *row == rows[1])
        &&& (ancestry.workspace matches Some(row) ==> *row == rows[2])
        &&& *ancestry.sandbox == rows[3]
        &&& *ancestry.assigned == rows[4]
        &&& *ancestry.policy == rows[5]
    })
}

pub open spec fn opening_task_selection<T>(pending: Option<T>, out: OpeningTask<T>) -> bool {
    &&& (out is Absent <==> pending is None)
    &&& (pending is Some ==> out == OpeningTask::Pending(pending->Some_0))
}

pub open spec fn provider_membership_result(
    principal: bool, requested_credential: &CredentialContext, observed_credential: &CredentialContext,
    requested_caller: &SubjectId, observed_caller: &SubjectId, organization: &SubjectId,
    memberships: Seq<&SubjectId>, out: bool,
) -> bool {
    out <==> principal
        && membership_credential_result(requested_credential, observed_credential, true)
        && requested_caller.0@ == observed_caller.0@
        && memberships.len() == 1 && memberships[0].0@ == organization.0@
}

#[verifier::prophetic]
pub open spec fn stream_provider_answer<T, F: FnOnce(&T) -> bool>(
    evidence: Result<T, MembershipError>, qualify: F,
) -> bool {
    evidence matches Ok(context) ==> {
        &&& qualify.requires((&context,))
        &&& forall |one: bool, other: bool|
            #[trigger] qualify.ensures((&context,), one) && #[trigger] qualify.ensures((&context,), other)
                ==> one == other
    }
}

#[verifier::prophetic]
pub open spec fn stream_provider_result<T, F: FnOnce(&T) -> bool>(
    evidence: Result<T, MembershipError>, qualify: F, out: Result<Option<T>, MembershipError>,
) -> bool {
    match evidence {
        Ok(context) => match out {
            Ok(Some(retained)) => retained == context && qualify.ensures((&context,), true),
            Err(MembershipError::Unavailable) => qualify.ensures((&context,), false),
            _ => false,
        },
        Err(MembershipError::NotMember) => out == Ok(None),
        Err(_) => out == Err(MembershipError::Unavailable),
    }
}

pub open spec fn refreshed_membership_result<E>(
    authorization: Result<(), E>, unavailable: bool, out: Result<(), RefreshRefusal<E>>,
) -> bool {
    &&& (out is Ok <==> authorization is Ok)
    &&& (authorization is Ok ==> out == Ok(()))
    &&& (out == Err(RefreshRefusal::ProviderUnavailable) <==> authorization is Err && unavailable)
    &&& (authorization is Err && !unavailable ==> out == Err(RefreshRefusal::Access(authorization->Err_0)))
}

pub open spec fn inventory_fanout_result(count: usize, out: bool) -> bool {
    !out <==> count > 128
}

pub open spec fn inventory_subject_result(text: &str, out: bool) -> bool {
    out <==> text@.len() > 0 && 1 <= text.spec_bytes().len() <= 128
        && !text@[0].is_whitespace() && !text@.last().is_whitespace()
}

pub open spec fn provider_grant_result(grants: Seq<Capability>, capability: Capability, out: bool) -> bool {
    out <==> grants.contains(capability)
}

pub open spec fn inventory_choice_result<T, E>(
    evidence: Result<T, E>, discovered: bool, not_member: bool, out: Result<Option<T>, E>,
) -> bool {
    &&& (out == Ok(None) <==> evidence is Err && discovered && not_member)
    &&& (evidence is Ok ==> out == Ok(Some(evidence->Ok_0)))
    &&& (evidence is Err && !(discovered && not_member) ==> out == Err(evidence->Err_0))
}

pub open spec fn retained_inventory_ids<T>(
    supplied: Seq<(SubjectId, T)>, out: Seq<SubjectId>,
) -> bool {
    &&& out.len() == supplied.len()
    &&& forall |i: int| 0 <= i < supplied.len() ==> #[trigger] out[i].0@ == supplied[i].0.0@
}

#[verifier::prophetic]
pub open spec fn standing_claim_answer<F: FnOnce() -> bool>(
    retained: &SubjectId, requested: &SubjectId, swap: F,
) -> bool {
    retained.0@ == requested.0@ ==> {
        &&& swap.requires(())
        &&& forall |one: bool, other: bool| #[trigger] swap.ensures((), one) && #[trigger] swap.ensures((), other)
            ==> one == other
    }
}

#[verifier::prophetic]
pub open spec fn standing_claim_result<F: FnOnce() -> bool>(
    retained: &SubjectId, requested: &SubjectId, swap: F, out: bool,
) -> bool {
    &&& (retained.0@ != requested.0@ ==> !out)
    &&& (retained.0@ == requested.0@ ==> swap.ensures((), !out))
}

pub open spec fn opening_authorization_rule<T>(source: &CredentialSource<T>, covered: bool, out: OpeningAuthorization) -> bool {
    let requires_local = match out {
        OpeningAuthorization::Binding { require_local } => require_local,
        OpeningAuthorization::Snapshot { require_local } => require_local,
    };
    &&& (out is Binding <==> source is Binding)
    &&& (requires_local <==> !covered)
}

pub open spec fn revocation_totals_result(
    stopped: u32, unresolved: u32, completed: bool, pending: u32, out: (u32, u32),
) -> bool {
    &&& out.1 as int == unresolved as int + pending
    &&& (completed ==> out.0 as int == stopped as int + 1)
    &&& (!completed ==> out.0 == stopped)
}

pub open spec fn revocation_member_bound(count: u32, out: bool) -> bool {
    !out <==> count > 64
}

pub open spec fn revocation_effect_bound(count: u32, out: bool) -> bool {
    !out <==> count > 128
}

pub open spec fn revocation_terminal_outcome(outcome: Option<EffectOutcome>, out: bool) -> bool {
    out <==> outcome == Some(EffectOutcome::CommitConfirmed) || outcome == Some(EffectOutcome::Rejected)
}

pub open spec fn revocation_decoded_id<T, E>(decoded: Result<T, E>, out: Result<T, ExecutionError>) -> bool {
    &&& (decoded is Ok ==> out == Ok(decoded->Ok_0))
    &&& (decoded is Err ==> out == Err(ExecutionError::AuthorityChanged))
}

pub open spec fn revocation_matching_id(requested: &str, observed: &str, out: Result<(), ExecutionError>) -> bool {
    &&& (out == Ok(()) <==> requested@ == observed@)
    &&& (out == Err(ExecutionError::EvidenceMismatch) <==> requested@ != observed@)
}

pub open spec fn revocation_execution_fields(key: &ExecutionKey) -> (Seq<char>, Seq<char>, u64, Seq<char>, Seq<char>, Seq<char>, u64) {
    (opaque_id_text(&key.command_id), digest_text(&key.command_fingerprint), number(key.dispatch_sequence),
     opaque_id_text(&key.prompt_id), opaque_id_text(&key.turn_id), opaque_id_text(&key.agent_id), number(key.attempt))
}

pub open spec fn retained_effect(
    effect: RevocationEffectIdentity<'_>,
    member: RevocationMemberIdentity<'_>,
    sequence: u64,
    after: u32,
    outcome: Option<EffectOutcome>,
    unresolved: u32,
    out: Option<(u32, u32)>,
) -> bool {
    let execution_matches = match member.member {
        MemberKey::Execution { execution } => {
            revocation_execution_fields(effect.execution) == revocation_execution_fields(execution)
                && receiver_keys_match(&effect.execution.receiver, &execution.receiver)
        },
        MemberKey::Release { .. } => false,
    };
    let retained = digest_text(effect.registration) == digest_text(member.registration)
        && release_basis(effect.grant) == release_basis(member.basis) && execution_matches
        && after < sequence <= member.effect_count && sequence == after as int + 1;
    let terminal = outcome == Some(EffectOutcome::CommitConfirmed)
        || outcome == Some(EffectOutcome::Rejected);
    &&& (out is Some <==> retained)
    &&& (out is Some ==> {
        let (cursor, outstanding) = out->Some_0;
        cursor == sequence
            && outstanding <= cursor
            && (terminal ==> outstanding == unresolved)
            && (!terminal ==> outstanding == unresolved as int + 1)
    })
}

pub open spec fn required_capability(
    allowed: bool, present: bool, granted_count: usize, out: Result<(), AccessError>,
) -> bool {
    &&& (out == Ok(()) <==> allowed)
    &&& (out == Err(AccessError::RevalidationRequired) <==> !allowed && present)
    &&& (out == Err(AccessError::NotFound) <==> !allowed && !present && granted_count == 0)
    &&& (out == Err(AccessError::Forbidden) <==> !allowed && !present && granted_count > 0)
}

pub open spec fn live_capability(
    independent: bool, present: bool, deadline_live: Option<bool>, out: bool,
) -> bool {
    !out <==> !independent && (!present || deadline_live == Some(false))
}

pub open spec fn personal_custody(caller: &SubjectId, owner: &ResourceOwner, out: bool) -> bool {
    match owner {
        ResourceOwner::Person { subject } => out <==> caller.0@ == subject.0@,
        _ => !out,
    }
}

pub open spec fn guild_launch_target_result(
    target: &ResourceTarget, capability: ResourceCapability, out: Result<ResourceCapability, AccessError>,
) -> bool {
    let allowed = if capability is ManageSandbox {
        target is Sandbox
    } else {
        target is Agent && (capability is Interact || capability is OperateAgent)
    };
    &&& (out == Ok(capability) <==> allowed)
    &&& (out == Err(AccessError::NotFound) <==> !allowed)
}

pub open spec fn guild_launch_owner_result(
    subject: &SubjectId, actual: &ResourceOwner, out: Result<(), AccessError>,
) -> bool {
    let personal = match actual {
        ResourceOwner::Person { subject: owner } => subject.0@ == owner.0@,
        ResourceOwner::Organization { .. } => false,
    };
    &&& (out == Ok(()) <==> personal)
    &&& (out == Err(AccessError::NotFound) <==> !personal)
}

pub open spec fn exact_subject(caller: &SubjectId, owner: &SubjectId, out: bool) -> bool {
    out <==> caller.0@ == owner.0@
}

pub open spec fn owner_capability(same_subject: bool, authorized: bool, out: bool) -> bool {
    &&& (out ==> same_subject && authorized)
    &&& (!out ==> !same_subject || !authorized)
}

pub open spec fn personal_owner_admission(
    caller: &SubjectId, owner: &SubjectId, capabilities: Seq<Capability>, admitted: bool,
) -> bool {
    admitted <==> caller.0@ == owner.0@ && capabilities.contains(Capability::UseOwnSandboxes)
}

pub open spec fn current_opening(
    same_source: bool, retained: &SubjectId, requested: &SubjectId, out: bool,
) -> bool {
    out <==> same_source && retained.0@ == requested.0@
}

pub open spec fn status_stage(
    participants: u32, stopped: u32, has_receipt: bool, out: Option<RevocationStage>,
) -> bool {
    &&& (out.is_none() <==> has_receipt && stopped != participants)
    &&& (out == Some(RevocationStage::Effective) <==> has_receipt && stopped == participants)
    &&& (out == Some(RevocationStage::EvidenceReceived) <==> !has_receipt && stopped == participants)
    &&& (out == Some(RevocationStage::Pending) <==> !has_receipt && stopped != participants)
}

pub open spec fn execution_page_limit_result(
    limit: u32, effect_after: Option<u32>, out: Result<i64, ExecutionError>,
) -> bool {
    let page_size = 1 <= limit <= 32;
    let cursor = effect_after is Some ==> effect_after->Some_0 <= 128;
    &&& (out is Ok <==> page_size && cursor)
    &&& (out is Ok ==> out->Ok_0 as int == limit as int)
    &&& (out is Err ==> out->Err_0 is Capacity)
}

pub open spec fn frozen_member_ordinals_result(
    after: u32, frozen: u32, out: Result<(i64, i64), ExecutionError>,
) -> bool {
    &&& (out is Ok <==> after <= frozen)
    &&& (out is Ok ==> out->Ok_0.0 as int == after as int && out->Ok_0.1 as int == frozen as int)
    &&& (out is Err ==> out->Err_0 is EvidenceMismatch)
}

pub open spec fn pending_revocation_bounds_result(
    after: Option<&Digest>, limit: u32, out: Result<(Option<&Digest>, i64), ExecutionError>,
) -> bool {
    &&& (out is Ok <==> 1 <= limit <= 32)
    &&& (out is Ok ==> out->Ok_0.0 == after && out->Ok_0.1 as int == limit as int)
    &&& (out is Err ==> out->Err_0 is Capacity)
}

pub open spec fn pending_revocation_plan_result(
    after: Option<&Digest>, limit: u32, out: Result<PendingRevocationPlan<'_>, ExecutionError>,
) -> bool {
    match out {
        Ok(plan) => {
            &&& 1 <= limit <= 32
            &&& plan.limit as int == limit as int
            &&& plan.phase.0@ == "phase"@ && plan.phase.1@ == "pending"@
            &&& plan.sort.0@ == "_id"@ && plan.sort.1 == 1
            &&& match (after, plan.after) {
                (None, None) => true,
                (Some(key), Some((field, comparison, retained))) =>
                    field@ == "_id"@ && comparison@ == "$gt"@ && retained == key,
                _ => false,
            }
        },
        Err(error) => (limit == 0 || limit > 32) && error is Capacity,
    }
}

pub open spec fn member_page_ordinal_result(
    expected: Option<u32>, observed: u32, out: Result<(), ExecutionError>,
) -> bool {
    &&& (out is Ok <==> expected == Some(observed))
    &&& (out is Err ==> out->Err_0 is Corrupt)
}

pub open spec fn member_page_check_tail_result(rows: usize, limit: u32, out: bool) -> bool {
    out <==> rows < limit
}

pub open spec fn member_page_end_result(next: Option<u32>, out: Result<(), ExecutionError>) -> bool {
    &&& (out is Ok <==> next is None)
    &&& (out is Err ==> out->Err_0 is Corrupt)
}

pub open spec fn erased_member_count_result(
    count: usize, out: Result<u32, ExecutionError>,
) -> bool {
    &&& (out is Ok <==> count <= u32::MAX)
    &&& (out is Ok ==> out->Ok_0 as int == count as int)
    &&& (out is Err ==> out->Err_0 is Corrupt)
}

pub open spec fn next_retained_ordinal_result(
    after: u32, frozen: u32, erased: Seq<u32>, out: Option<u32>,
) -> bool {
    match out {
        Some(next) => {
            &&& after < next <= frozen
            &&& !erased.contains(next)
            &&& forall |member: u32| after < member < next ==> #[trigger] erased.contains(member)
        },
        None => forall |member: u32| after < member <= frozen ==> #[trigger] erased.contains(member),
    }
}

pub open spec fn page_action(size: usize, awaiting_member: bool, out: PageAction) -> bool {
    &&& (out == PageAction::Read <==> 1 <= size && size <= 32)
    &&& (out == PageAction::End <==> size == 0 && !awaiting_member)
    &&& (out == PageAction::Corrupt <==> size > 32 || size == 0 && awaiting_member)
}

pub open spec fn retained_member_rule(
    expected: Option<u32>, observed: u32, member_epoch: Generation, frozen_epoch: Generation, out: bool,
) -> bool {
    out <==> expected == Some(observed) && number(member_epoch) == number(frozen_epoch)
}

pub open spec fn frozen_revocation_metadata_matches<I>(
    previous: &FrozenRevocation<'_, I>, current: &FrozenRevocation<'_, I>, out: bool,
) -> bool {
    let old_family = &previous.key.family;
    let new_family = &current.key.family;
    let same_family = digest_text(&old_family.origin) == digest_text(&new_family.origin)
        && opaque_id_text(&old_family.share_id) == opaque_id_text(&new_family.share_id)
        && number(old_family.generation) == number(new_family.generation);
    let same_operation = digest_text(&previous.key.operation_id) == digest_text(&current.key.operation_id)
        && number(previous.key.watermark) == number(current.key.watermark);
    let same_cohort = number(previous.epoch) == number(current.epoch) && previous.members == current.members;
    let same_window = (previous.frozen_at_unix_ms, previous.deadline_unix_ms)
        == (current.frozen_at_unix_ms, current.deadline_unix_ms);
    out <==> same_family && same_operation && same_cohort && same_window
}

pub open spec fn erased_ordinals_preserved(previous: Seq<u32>, current: Seq<u32>, out: bool) -> bool {
    out <==> forall |i: int| 0 <= i < previous.len() ==> current.contains(#[trigger] previous[i])
}

pub open spec fn refresh_action(
    previous: Seq<u32>, current: Seq<u32>, out: RevocationRefresh,
) -> bool {
    let removed = exists |i: int| 0 <= i < previous.len() && !current.contains(#[trigger] previous[i]);
    let added = exists |i: int| 0 <= i < current.len() && !previous.contains(#[trigger] current[i]);
    &&& (out == RevocationRefresh::Mismatch <==> removed)
    &&& (out == RevocationRefresh::Reuse <==> !removed && !added)
    &&& (out == RevocationRefresh::Retry <==> !removed && added)
}

pub open spec fn revocation_read_result<T, O, E>(
    projected: Result<T, E>, current: Result<(O, RevocationRefresh), E>,
    mismatch: E, out: Result<RevocationRead<T, O>, E>,
) -> bool {
    let unchanged = match projected {
        Ok(projection) => Ok(RevocationRead::Reuse(projection)),
        Err(error) => Err(error),
    };
    match current {
        Err(error) => out == Err(error),
        Ok((_, RevocationRefresh::Mismatch)) => out == Err(mismatch),
        Ok((operation, RevocationRefresh::Retry)) => out == Ok(RevocationRead::Retry(operation)),
        Ok((_, RevocationRefresh::Reuse)) => out == unchanged,
    }
}

pub open spec fn persisted_millis(millis: u128, out: Option<u64>) -> bool {
    &&& (out.is_some() <==> millis <= i64::MAX)
    &&& (out.is_some() ==> out.unwrap() as int == millis as int)
}

#[verifier::prophetic]
pub open spec fn one_access_answer<T, F: FnOnce() -> T>(observe: F) -> bool {
    &&& observe.requires(())
    &&& forall |left: T, right: T| #[trigger] observe.ensures((), left) && #[trigger] observe.ensures((), right)
        ==> left == right
}

#[verifier::prophetic]
pub open spec fn binding_session_answer<'a, T, F: FnOnce(&'a T) -> bool>(
    candidate: Option<&'a T>, caller_matches: F,
) -> bool {
    candidate is Some ==> {
        let args = (candidate->Some_0,);
        &&& caller_matches.requires(args)
        &&& !(caller_matches.ensures(args, true) && caller_matches.ensures(args, false))
    }
}

#[verifier::prophetic]
pub open spec fn binding_lineage_result<S, P, E, F: FnOnce() -> E>(
    evidence: Result<bool, E>, snapshot: S, binding: P, hidden: F, out: Result<(S, P), E>,
) -> bool {
    &&& (evidence == Ok(true) <==> out == Ok((snapshot, binding)))
    &&& (evidence is Err ==> out == Err(evidence->Err_0))
    &&& (evidence == Ok(false) ==> out is Err && hidden.ensures((), out->Err_0))
}

pub open spec fn eligible_home_edit(
    owner: bool, current_link: bool, out: Result<(), AccessError>,
) -> bool {
    &&& (out == Ok(()) <==> owner || current_link)
    &&& (out == Err(AccessError::Forbidden) <==> !owner && !current_link)
}

pub open spec fn home_owner_grant(out: ResourceCapability) -> bool {
    out == ResourceCapability::ManageSharing
}

pub open spec fn retained_home_revision_witness(revisions: Seq<(String, u64)>, id: &str, revision: u64) -> bool {
    exists |i: int| 0 <= i < revisions.len() && (#[trigger] revisions[i]).0@ == id@ && revisions[i].1 == revision
}

pub open spec fn retained_home_revision(revisions: Seq<(String, u64)>, id: &str, revision: u64, out: bool) -> bool {
    out <==> retained_home_revision_witness(revisions, id, revision)
}

pub open spec fn home_subject_witness(accepted: Seq<SubjectId>, subject: &SubjectId) -> bool {
    exists |i: int| 0 <= i < accepted.len() && (#[trigger] accepted[i]).0@ == subject.0@
}

pub open spec fn accepted_home_subject_result(accepted: Option<&[SubjectId]>, subject: &SubjectId, out: bool) -> bool {
    out <==> accepted is Some && home_subject_witness(accepted->Some_0@, subject)
}

pub open spec fn home_link_evidence(
    mode: ShareMode, live: bool, retained_revision: bool, accepted: bool, out: bool,
) -> bool {
    out <==> mode == ShareMode::ViewWrite && live && retained_revision && accepted
}

#[verifier::prophetic]
pub open spec fn share_observations<F: Fn(usize) -> bool>(count: usize, accepts: F) -> bool {
    &&& forall |i: usize| i < count ==> #[trigger] accepts.requires((i,))
    &&& forall |i: usize| i < count && #[trigger] accepts.ensures((i,), false)
        ==> !accepts.ensures((i,), true)
}

#[verifier::prophetic]
pub open spec fn share_witness<F: Fn(usize) -> bool>(count: usize, accepts: F) -> bool {
    exists |i: usize| i < count && #[trigger] accepts.ensures((i,), true)
}

pub open spec fn accepted_binding_credential<T>(
    source: &CredentialSource<T>,
    issuer: &str,
    first: Option<Capability>,
    second: Option<Capability>,
    actor: &ResourceActor,
    caller: &str,
    out: bool,
) -> bool {
    let matches_caller = match actor {
        ResourceActor::Api { subject, delegation_id: None } => subject.0@ == caller@,
        _ => false,
    };
    out <==> source is Binding && issuer@ == "binding:local"@ && first == Some(Capability::UseBindingConversations)
        && second is None && matches_caller
}

pub open spec fn ordinary_binding_target(target: &ResourceTarget, out: Option<(&AgentId, bool)>) -> bool {
    match target {
        ResourceTarget::Agent { agent_id } =>
            out is Some && out->Some_0.0 == agent_id && !out->Some_0.1,
        _ => out is None,
    }
}

pub open spec fn capacity_preflight_target<T>(
    requested: AgentId, out: (ResourceTarget, ResourceCapability, AccessPurpose<T>),
) -> bool {
    &&& out.0 == ResourceTarget::Agent { agent_id: requested }
    &&& out.1 == ResourceCapability::OperateAgent
    &&& out.2 is Read
}

pub open spec fn exact_binding_lineage(
    actual: &BindingLineage<'_>, expected: &BindingLineage<'_>, out: bool,
) -> bool {
    let same_owner = match (actual.owner, expected.owner) {
        (ResourceOwner::Person { subject: a }, ResourceOwner::Person { subject: b })
        | (ResourceOwner::Organization { subject: a }, ResourceOwner::Organization { subject: b }) =>
            a.0@ == b.0@,
        _ => false,
    };
    out <==> same_owner
        && actual.sandbox.0@ == expected.sandbox.0@
        && actual.workspace.0@ == expected.workspace.0@
        && actual.worktree.0@ == expected.worktree.0@
        && actual.agent.0@ == expected.agent.0@
        && actual.agent_owner.0@ == expected.agent_owner.0@
}

pub open spec fn exact_binding_caller(
    requested: &SubjectId, observed: &SubjectId,
    requested_grants: Seq<Capability>, observed_grants: Seq<Capability>, out: bool,
) -> bool {
    out <==> requested.0@ == observed.0@ && requested_grants == observed_grants
}

pub open spec fn deferred_standing_result<T, E>(outcome: Result<Option<T>, E>, out: Result<(), DeferredStandingRefusal>) -> bool {
    &&& (out == Err(DeferredStandingRefusal::Unavailable) <==> outcome.is_err())
    &&& (out == Err(DeferredStandingRefusal::Erasing) <==> outcome == Ok(None))
    &&& (out == Ok(()) <==> (outcome is Ok && outcome->Ok_0 is Some))
}

pub open spec fn claimed_standing_result<T, E>(
    outcome: Option<Result<Option<T>, E>>, out: Result<(), DeferredStandingRefusal>,
) -> bool {
    &&& (outcome is None ==> out == Ok(()))
    &&& (outcome is Some ==> deferred_standing_result(outcome->Some_0, out))
}

pub open spec fn opening_availability<T, E>(erasing: Result<bool, E>, custody: T, out: Result<Option<T>, E>) -> bool {
    &&& (out == Ok(Some(custody)) <==> erasing == Ok(false))
    &&& (out == Ok(None) <==> erasing == Ok(true))
    &&& (erasing is Err ==> out == Err(erasing->Err_0))
}

pub open spec fn joined_opening_result<T, E, J>(joined: Result<Result<T, E>, J>, unavailable: E, out: Result<T, E>) -> bool {
    &&& (joined is Ok ==> out == joined->Ok_0)
    &&& (joined is Err ==> out == Err(unavailable))
}

pub open spec fn opening_publication_result<T, E>(outcome: &Result<Option<T>, E>, out: Option<&T>) -> bool {
    let successful = outcome is Ok && outcome->Ok_0 is Some;
    (out is Some <==> successful)
        && (successful ==> *(out->Some_0) == outcome->Ok_0->Some_0)
}

pub open spec fn capability_revalidation_deadline<T>(independent: bool, deadline: Option<T>, out: Option<T>) -> bool {
    &&& (out is Some <==> !independent && deadline is Some)
    &&& (out is Some ==> out->Some_0 == deadline->Some_0)
}

pub open spec fn observation_order<T>(stored: Seq<T>, borrowed: Seq<T>) -> bool {
    borrowed =~= stored
}

pub open spec fn independent_observation<C, B>(
    capabilities: Vec<C>, basis: B, out: Option<(Vec<C>, B)>,
) -> bool {
    &&& (out is Some <==> capabilities@.len() > 0)
    &&& (out is Some ==> {
        let (observed, source) = out->Some_0;
        observed@ =~= capabilities@ && source == basis
    })
}

pub open spec fn binding_opening_result<A, B>(
    custody: bool,
    agent: Option<A>,
    authority: Option<B>,
    out: Result<(A, B), BindingOpeningRefusal>,
) -> bool {
    let visible = custody && agent is Some;
    &&& (out == Err(BindingOpeningRefusal::Hidden) <==> !visible)
    &&& (out == Err(BindingOpeningRefusal::Unavailable) <==> visible && authority is None)
    &&& (out is Ok <==> visible && authority is Some)
    &&& (out is Ok ==> out->Ok_0 == (agent->Some_0, authority->Some_0))
}

#[verifier::prophetic]
pub open spec fn binding_session_result<'a, T, F: FnOnce(&'a T) -> bool>(
    candidate: Option<&'a T>, caller_matches: F, out: Option<&'a T>,
) -> bool {
    &&& (candidate is None ==> out is None)
    &&& (out is Some ==> out == candidate)
    &&& (candidate is Some ==> caller_matches.ensures((candidate->Some_0,), out is Some))
}

pub open spec fn principal_actor_identity(
    actor: &ResourceActor, caller: &SubjectId, out: bool,
) -> bool {
    match actor {
        ResourceActor::Trigger { subject, .. } => out <==> subject.0@ == caller.0@,
        _ => {
            let ordinary = cma_types::resource_access::ordinary_subject_spec(actor);
            out <==> ordinary is Some && ordinary->Some_0.0@ == caller.0@
        },
    }
}

pub open spec fn actor_delegation_identity(actor: &ResourceActor, out: Option<&str>) -> bool {
    match actor {
        ResourceActor::Api { delegation_id: Some(grant), .. } =>
            out is Some && out->Some_0@ == grant@,
        _ => out is None,
    }
}

pub open spec fn retained_principal(
    request_window: Option<(i128, i128)>, credential: &CredentialContext,
    caller: &SubjectId, actor: &ResourceActor, out: bool,
) -> bool {
    let live = request_window is None || request_window->Some_0.0 < request_window->Some_0.1;
    let fields = cma_types::resource_access::credential_validation(credential, Ok(()));
    out <==> live && fields && caller.0@ == credential.subject.0@
        && principal_actor_identity(actor, caller, true)
}

pub open spec fn delegated_principal(
    actor_grant: bool, matching_custody: bool, delegated_custody: bool, out: bool,
) -> bool {
    &&& (actor_grant ==> (out <==> matching_custody))
    &&& (!actor_grant ==> (out <==> !delegated_custody))
}

pub open spec fn actor_grant_custody<T>(
    source: &CredentialSource<T>, actor_grant: Option<&CredentialSource<T>>, out: DelegationCustody,
) -> bool {
    let exact = match (source, actor_grant) {
        (
            CredentialSource::Delegated { grant_digest: admitted },
            Some(CredentialSource::Delegated { grant_digest: attributed }),
        ) => admitted@ =~= attributed@,
        _ => false,
    };
    &&& (out.actor_grant <==> actor_grant is Some)
    &&& (out.delegated_custody <==> source is Delegated)
    &&& (out.matching_custody <==> exact)
}

#[verifier::prophetic]
pub open spec fn principal_custody<F: FnOnce() -> DelegationCustody>(
    identity: bool, observe_delegation: F, out: bool,
) -> bool {
    &&& (!identity ==> !out)
    &&& (identity ==> exists |custody: DelegationCustody| {
        &&& #[trigger] observe_delegation.ensures((), custody)
        &&& delegated_principal(custody.actor_grant, custody.matching_custody, custody.delegated_custody, out)
    })
}

pub open spec fn request_bound_authority<T>(purpose: AccessPurpose<T>, now: i128, expires_at: i128, out: bool) -> bool {
    out <==> purpose is Read && now < expires_at
}

pub open spec fn capability_groups(
    grant: CapabilityGrant,
    view: (bool, bool, bool, bool),
    interaction: (bool, bool, bool),
    management: (bool, bool, bool),
) -> bool {
    &&& (grant.view_details, grant.view_history, grant.view_artifacts, grant.view_files) == view
    &&& (grant.interact, grant.resolve_approval, grant.operate_agent) == interaction
    &&& (grant.manage_sandbox, grant.manage_bridge, grant.manage_sharing) == management
}

#[verifier::prophetic]
pub open spec fn authority_opening_result<F: FnOnce() -> CapabilityGrant>(
    same_owner: bool, use_own: bool, operator: F, out: AuthorityOpening,
) -> bool {
    let personal = same_owner && use_own;
    &&& (out is Personal <==> personal)
    &&& match out {
        AuthorityOpening::Personal(grant) => owner_grant_result(grant),
        AuthorityOpening::Scoped { independent, read_grants } => {
            &&& read_grants == use_own
            &&& operator.ensures((), independent)
        },
    }
}

pub open spec fn short_read_retention(out: CapabilityGrant) -> bool {
    capability_groups(out, (true, true, false, false), (false, false, false), (false, false, false))
}

pub open spec fn short_read_projection(retained: CapabilityGrant, out: (CapabilityGrant, CapabilityGrant)) -> bool {
    &&& capability_groups(out.1, (false, false, false, false), (false, false, false), (false, false, false))
    &&& capability_groups(
        out.0,
        (retained.view_details, retained.view_history, false, false),
        (false, false, false),
        (false, false, false),
    )
}

pub open spec fn selected_key_rule<T>(granted: bool, key: T, selected: Option<T>) -> bool {
    &&& (selected is Some <==> granted)
    &&& (granted ==> selected == Some(key))
}

pub open spec fn selected_grant_keys(
    grant: CapabilityGrant, selected: Seq<Option<ResourceCapability>>,
) -> bool {
    &&& selected.len() == 10
    &&& selected_key_rule(grant.view_details, ResourceCapability::ViewDetails, selected[0])
    &&& selected_key_rule(grant.view_history, ResourceCapability::ViewHistory, selected[1])
    &&& selected_key_rule(grant.view_artifacts, ResourceCapability::ViewArtifacts, selected[2])
    &&& selected_key_rule(grant.view_files, ResourceCapability::ViewFiles, selected[3])
    &&& selected_key_rule(grant.interact, ResourceCapability::Interact, selected[4])
    &&& selected_key_rule(grant.resolve_approval, ResourceCapability::ResolveApproval, selected[5])
    &&& selected_key_rule(grant.operate_agent, ResourceCapability::OperateAgent, selected[6])
    &&& selected_key_rule(grant.manage_sandbox, ResourceCapability::ManageSandbox, selected[7])
    &&& selected_key_rule(grant.manage_bridge, ResourceCapability::ManageBridge, selected[8])
    &&& selected_key_rule(grant.manage_sharing, ResourceCapability::ManageSharing, selected[9])
}

pub open spec fn share_revision_sequence(
    contributions: Seq<Option<ShareContribution<'_>>>,
) -> Seq<(Seq<char>, u64)>
    decreases contributions.len()
{
    if contributions.len() == 0 {
        Seq::empty()
    } else {
        let before = share_revision_sequence(contributions.drop_last());
        match contributions.last() {
            Some(entry) => before.push((entry.share.id@, entry.share.revision)),
            None => before,
        }
    }
}

pub open spec fn combined_share_grants(
    initial: CapabilityGrant, contributions: Seq<Option<ShareContribution<'_>>>,
) -> CapabilityGrant
    decreases contributions.len()
{
    if contributions.len() == 0 {
        initial
    } else {
        let before = combined_share_grants(initial, contributions.drop_last());
        match contributions.last() {
            Some(entry) => CapabilityGrant {
                view_details: before.view_details || entry.grant.view_details,
                view_history: before.view_history || entry.grant.view_history,
                view_artifacts: before.view_artifacts || entry.grant.view_artifacts,
                view_files: before.view_files || entry.grant.view_files,
                interact: before.interact || entry.grant.interact,
                resolve_approval: before.resolve_approval || entry.grant.resolve_approval,
                operate_agent: before.operate_agent || entry.grant.operate_agent,
                manage_sandbox: before.manage_sandbox || entry.grant.manage_sandbox,
                manage_bridge: before.manage_bridge || entry.grant.manage_bridge,
                manage_sharing: before.manage_sharing || entry.grant.manage_sharing,
            },
            None => before,
        }
    }
}

pub open spec fn ordered_share_fold(
    initial: CapabilityGrant, contributions: Seq<Option<ShareContribution<'_>>>,
    grants: CapabilityGrant, revisions: Seq<(String, u64)>,
) -> bool {
    &&& grants == combined_share_grants(initial, contributions)
    &&& revisions.len() == share_revision_sequence(contributions).len()
    &&& forall |i: int| 0 <= i < revisions.len() ==>
        ((#[trigger] revisions[i]).0@, revisions[i].1) == share_revision_sequence(contributions)[i]
}

pub open spec fn observed_share_fields(share: &ResourceShare, out: ResourceGrantObservation) -> bool {
    &&& out.id@ == share.id@
    &&& out.revision == share.revision
    &&& out.mode == share.mode
    &&& match (out.selector, share.selector) {
        (ResourceSelector::Agent { agent_id: observed }, ResourceSelector::Agent { agent_id: actual }) =>
            observed.0@ == actual.0@,
        (ResourceSelector::Sandbox { sandbox_id: observed }, ResourceSelector::Sandbox { sandbox_id: actual }) =>
            observed.0@ == actual.0@,
        _ => false,
    }
}

pub open spec fn membership_audit_fields(
    credential: &CredentialContext, organization: &SubjectId, role: OrganizationRole,
    times: (&str, &str), share: Option<&ResourceShare>, capabilities: Seq<ResourceCapability>,
    out: ResourceAuthorityObservation,
) -> bool {
    &&& out.capabilities@ == capabilities
    &&& match out.basis {
        ResourceAuthorizationBasis::Organization {
            issuer, organization: actual, role: held_role, observed_at, expires_at, share: actual_share,
        } => {
            &&& issuer@ == credential.issuer@
            &&& actual.0@ == organization.0@
            &&& held_role == role
            &&& observed_at@ == times.0@
            &&& expires_at@ == times.1@
            &&& match (share, actual_share) {
                (None, None) => true,
                (Some(expected), Some(actual)) => observed_share_fields(expected, actual),
                _ => false,
            }
        },
        _ => false,
    }
}

pub open spec fn direct_audit_fields(
    subject: &SubjectId, share: &ResourceShare, capabilities: Seq<ResourceCapability>,
    out: ResourceAuthorityObservation,
) -> bool {
    &&& out.capabilities@ == capabilities
    &&& match out.basis {
        ResourceAuthorizationBasis::ShareRecipient { subject: actual, share: observed } => {
            &&& actual.0@ == subject.0@
            &&& observed_share_fields(share, observed)
        },
        _ => false,
    }
}

pub open spec fn grant_union(
    retained: CapabilityGrant, incoming: CapabilityGrant, out: CapabilityGrant,
) -> bool {
    capability_groups(
        out,
        (
            retained.view_details || incoming.view_details,
            retained.view_history || incoming.view_history,
            retained.view_artifacts || incoming.view_artifacts,
            retained.view_files || incoming.view_files,
        ),
        (
            retained.interact || incoming.interact,
            retained.resolve_approval || incoming.resolve_approval,
            retained.operate_agent || incoming.operate_agent,
        ),
        (
            retained.manage_sandbox || incoming.manage_sandbox,
            retained.manage_bridge || incoming.manage_bridge,
            retained.manage_sharing || incoming.manage_sharing,
        ),
    )
}

pub open spec fn view_grant_result(files: bool, out: CapabilityGrant) -> bool {
    capability_groups(out, (true, true, true, files), (false, false, false), (false, false, false))
}

pub open spec fn interaction_grant_result(out: CapabilityGrant) -> bool {
    capability_groups(out, (false, false, false, false), (true, true, true), (false, false, false))
}

pub open spec fn owner_grant_result(out: CapabilityGrant) -> bool {
    capability_groups(out, (true, true, true, true), (true, true, true), (true, true, true))
}

pub open spec fn binding_grant_result(revive_parent: bool, out: CapabilityGrant) -> bool {
    capability_groups(
        out,
        (!revive_parent, !revive_parent, false, false),
        (!revive_parent, false, !revive_parent),
        (revive_parent, false, false),
    )
}

pub open spec fn operator_capabilities(read_all: bool, control_any: bool, out: CapabilityGrant) -> bool {
    let visible = read_all || control_any;
    capability_groups(
        out,
        (visible, visible, visible, visible),
        (control_any, control_any, control_any),
        (control_any, false, false),
    )
}

pub open spec fn organization_owner_capabilities(role: OrganizationRole, out: CapabilityGrant) -> bool {
    let admin = role is Admin;
    capability_groups(out, (true, true, true, true), (admin, admin, admin), (admin, admin, admin))
}

pub open spec fn link_capabilities(mode: ShareMode, out: CapabilityGrant) -> bool {
    let view_write = mode is ViewWrite;
    capability_groups(
        out,
        (true, true, true, true),
        (view_write, view_write, view_write),
        (false, false, false),
    )
}

pub open spec fn guild_launch_authority(needed: ResourceCapability, out: ([ResourceCapability; 1], bool)) -> bool {
    out.1 && out.0@ =~= seq![needed]
}

pub open spec fn direct_link_lifetime(seconds: u64) -> bool {
    seconds == 30
}

pub open spec fn organization_share_profile(
    selector: &ResourceSelector, access: OrganizationShareGrant, out: CapabilityGrant,
) -> bool {
    let whole_sandbox = selector is Sandbox;
    let interaction = access is AgentInteraction || access is SandboxManagement;
    capability_groups(
        out,
        (true, true, true, whole_sandbox),
        (interaction, interaction, interaction),
        (access is SandboxManagement, false, false),
    )
}

pub open spec fn shared_capabilities(
    files: bool, access: OrganizationShareGrant, out: CapabilityGrant,
) -> bool {
    let interact = access is AgentInteraction || access is SandboxManagement;
    capability_groups(
        out,
        (true, true, true, files),
        (interact, interact, interact),
        (access is SandboxManagement, false, false),
    )
}

pub open spec fn organization_share_grant(
    role_share: bool, admin: bool, whole: bool, isolated: bool, full_grant: bool,
    result: OrganizationShareGrant,
) -> bool {
    let write = role_share && admin && (whole || isolated || full_grant);
    &&& (result == OrganizationShareGrant::ViewOnly <==> !write)
    &&& (result == OrganizationShareGrant::AgentInteraction <==> write && !whole)
    &&& (result == OrganizationShareGrant::SandboxManagement <==> write && whole)
}

pub open spec fn active_share_result(
    valid: bool, same_owner: bool, unrevoked: bool, covers: bool, out: bool,
) -> bool {
    !out <==> !valid || !same_owner || !unrevoked || !covers
}

pub open spec fn sandbox_support_result(
    active: bool,
    selector: &ResourceSelector,
    sandbox: &SandboxId,
    mode: ShareMode,
    granted_org: &SubjectId,
    requested_org: &SubjectId,
    out: bool,
) -> bool {
    let covers_sandbox = match selector {
        ResourceSelector::Sandbox { sandbox_id } => sandbox_id.0@ == sandbox.0@,
        _ => false,
    };
    out <==> active && covers_sandbox && mode is OrgRoles && granted_org.0@ == requested_org.0@
}

pub open spec fn share_scope_result(
    owner: &ResourceOwner, selector: Option<&ResourceSelector>, scope: &ResourceScope, out: bool,
) -> bool {
    let same_owner = match (owner, scope.owner) {
        (ResourceOwner::Person { subject: a }, ResourceOwner::Person { subject: b })
        | (ResourceOwner::Organization { subject: a }, ResourceOwner::Organization { subject: b }) =>
            a.0@ == b.0@,
        _ => false,
    };
    let target_covered = match selector {
        None => true,
        Some(ResourceSelector::Sandbox { sandbox_id }) => sandbox_id.0@ == scope.sandbox_id.0@,
        Some(ResourceSelector::Agent { agent_id }) => scope.agent_id is Some
            && agent_id.0@ == scope.agent_id->Some_0.0@,
    };
    out <==> same_owner && target_covered
}

pub open spec fn selected_share_recipient<T>(
    link: Option<(bool, Option<T>)>, legacy_organization: T, out: ShareRecipient<T>,
) -> bool {
    &&& (out is Unaccepted <==> link is Some && !link->Some_0.0)
    &&& (out is Link <==> link is Some && link->Some_0.0)
    &&& (out is Link ==> out == ShareRecipient::Link { organization: link->Some_0.1 })
    &&& (out is Organization <==> link is None)
    &&& (out is Organization ==> out == ShareRecipient::Organization(legacy_organization))
}

pub open spec fn share_recipient_fields(
    share: &ResourceShare, subject: &SubjectId, out: ShareRecipient<&SubjectId>,
) -> bool {
    match share.link {
        None => out == ShareRecipient::Organization(&share.target_org_id),
        Some(link) => {
            if exists |i: int| 0 <= i < link.accepted_subjects@.len()
                && (#[trigger] link.accepted_subjects@[i]).0@ == subject.0@
            {
                match link.audience {
                    AgentShareAudience::Organization { organization_id } =>
                        out == ShareRecipient::Link { organization: Some(&organization_id) },
                    _ => out == ShareRecipient::Link { organization: None },
                }
            } else {
                out is Unaccepted
            }
        },
    }
}

pub open spec fn share_recipient_organizations(
    shares: Seq<ResourceShare>, caller: &SubjectId,
) -> Seq<&SubjectId>
    decreases shares.len()
{
    if shares.len() == 0 {
        Seq::empty()
    } else {
        let before = share_recipient_organizations(shares.drop_last(), caller);
        let share = shares.last();
        match share.link {
            None => before.push(&share.target_org_id),
            Some(link) => match link.audience {
                AgentShareAudience::Organization { organization_id }
                    if exists |i: int| 0 <= i < link.accepted_subjects@.len()
                        && (#[trigger] link.accepted_subjects@[i]).0@ == caller.0@
                    => before.push(&organization_id),
                _ => before,
            },
        }
    }
}

pub open spec fn observation_recipients_result(
    shares: Seq<ResourceShare>, owner: &ResourceOwner, caller: &SubjectId, out: Seq<&SubjectId>,
) -> bool {
    let shared = share_recipient_organizations(shares, caller);
    match owner {
        ResourceOwner::Organization { subject } => out == shared.push(&subject),
        ResourceOwner::Person { .. } => out == shared,
    }
}

pub open spec fn current_policy_share(share: &ResourceShare, scope: &ResourceScope) -> bool {
    &&& cma_types::resource_access::resource_share_validation(share, true)
    &&& share.revoked_at is None
    &&& share_scope_result(&share.owner, Some(&share.selector), scope, true)
}

pub open spec fn policy_share_check(
    share: &ResourceShare, scope: &ResourceScope, subject: &SubjectId,
    out: Option<CheckedPolicyShare<'_>>,
) -> bool {
    &&& (out is Some <==> current_policy_share(share, scope))
    &&& (out is Some ==> out->Some_0.share == share
        && share_recipient_fields(share, subject, out->Some_0.recipient)
        && out->Some_0.membership_organization == match out->Some_0.recipient {
            ShareRecipient::Organization(organization) => Some(organization),
            ShareRecipient::Link { organization } => organization,
            ShareRecipient::Unaccepted => None,
        })
}

pub open spec fn policy_share_checks(
    shares: Seq<ResourceShare>, scope: &ResourceScope, subject: &SubjectId,
    out: Seq<Option<CheckedPolicyShare<'_>>>,
) -> bool {
    &&& out.len() == shares.len()
    &&& forall |i: int| 0 <= i < shares.len()
        ==> policy_share_check(&shares[i], scope, subject, #[trigger] out[i])
}

pub open spec fn compatible_policy_share(
    share: &ResourceShare, scope: &ResourceScope, target_org: &SubjectId,
) -> bool {
    &&& cma_types::resource_access::resource_share_validation(share, true)
    &&& share.revoked_at is None
    &&& share_scope_result(&share.owner, None, scope, true)
    &&& share.mode is OrgRoles
    &&& share.target_org_id.0@ == target_org.0@
    &&& match share.selector {
        ResourceSelector::Sandbox { sandbox_id } => sandbox_id.0@ == scope.sandbox_id.0@,
        ResourceSelector::Agent { .. } => false,
    }
}

pub open spec fn organization_share_contribution(
    share: &ResourceShare, scope: &ResourceScope, role: OrganizationRole,
    shares: Seq<ResourceShare>, out: ShareContribution<'_>,
) -> bool {
    let whole = share.selector is Sandbox;
    let linked = exists |i: int| 0 <= i < shares.len()
        && compatible_policy_share(&(#[trigger] shares[i]), scope, &share.target_org_id);
    let interaction = share.mode is OrgRoles && role is Admin
        && (whole || scope.sharing_isolation is IndependentlyIsolated || linked);
    &&& out.share == share
    &&& capability_groups(out.grant, (true, true, true, whole),
        (interaction, interaction, interaction), (interaction && whole, false, false))
}

pub open spec fn link_share_contribution(share: &ResourceShare, out: ShareContribution<'_>) -> bool {
    out.share == share && link_capabilities(share.mode, out.grant)
}

pub open spec fn retained_share_membership<T>(
    audience: &SubjectId, membership: Option<ShareMembership<'_, T>>,
) -> bool {
    membership is Some && membership->Some_0.organization.0@ == audience.0@
}

pub open spec fn checked_share_contribution<T>(
    checked: CheckedPolicyShare<'_>, scope: &ResourceScope, shares: Seq<ResourceShare>,
    membership: Option<ShareMembership<'_, T>>,
    out: Option<(ShareContribution<'_>, Option<T>)>,
) -> bool {
    match checked.recipient {
        ShareRecipient::Unaccepted => out is None,
        ShareRecipient::Link { organization: None } => {
            &&& out is Some
            &&& out->Some_0.1 is None
            &&& link_share_contribution(checked.share, out->Some_0.0)
        },
        ShareRecipient::Link { organization: Some(organization) } => {
            let authorized = retained_share_membership(organization, membership);
            &&& (out is Some <==> authorized)
            &&& (authorized ==> out->Some_0.1 == Some(membership->Some_0.evidence)
                && link_share_contribution(checked.share, out->Some_0.0))
        },
        ShareRecipient::Organization(organization) => {
            let authorized = retained_share_membership(organization, membership);
            &&& (out is Some <==> authorized)
            &&& (authorized ==> out->Some_0.1 == Some(membership->Some_0.evidence)
                && organization_share_contribution(
                    checked.share, scope, membership->Some_0.role, shares, out->Some_0.0,
                ))
        },
    }
}

pub open spec fn revalidation_refusal(usable: bool, stale_candidate: bool, out: bool) -> bool {
    out <==> stale_candidate && !usable
}

pub open spec fn accumulated_membership_result<T, E>(
    observed: Result<Option<T>, E>, stale: bool, out: (Option<T>, bool),
) -> bool {
    &&& (out.1 <==> stale || observed is Err)
    &&& (observed is Err ==> out.0 is None)
    &&& (observed is Ok ==> out.0 == observed->Ok_0)
}

pub open spec fn operation_membership_result(start: Option<i128>, observed: i128, now: i128, out: bool) -> bool {
    !out <==> start is Some && (start->Some_0 > now || start->Some_0 > observed)
}

pub open spec fn fresh_membership(single: bool, current: bool, observed_in_operation: bool, out: bool) -> bool {
    !out <==> !single || !current || !observed_in_operation
}

pub open spec fn selected_membership_result<T, E>(
    candidate: Option<MatchedMembership<T>>, stale: E, out: Result<Option<T>, E>,
) -> bool {
    match candidate {
        None => out == Ok(None),
        Some(evidence) => {
            let accepted = evidence.single && evidence.current && evidence.observed_in_operation;
            &&& (accepted ==> out == Ok(Some(evidence.evidence)))
            &&& (!accepted ==> out == Err(stale))
        },
    }
}

#[verifier::prophetic]
pub open spec fn membership_observations<F: Fn(usize) -> bool>(count: usize, matches: F) -> bool {
    &&& forall |i: usize| i < count ==> #[trigger] matches.requires((i,))
    &&& forall |i: usize| i < count && #[trigger] matches.ensures((i,), false)
        ==> !matches.ensures((i,), true)
}

pub open spec fn evidence_matches(
    evidence: (&SubjectId, &CredentialContext),
    organization: &SubjectId,
    credential: &CredentialContext,
) -> bool {
    evidence.0.0@ == organization.0@ && membership_credential_result(evidence.1, credential, true)
}

pub open spec fn first_membership(
    evidence: Seq<(&SubjectId, &CredentialContext)>,
    organization: &SubjectId,
    credential: &CredentialContext,
    limit: int,
    first: Option<usize>,
) -> bool {
    match first {
        None => forall |i: int| 0 <= i < limit
            ==> !evidence_matches(#[trigger] evidence[i], organization, credential),
        Some(index) => index < limit && evidence_matches(evidence[index as int], organization, credential)
            && forall |i: int| 0 <= i < index
                ==> !evidence_matches(#[trigger] evidence[i], organization, credential),
    }
}

pub open spec fn match_count_unique(
    evidence: Seq<(&SubjectId, &CredentialContext)>,
    organization: &SubjectId,
    credential: &CredentialContext,
    limit: int,
    first: Option<usize>,
) -> bool {
    forall |i: int| 0 <= i < limit && evidence_matches(#[trigger] evidence[i], organization, credential)
        ==> first is Some && first->Some_0 == i
}

pub open spec fn membership_match_result(
    evidence: Seq<(&SubjectId, &CredentialContext)>,
    organization: &SubjectId,
    credential: &CredentialContext,
    out: Option<(usize, bool)>,
) -> bool {
    match out {
        None => first_membership(evidence, organization, credential, evidence.len() as int, None),
        Some((index, unique)) => {
            &&& first_membership(evidence, organization, credential, evidence.len() as int, Some(index))
            &&& (unique <==> match_count_unique(
                evidence, organization, credential, evidence.len() as int, Some(index),
            ))
        },
    }
}

pub open spec fn request_bound_expiration_result<T>(source: &CredentialSource<T>, out: Option<T>) -> bool {
    &&& (out is Some <==> source is RequestBoundRead)
    &&& match source {
        CredentialSource::RequestBoundRead { expires_at } => out == Some(*expires_at),
        _ => true,
    }
}

pub open spec fn credential_expiry_fields<T>(source: &CredentialSource<T>, out: Option<T>) -> bool {
    match source {
        CredentialSource::Independent { expires_at } => out == *expires_at,
        CredentialSource::RequestBoundRead { expires_at } => out == Some(*expires_at),
        _ => out is None,
    }
}

pub open spec fn credential_deadline_result<T>(observed: T, projected: Option<T>, out: T) -> bool {
    &&& (projected is None ==> out == observed)
    &&& (projected is Some ==> out == projected->Some_0)
}

pub open spec fn membership_credential_result(retained: &CredentialContext, requested: &CredentialContext, out: bool) -> bool {
    out <==> (retained.issuer@, retained.subject.0@, retained.credential_id@)
        == (requested.issuer@, requested.subject.0@, requested.credential_id@)
}

pub open spec fn current_membership(facts: MembershipFreshness<'_>, out: bool) -> bool {
    let same_authority = membership_credential_result(facts.retained, facts.requested, true)
        && cma_types::resource_access::credential_validation(facts.retained, Ok(()))
        && exists |i: int| 0 <= i < facts.organization.0@.len()
            && !#[trigger] facts.organization.0@[i].is_whitespace();
    let live_window = facts.observed <= facts.now < facts.expires && facts.monotonic_remaining > 0;
    let bounded = facts.expires as int - facts.observed as int <= 60_000_000_000;
    out <==> same_authority && live_window && bounded
}

pub open spec fn earliest_deadline_rule<T>(
    retained: Option<(i128, T)>, supplied: (i128, T), out: T,
) -> bool {
    let retained_is_earlier = retained is Some && retained->Some_0.0 < supplied.0;
    &&& (retained_is_earlier ==> out == retained->Some_0.1)
    &&& (!retained_is_earlier ==> out == supplied.1)
}

pub open spec fn membership_age_seconds_result(out: u64) -> bool {
    out == 60
}

pub open spec fn membership_expiry_rule<T>(
    organization: &SubjectId, observed_at: i128, observation_limit: Option<(i128, T)>,
    credential_limit: (i128, T), out: Option<T>,
) -> bool {
    let live = (exists |i: int| 0 <= i < organization.0@.len()
        && !(#[trigger] organization.0@[i]).is_whitespace())
        && observation_limit is Some
        && observation_limit->Some_0.0 as int == observed_at as int + 60_000_000_000
        && observed_at < credential_limit.0;
    &&& (out is Some <==> live)
    &&& (live && observation_limit->Some_0.0 <= credential_limit.0
        ==> out == Some(observation_limit->Some_0.1))
    &&& (live && credential_limit.0 < observation_limit->Some_0.0
        ==> out == Some(credential_limit.1))
}

pub open spec fn release_capability_match(
    requested: ProtectedCapability, live: ProtectedCapability, out: bool,
) -> bool {
    out <==> requested == live
}

pub enum ReleaseAuthorityView {
    Operator,
    Organization(Seq<char>, Seq<char>, Seq<char>),
    Binding(Seq<char>, u64),
}

pub open spec fn release_authority(authority: &IndependentAuthorityV1) -> ReleaseAuthorityView {
    match authority {
        IndependentAuthorityV1::GlobalOperator => ReleaseAuthorityView::Operator,
        IndependentAuthorityV1::OwningOrganization { issuer, organization, role } =>
            ReleaseAuthorityView::Organization(digest_text(issuer), digest_text(organization), digest_text(role)),
        IndependentAuthorityV1::ExternalBinding { binding, generation } =>
            ReleaseAuthorityView::Binding(digest_text(binding), number(*generation)),
    }
}

pub open spec fn release_independent_match(
    requested: &IndependentAuthorityV1, live: &IndependentAuthorityV1, out: bool,
) -> bool {
    out <==> release_authority(requested) == release_authority(live)
}

pub enum ReleaseBasisView {
    Share((Seq<char>, Seq<char>, u64), u64, Seq<char>, ProtectedCapability, u64, Seq<char>),
    Independent(ReleaseAuthorityView, Seq<char>, Seq<char>, Seq<char>, ProtectedCapability),
    Owner(Seq<char>, Seq<char>, Seq<char>, ProtectedCapability),
}

pub open spec fn release_basis(basis: &ExecutionBasisV1) -> ReleaseBasisView {
    match basis {
        ExecutionBasisV1::Share { grant } => ReleaseBasisView::Share(
            (digest_text(&grant.family.origin), opaque_id_text(&grant.family.share_id), number(grant.family.generation)),
            number(grant.share_revision), digest_text(&grant.target_ancestry), grant.capability,
            number(grant.policy_revision), digest_text(&grant.actor),
        ),
        ExecutionBasisV1::Independent { authority, owner, actor, target_ancestry, capability } =>
            ReleaseBasisView::Independent(release_authority(authority), digest_text(owner),
                digest_text(actor), digest_text(target_ancestry), *capability),
        ExecutionBasisV1::IndependentOwner { owner, actor, target_ancestry, capability } =>
            ReleaseBasisView::Owner(digest_text(owner), digest_text(actor), digest_text(target_ancestry), *capability),
    }
}

pub open spec fn release_basis_match(
    requested: &ExecutionBasisV1, live: &ExecutionBasisV1, out: Result<(), ExecutionError>,
) -> bool {
    &&& (out == Ok(()) <==> release_basis(requested) == release_basis(live))
    &&& (out == Err(ExecutionError::AuthorityChanged) <==> release_basis(requested) != release_basis(live))
}

#[verifier::prophetic]
pub open spec fn retained_recheck_answer<T, E, F: FnOnce() -> Result<(), E>>(
    retained: Result<T, E>, recheck: F,
) -> bool {
    retained is Ok ==> {
        &&& recheck.requires(())
        &&& forall |one: Result<(), E>, other: Result<(), E>|
            #[trigger] recheck.ensures((), one) && #[trigger] recheck.ensures((), other)
                ==> one == other
    }
}

#[verifier::prophetic]
pub open spec fn retained_after_recheck<T, E, F: FnOnce() -> Result<(), E>>(
    retained: Result<T, E>, recheck: F, out: Result<T, E>,
) -> bool {
    match retained {
        Err(error) => out == Err(error),
        Ok(value) => exists |checked: Result<(), E>| {
            &&& #[trigger] recheck.ensures((), checked)
            &&& out == match checked {
                Ok(()) => Ok(value),
                Err(error) => Err(error),
            }
        },
    }
}

pub open spec fn ordered_opening_result<T, E>(
    deferred: Result<(), E>, local: Result<(), E>, snapshot: Result<T, E>, out: Result<T, E>,
) -> bool {
    &&& (deferred is Err ==> out == Err(deferred->Err_0))
    &&& (deferred is Ok && local is Err ==> out == Err(local->Err_0))
    &&& (deferred is Ok && local is Ok ==> out == snapshot)
}

pub open spec fn authorization_audit_record(
    scope: AuditResource<'_>,
    target: ResourceTarget,
    actor: ResourceActor,
    capability: ResourceCapability,
    captured_at: String,
    observations: Vec<ResourceAuthorityObservation>,
    out: ResourceAuthorizationAudit,
) -> bool {
    &&& out.target == target
    &&& out.sandbox_id == scope.sandbox_id
    &&& out.sandbox_created_at@ == scope.sandbox_created_at@
    &&& out.owner == scope.owner
    &&& out.actor == actor
    &&& out.policy_revision == scope.policy_revision
    &&& out.capability == capability
    &&& out.captured_at == captured_at
    &&& out.observations@ == observations@
}

pub open spec fn authorized_scope_result<T, E>(
    authorization: Result<(), E>, read: T, out: Result<T, E>,
) -> bool {
    match authorization {
        Err(error) => out == Err(error),
        Ok(()) => out == Ok(read),
    }
}

pub open spec fn erasure_key_fields_result(fields: Seq<(&str, Option<&str>)>, out: bool) -> bool {
    out <==> (erasure_key_count_result(fields.len() as usize, true)
        && forall |i: int| 0 <= i < fields.len()
            ==> erasure_key_field_result((#[trigger] fields[i]).0, fields[i].1, true))
}

pub open spec fn rollback_receipt_plan_result(plan: RollbackReceiptPlan) -> bool {
    &&& plan.conditions@[0].0@ == "$ne"@ && plan.conditions@[0].1@ == "$record.lifecycle.runtime_update.request.failure"@
    &&& plan.conditions@[1].0@ == "$eq"@ && plan.conditions@[1].1@ == "$record.lifecycle.runtime_update.request.failed_at"@
    &&& plan.conditions@[2].0@ == "$eq"@ && plan.conditions@[2].1@ == "$record.lifecycle.runtime_update.request.completed_at"@
    &&& plan.conditions@[3].0@ == "$eq"@ && plan.conditions@[3].1@ == "$record.lifecycle.runtime_update.request.cancelled_at"@
    &&& plan.retained@[0]@ == "op_terminal_result"@
    &&& plan.retained@[1]@ == "op_image_update_result"@
    &&& plan.retained@[2]@ == "op_image_update_target"@
    &&& plan.retained@[3]@ == "op_committed_phase"@
}

pub open spec fn stored_selector_plan_result(field: &str, expected: &str, plan: StoredSelectorPlan<'_>) -> bool {
    &&& plan.list_test.0@ == "$isArray"@ && plan.list_test.1@ == field@
    &&& plan.in_list.0@ == "$in"@
    &&& plan.in_list.1@[0]@ == expected@ && plan.in_list.1@[1]@ == field@
    &&& plan.single.0@ == "$eq"@
    &&& plan.single.1@[0]@ == field@ && plan.single.1@[1]@ == expected@
}

pub open spec fn erasure_member_removable_result(
    stored: &RetainedErasureKeys<'_>, family: &RetainedErasureKeys<'_>, barrier: Option<&str>,
    operations: Seq<String>, out: bool,
) -> bool {
    out <==> (erasure_scope_result(stored, family, true)
        && erasure_operation_observed_result(barrier, operations, true))
}

#[verifier::prophetic]
pub open spec fn erasure_operation_removable_result<E, S: FnOnce() -> Result<bool, E>>(
    operation: &RevocationKeyV1, control: &GrantFamilyKey, scope: S, out: Result<bool, E>,
) -> bool {
    if erasure_operation_origin_result(operation, control, true) {
        scope.ensures((), out)
    } else {
        out == Ok::<bool, E>(false)
    }
}

#[verifier::prophetic]
pub open spec fn single_membership_current_result<F: FnOnce() -> bool>(single: bool, current: F, out: bool) -> bool {
    if single {
        current.ensures((), out)
    } else {
        !out
    }
}

// The comparison with the clocks has one answer.
#[verifier::prophetic]
pub open spec fn single_current_answer<F: FnOnce() -> bool>(current: F) -> bool {
    !(current.ensures((), true) && current.ensures((), false))
}

// The scope is read only behind the origin.
pub open spec fn erasure_operation_scope_asked(operation: &RevocationKeyV1, control: &GrantFamilyKey) -> bool {
    erasure_operation_origin_result(operation, control, true)
}

// The scope is read with one result.
#[verifier::prophetic]
pub open spec fn single_scope_answer<E, S: FnOnce() -> Result<bool, E>>(scope: S) -> bool {
    forall |a: Result<bool, E>, b: Result<bool, E>| #[trigger] scope.ensures((), a) && #[trigger] scope.ensures((), b) ==> a == b
}

}
