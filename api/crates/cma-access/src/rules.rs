//! Decisions over facts captured by the access services.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpeningTask<T> {
    Pending(T),
    Absent,
}

// Rule — Reuse the exact pending task when one exists. A missing task
// requires a standing check from the account source.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures opening_task_selection(pending, out)))]
pub fn opening_task<T>(pending: Option<T>) -> OpeningTask<T> {
    match pending {
        Some(task) => OpeningTask::Pending(task),
        None => OpeningTask::Absent,
    }
}

// Rule — A provider observation may narrow authority only for the exact
// current principal, credential and sole requested organization.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures provider_membership_result(principal, credential, caller, count, organization, out)))]
pub fn provider_membership(
    principal: bool,
    credential: bool,
    caller: bool,
    count: usize,
    organization: bool,
) -> bool {
    principal && credential && caller && count == 1 && organization
}

// Rule — An unavailable membership provider explains a refusal when the
// refreshed decision would otherwise deny. A successful decision still wins.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RefreshRefusal<E> {
    ProviderUnavailable,
    Access(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures refreshed_membership_result(authorization, unavailable, out)))]
pub fn refreshed_membership<E>(
    authorization: Result<(), E>,
    unavailable: bool,
) -> Result<(), RefreshRefusal<E>> {
    match authorization {
        Err(_) if unavailable => Err(RefreshRefusal::ProviderUnavailable),
        Err(error) => Err(RefreshRefusal::Access(error)),
        Ok(()) => Ok(()),
    }
}

// Rule — Bound organization discovery independently of the Agent page.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures inventory_fanout_result(count, out)))]
pub fn inventory_fanout(count: usize) -> bool {
    count <= 128
}

// Rule — An inventory lookup names one nonempty, bounded, trimmed identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures inventory_subject_result(bytes, trimmed, out)))]
pub fn inventory_subject(bytes: usize, trimmed: bool) -> bool {
    bytes > 0 && bytes <= 128 && trimmed
}

// Rule — An explicit request must retain any refusal. Only a discovered
// choice whose membership was removed can be omitted.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures inventory_choice_result(evidence, discovered, not_member, out)))]
pub fn inventory_choice<T, E>(
    evidence: Result<T, E>,
    discovered: bool,
    not_member: bool,
) -> Result<Option<T>, E> {
    match evidence {
        Ok(value) => Ok(Some(value)),
        Err(_) if discovered && not_member => Ok(None),
        Err(error) => Err(error),
    }
}

// Rule — Keep a capability exactly when every current provider observation
// still permits it.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires membership_observations(count, permits), ensures out == providers_permit(count, permits)))]
pub fn providers_allow(count: usize, permits: impl Fn(usize) -> bool) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= count,
            membership_observations(count, permits),
            providers_permit(index, permits),
        decreases count - index
    ))]
    while index < count {
        if !permits(index) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityResult {
    Granted,
    Revalidate,
    Hidden,
    Forbidden,
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures required_capability(allowed, present, other, out)))]
pub fn require_capability(allowed: bool, present: bool, other: bool) -> CapabilityResult {
    if allowed {
        CapabilityResult::Granted
    } else if present {
        CapabilityResult::Revalidate
    } else if other {
        CapabilityResult::Forbidden
    } else {
        CapabilityResult::Hidden
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures live_capability(independent, present, before_deadline, out)))]
pub fn allows_capability(independent: bool, present: bool, before_deadline: bool) -> bool {
    independent || (present && before_deadline)
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures owner_capability(same_subject, authorized, out)))]
pub fn grants_personal_owner(same_subject: bool, authorized: bool) -> bool {
    same_subject && authorized
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures current_opening(same_source, same_subject, out)))]
pub fn opening_covers(same_source: bool, same_subject: bool) -> bool {
    same_subject && same_source
}

// Rule — Only a matching subject may attempt the claim. Return success exactly
// when the claim changes from available to consumed.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires same_subject ==> swap_claimed.requires(()), ensures standing_claim_result(same_subject, swap_claimed, out)))]
pub fn claim_standing(same_subject: bool, swap_claimed: impl FnOnce() -> bool) -> bool {
    if !same_subject {
        return false;
    }
    !swap_claimed()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevocationStage {
    Pending,
    EvidenceReceived,
    Effective,
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures status_stage(frozen, stopped, has_receipt, out)))]
pub fn revocation_stage(frozen: u32, stopped: u32, has_receipt: bool) -> Option<RevocationStage> {
    if has_receipt {
        if stopped != frozen {
            return None;
        }
        Some(RevocationStage::Effective)
    } else if stopped == frozen {
        Some(RevocationStage::EvidenceReceived)
    } else {
        Some(RevocationStage::Pending)
    }
}

// Rule — Record one completed retained member and its exact unresolved effect count.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires !completed || stopped < u32::MAX, unresolved as int + pending <= u32::MAX, ensures revocation_totals_result(stopped, unresolved, completed, pending, out)))]
pub fn revocation_totals(
    stopped: u32,
    unresolved: u32,
    completed: bool,
    pending: u32,
) -> (u32, u32) {
    let completed_count = if completed { 1 } else { 0 };
    (stopped + completed_count, unresolved + pending)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAction {
    Read,
    End,
    Corrupt,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PAGE_MEMBERS: u32 = 32;

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures page_action(size, awaiting_member, out)))]
pub fn revocation_page(size: usize, awaiting_member: bool) -> PageAction {
    if size == 0 && !awaiting_member {
        PageAction::End
    } else if size == 0 || size > MAX_PAGE_MEMBERS as usize {
        PageAction::Corrupt
    } else {
        PageAction::Read
    }
}

// Rule — Accept only the next retained ordinal from the frozen revocation epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_member_rule(expected, observed, epoch_matches, out)))]
pub fn revocation_member(expected: Option<u32>, observed: u32, epoch_matches: bool) -> bool {
    matches!(expected, Some(next) if next == observed) && epoch_matches
}

// Rule — Advance once for the next effect and retain exactly the count of
// unresolved effects in the observed prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires unresolved <= after, ensures retained_effect(member_matches, sequence, after, frozen_effects, terminal, unresolved, out)))]
pub fn revocation_effect(
    member_matches: bool,
    sequence: u64,
    after: u32,
    frozen_effects: u32,
    terminal: bool,
    unresolved: u32,
) -> Option<(u32, u32)> {
    if !member_matches || after >= frozen_effects || sequence != u64::from(after) + 1 {
        return None;
    }
    Some((after + 1, unresolved + if terminal { 0 } else { 1 }))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevocationRefresh {
    Mismatch,
    Reuse,
    Retry,
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures refresh_action(same_identity, same_erasure, monotone_erasure, out)))]
pub fn revocation_refresh(
    same_identity: bool,
    same_erasure: bool,
    monotone_erasure: bool,
) -> RevocationRefresh {
    if !same_identity || !monotone_erasure {
        RevocationRefresh::Mismatch
    } else if same_erasure {
        RevocationRefresh::Reuse
    } else {
        RevocationRefresh::Retry
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RevocationRead<T, O> {
    Reuse(T),
    Retry(O),
}

// Rule — Authority read refusal wins over any evidence result. Expose the
// exact projection only for an unchanged operation, and retry the newly read
// operation only when the comparison permits it.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures revocation_read_result(projected, current, mismatch, out)))]
pub fn revocation_read<T, O, E>(
    projected: Result<T, E>,
    current: Result<(O, RevocationRefresh), E>,
    mismatch: E,
) -> Result<RevocationRead<T, O>, E> {
    match current? {
        (_, RevocationRefresh::Mismatch) => Err(mismatch),
        (operation, RevocationRefresh::Retry) => Ok(RevocationRead::Retry(operation)),
        (_, RevocationRefresh::Reuse) => {
            let projection = projected?;
            Ok(RevocationRead::Reuse(projection))
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures persisted_millis(millis, out)))]
pub fn persisted_unix_millis(millis: u128) -> Option<u64> {
    if millis <= i64::MAX as u128 {
        Some(millis as u64)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures eligible_home_edit(owner, current_link, out)))]
pub fn home_edit(owner: bool, current_link: bool) -> bool {
    owner || current_link
}

// Rule — A current home-edit share must still be a live ViewWrite link at
// the exact authorized revision and contain the explicit recipient.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures home_link_evidence(view_write, live, retained_revision, accepted, out)))]
pub fn home_link(view_write: bool, live: bool, retained_revision: bool, accepted: bool) -> bool {
    view_write && live && retained_revision && accepted
}

// Rule — A share-dependent action requires a witness anywhere in the
// supplied share list.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires share_observations(count, accepts), ensures out == share_witness(count, accepts)))]
pub fn has_share_evidence(count: usize, accepts: impl Fn(usize) -> bool) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= count,
            share_observations(count, accepts),
            !share_witness(index, accepts),
        decreases count - index
    ))]
    while index < count {
        if accepts(index) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures accepted_binding_credential(source, issuer, capability, actor, out)))]
pub fn binding_credential(source: bool, issuer: bool, capability: bool, actor: bool) -> bool {
    source && issuer && capability && actor
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures exact_binding_lineage(owner, sandbox, workspace, worktree, agent, agent_owner, out)))]
pub fn binding_lineage(
    owner: bool,
    sandbox: bool,
    workspace: bool,
    worktree: bool,
    agent: bool,
    agent_owner: bool,
) -> bool {
    owner && sandbox && workspace && worktree && agent && agent_owner
}

// Rule — Only matching lineage may advance the same snapshot and proof.
// A read refusal takes precedence over the hidden-resource refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires evidence is Ok && !evidence->Ok_0 ==> hidden.requires(()), ensures binding_lineage_result(evidence, snapshot, binding, hidden, out)))]
pub fn confirm_binding_lineage<S, P, E>(
    evidence: Result<bool, E>,
    snapshot: S,
    binding: P,
    hidden: impl FnOnce() -> E,
) -> Result<(S, P), E> {
    if !evidence? {
        return Err(hidden());
    }
    Ok((snapshot, binding))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeferredStandingRefusal {
    Erasing,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures deferred_standing_result(outcome, out)))]
pub fn require_standing<T, E>(
    outcome: Result<Option<T>, E>,
) -> Result<(), DeferredStandingRefusal> {
    match outcome {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(DeferredStandingRefusal::Erasing),
        Err(_) => Err(DeferredStandingRefusal::Unavailable),
    }
}

// Rule — Only a matching claimed opening can refuse; when claimed its exact standing result controls.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures claimed_standing_result(outcome, out)))]
pub fn require_claimed_standing<T, E>(
    outcome: Option<Result<Option<T>, E>>,
) -> Result<(), DeferredStandingRefusal> {
    match outcome {
        None => Ok(()),
        Some(result) => require_standing(result),
    }
}

// Rule — Only a successful non-erasing result permits an opening. A source refusal keeps its original error.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures opening_availability(erasing, custody, out)))]
pub fn opening_available<T, E>(erasing: Result<bool, E>, custody: T) -> Result<Option<T>, E> {
    match erasing {
        Ok(false) => Ok(Some(custody)),
        Ok(true) => Ok(None),
        Err(error) => Err(error),
    }
}

// Rule — Preserve the standing source result and use the unavailable error only for a failed join.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures joined_opening_result(joined, unavailable, out)))]
pub fn joined_opening<T, E, J>(joined: Result<Result<T, E>, J>, unavailable: E) -> Result<T, E> {
    match joined {
        Ok(result) => result,
        Err(_) => Err(unavailable),
    }
}

// Rule — Publish the original opening only when the source returned a successful opening.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures opening_publication_result(outcome, out)))]
pub fn opening_to_publish<T, E>(outcome: &Result<Option<T>, E>) -> Option<&T> {
    match outcome {
        Ok(Some(opening)) => Some(opening),
        _ => None,
    }
}

// Rule — Independent authority has no revalidation deadline. Other authority retains the exact supplied deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures capability_revalidation_deadline(independent, deadline, out)))]
pub fn revalidation_deadline<T>(independent: bool, deadline: Option<T>) -> Option<T> {
    if independent {
        None
    } else {
        deadline
    }
}

// Rule — Expose every stored observation in insertion order.
#[allow(clippy::ptr_arg)] // The contract checks the conversion from Vec to slice.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures observation_order(observations@, out@)))]
pub fn ordered_observations<T>(observations: &Vec<T>) -> &[T] {
    observations.as_slice()
}

// Rule — An independent source contributes one observation only when it
// supplies at least one capability.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures independent_observation(capabilities, basis, out)))]
pub fn observe_independent<C, B>(capabilities: Vec<C>, basis: B) -> Option<(Vec<C>, B)> {
    if capabilities.is_empty() {
        None
    } else {
        Some((capabilities, basis))
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingOpeningRefusal {
    Hidden,
    Unavailable,
}

// Rule — Only valid Agent custody can reveal whether its binding authority is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures binding_opening_result(custody, agent, authority, out)))]
pub fn binding_opening<A, B>(
    custody: bool,
    agent: Option<A>,
    authority: Option<B>,
) -> Result<(A, B), BindingOpeningRefusal> {
    if !custody {
        return Err(BindingOpeningRefusal::Hidden);
    }
    let Some(agent) = agent else {
        return Err(BindingOpeningRefusal::Hidden);
    };
    let Some(authority) = authority else {
        return Err(BindingOpeningRefusal::Unavailable);
    };
    Ok((agent, authority))
}

// Rule — Return the exact authenticated session only for the same caller.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires candidate is Some ==> caller_matches.requires((candidate->Some_0,)), ensures binding_session_result(candidate, caller_matches, out)))]
pub fn matching_binding_session<'a, T>(
    candidate: Option<&'a T>,
    caller_matches: impl FnOnce(&'a T) -> bool,
) -> Option<&'a T> {
    let session = candidate?;
    if caller_matches(session) {
        Some(session)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_principal(unexpired, valid_custody, credential_subject, actor_subject, out)))]
pub fn principal_identity(
    unexpired: bool,
    valid_custody: bool,
    credential_subject: bool,
    actor_subject: bool,
) -> bool {
    unexpired && valid_custody && credential_subject && actor_subject
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures delegated_principal(actor_grant, matching_custody, delegated_custody, out)))]
pub fn delegation_allowed(
    actor_grant: bool,
    matching_custody: bool,
    delegated_custody: bool,
) -> bool {
    if actor_grant {
        matching_custody
    } else {
        !delegated_custody
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DelegationCustody {
    pub actor_grant: bool,
    pub matching_custody: bool,
    pub delegated_custody: bool,
}

// Rule — Establish the principal before consulting delegation custody.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires identity ==> observe_delegation.requires(()), ensures principal_custody(identity, observe_delegation, out)))]
pub fn authorize_principal(
    identity: bool,
    observe_delegation: impl FnOnce() -> DelegationCustody,
) -> bool {
    if !identity {
        return false;
    }
    let custody = observe_delegation();
    delegation_allowed(
        custody.actor_grant,
        custody.matching_custody,
        custody.delegated_custody,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures request_bound_authority(is_read, unexpired, out)))]
pub fn short_read_allowed(is_read: bool, unexpired: bool) -> bool {
    is_read && unexpired
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CapabilityGrant {
    pub view_details: bool,
    pub view_history: bool,
    pub view_artifacts: bool,
    pub view_files: bool,
    pub interact: bool,
    pub resolve_approval: bool,
    pub operate_agent: bool,
    pub manage_sandbox: bool,
    pub manage_bridge: bool,
    pub manage_sharing: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuthorityOpening {
    Personal(CapabilityGrant),
    Scoped {
        independent: CapabilityGrant,
        read_grants: bool,
    },
}

// Rule — Personal ownership takes precedence. Otherwise keep the independent
// operator profile, and inspect membership and sharing only with own-use authority.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires !(same_owner && use_own) ==> operator.requires(()), ensures authority_opening_result(same_owner, use_own, operator, out)))]
pub fn authority_opening(
    same_owner: bool,
    use_own: bool,
    operator: impl FnOnce() -> CapabilityGrant,
) -> AuthorityOpening {
    if grants_personal_owner(same_owner, use_own) {
        return AuthorityOpening::Personal(owner_grant());
    }
    AuthorityOpening::Scoped {
        independent: operator(),
        read_grants: use_own,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const NO_GRANT: CapabilityGrant = CapabilityGrant {
    view_details: false,
    view_history: false,
    view_artifacts: false,
    view_files: false,
    interact: false,
    resolve_approval: false,
    operate_agent: false,
    manage_sandbox: false,
    manage_bridge: false,
    manage_sharing: false,
};

// Rule — Select only keys granted by the corresponding capability field,
// preserving the caller's declared key order.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures selected_grant_keys(grant, keys@, out@)))]
pub fn grant_keys<T: Copy>(grant: CapabilityGrant, keys: [T; 10]) -> [Option<T>; 10] {
    [
        selected_key(grant.view_details, keys[0]),
        selected_key(grant.view_history, keys[1]),
        selected_key(grant.view_artifacts, keys[2]),
        selected_key(grant.view_files, keys[3]),
        selected_key(grant.interact, keys[4]),
        selected_key(grant.resolve_approval, keys[5]),
        selected_key(grant.operate_agent, keys[6]),
        selected_key(grant.manage_sandbox, keys[7]),
        selected_key(grant.manage_bridge, keys[8]),
        selected_key(grant.manage_sharing, keys[9]),
    ]
}

// Rule — Retain the exact key when the grant is present.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures selected_key_rule(granted, key, out)))]
pub fn selected_key<T>(granted: bool, key: T) -> Option<T> {
    if granted {
        Some(key)
    } else {
        None
    }
}

// Rule — A grant from either source contributes each capability independently.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures grant_union(retained, incoming, out)))]
pub fn extend_grant(retained: CapabilityGrant, incoming: CapabilityGrant) -> CapabilityGrant {
    CapabilityGrant {
        view_details: retained.view_details || incoming.view_details,
        view_history: retained.view_history || incoming.view_history,
        view_artifacts: retained.view_artifacts || incoming.view_artifacts,
        view_files: retained.view_files || incoming.view_files,
        interact: retained.interact || incoming.interact,
        resolve_approval: retained.resolve_approval || incoming.resolve_approval,
        operate_agent: retained.operate_agent || incoming.operate_agent,
        manage_sandbox: retained.manage_sandbox || incoming.manage_sandbox,
        manage_bridge: retained.manage_bridge || incoming.manage_bridge,
        manage_sharing: retained.manage_sharing || incoming.manage_sharing,
    }
}

// Rule — Short reads can retain details and history only.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures short_read_retention(out)))]
pub fn short_read_grant() -> CapabilityGrant {
    CapabilityGrant {
        view_details: true,
        view_history: true,
        ..NO_GRANT
    }
}

// Rule — A short read can retain live details and history only when the
// underlying authority already has them.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures short_read_projection(retained, out)))]
pub fn retain_short_read(retained: CapabilityGrant) -> CapabilityGrant {
    CapabilityGrant {
        view_details: retained.view_details,
        view_history: retained.view_history,
        ..short_read_grant()
    }
}

// Rule — Viewing gives detail, history and artifact reads and the authorized file access.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures view_grant_result(files, out)))]
pub fn view_grant(files: bool) -> CapabilityGrant {
    CapabilityGrant {
        view_details: true,
        view_history: true,
        view_artifacts: true,
        view_files: files,
        ..NO_GRANT
    }
}

// Rule — Interaction grants conversation, approval and Agent operation authority only.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures interaction_grant_result(out)))]
pub fn interaction_grant() -> CapabilityGrant {
    CapabilityGrant {
        interact: true,
        resolve_approval: true,
        operate_agent: true,
        ..NO_GRANT
    }
}

// Rule — The owner gets all resource capabilities.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures owner_grant_result(out)))]
pub fn owner_grant() -> CapabilityGrant {
    CapabilityGrant {
        view_details: true,
        view_history: true,
        view_artifacts: true,
        view_files: true,
        interact: true,
        resolve_approval: true,
        operate_agent: true,
        manage_sandbox: true,
        manage_bridge: true,
        manage_sharing: true,
    }
}

// Rule — A binding for parent revival may manage its Sandbox. An Agent binding gets details, history, interaction and Agent operation.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures binding_grant_result(revive_parent, out)))]
pub fn binding_grant(revive_parent: bool) -> CapabilityGrant {
    if revive_parent {
        CapabilityGrant {
            manage_sandbox: true,
            ..NO_GRANT
        }
    } else {
        CapabilityGrant {
            view_details: true,
            view_history: true,
            interact: true,
            operate_agent: true,
            ..NO_GRANT
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrganizationShareGrant {
    ViewOnly,
    AgentInteraction,
    SandboxManagement,
}

// Rule — Only a valid, unrevoked share from the current owner can cover the
// requested resource or support an overlapping grant.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures active_share_result(valid, same_owner, unrevoked, covers, out)))]
pub fn active_share(valid: bool, same_owner: bool, unrevoked: bool, covers: bool) -> bool {
    valid && same_owner && unrevoked && covers
}

// Rule — A narrow role grant can borrow isolation from an active whole-Sandbox
// role grant only for the same organization.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures sandbox_support_result(active, same_organization, role_share, out)))]
pub fn supports_narrow_share(active: bool, same_organization: bool, role_share: bool) -> bool {
    active && same_organization && role_share
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ShareRecipient<T> {
    Unaccepted,
    Link { organization: Option<T> },
    Organization(T),
}

// Rule — An Agent link requires consent. Its audience supplies the membership
// lookup, while a legacy organization share uses its own named recipient.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures selected_share_recipient(link, legacy_organization, out)))]
pub fn share_recipient<T>(
    link: Option<(bool, Option<T>)>,
    legacy_organization: T,
) -> ShareRecipient<T> {
    match link {
        Some((true, organization)) => ShareRecipient::Link { organization },
        Some((false, _)) => ShareRecipient::Unaccepted,
        None => ShareRecipient::Organization(legacy_organization),
    }
}

// Rule — A global read grant covers all viewing. Global control adds Agent
// interaction and Sandbox management while excluding bridge and sharing.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures operator_capabilities(read_all, control_any, out)))]
pub fn operator_grant(read_all: bool, control_any: bool) -> CapabilityGrant {
    if control_any {
        shared_grant(true, OrganizationShareGrant::SandboxManagement)
    } else if read_all {
        view_grant(true)
    } else {
        NO_GRANT
    }
}

// Rule — Organization owners grant all capabilities to an administrator and
// full viewing to other current members.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures organization_owner_capabilities(admin, out)))]
pub fn organization_owner_grant(admin: bool) -> CapabilityGrant {
    if admin {
        owner_grant()
    } else {
        view_grant(true)
    }
}

// Rule — An accepted Agent link covers its files, with interaction only when
// the share is ViewWrite.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures link_capabilities(view_write, out)))]
pub fn link_grant(view_write: bool) -> CapabilityGrant {
    let access = if view_write {
        OrganizationShareGrant::AgentInteraction
    } else {
        OrganizationShareGrant::ViewOnly
    };
    shared_grant(true, access)
}

// Rule — The share grants only its viewing and interaction profile. A narrow
// authorization cannot gain Sandbox management or the owner's bridge/sharing rights.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures shared_capabilities(files, access, out)))]
pub fn shared_grant(files: bool, access: OrganizationShareGrant) -> CapabilityGrant {
    let mut granted = view_grant(files);
    if matches!(
        access,
        OrganizationShareGrant::AgentInteraction | OrganizationShareGrant::SandboxManagement
    ) {
        let interaction = interaction_grant();
        granted.interact = interaction.interact;
        granted.resolve_approval = interaction.resolve_approval;
        granted.operate_agent = interaction.operate_agent;
    }
    granted.manage_sandbox = matches!(access, OrganizationShareGrant::SandboxManagement);
    granted
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures organization_share_grant(role_share, admin, whole_sandbox, isolated, compatible_sandbox, out)))]
pub fn organization_share(
    role_share: bool,
    admin: bool,
    whole_sandbox: bool,
    isolated: bool,
    compatible_sandbox: bool,
) -> OrganizationShareGrant {
    if role_share && admin {
        if whole_sandbox {
            return OrganizationShareGrant::SandboxManagement;
        }
        if isolated || compatible_sandbox {
            return OrganizationShareGrant::AgentInteraction;
        }
    }
    OrganizationShareGrant::ViewOnly
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures revalidation_refusal(usable, stale_candidate, out)))]
pub fn needs_revalidation(usable: bool, stale_candidate: bool) -> bool {
    stale_candidate && !usable
}

// Rule — Keep valid membership evidence. Remember every stale observation
// until the final decision knows whether any other grant remains usable.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures accumulated_membership_result(observed, stale, out)))]
pub fn accumulate_membership<T, E>(
    observed: Result<Option<T>, E>,
    stale: bool,
) -> (Option<T>, bool) {
    match observed {
        Ok(evidence) => (evidence, stale),
        Err(_) => (None, true),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures fresh_membership(single, current, observed_in_operation, out)))]
pub fn membership_usable(single: bool, current: bool, observed_in_operation: bool) -> bool {
    single && current && observed_in_operation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MatchedMembership<T> {
    pub evidence: T,
    pub single: bool,
    pub current: bool,
    pub observed_in_operation: bool,
}

// Rule — Preserve absence, refuse stale or ambiguous evidence, and return
// the exact current observation when all evidence requirements hold.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures selected_membership_result(candidate, stale, out)))]
pub fn resolve_membership<T, E>(
    candidate: Option<MatchedMembership<T>>,
    stale: E,
) -> Result<Option<T>, E> {
    let Some(candidate) = candidate else {
        return Ok(None);
    };
    if membership_usable(
        candidate.single,
        candidate.current,
        candidate.observed_in_operation,
    ) {
        Ok(Some(candidate.evidence))
    } else {
        Err(stale)
    }
}

// Rule — Identify the first matching membership and determine whether it is unique.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires membership_observations(count, matches), ensures membership_match_result(count, matches, out)))]
pub fn membership_match(count: usize, matches: impl Fn(usize) -> bool) -> Option<(usize, bool)> {
    let mut first = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= count,
            membership_observations(count, matches),
            first_membership(matches, index, first),
            match_count_unique(matches, index, first),
        decreases count - index
    ))]
    while index < count {
        if matches(index) {
            if let Some(earlier) = first {
                return Some((earlier, false));
            }
            first = Some(index);
        }
        index += 1;
    }
    let index = first?;
    Some((index, true))
}

// Rule — Preserve the projected deadline, using the observation instant if
// the credential has expired or the monotonic clock cannot represent it.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures credential_deadline_result(observed, projected, out)))]
pub fn projected_credential_deadline<T>(observed: T, projected: Option<T>) -> T {
    projected.unwrap_or(observed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MembershipFreshness {
    pub monotonic_live: bool,
    pub exact_credential: bool,
    pub credential_valid: bool,
    pub organization_named: bool,
    pub observed_by_now: bool,
    pub before_expiry: bool,
    pub age_nanos: Option<u128>,
}

// Rule — A matching, valid organization observation is current within its wall and monotonic bounds and maximum age.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures current_membership(facts, max_age_nanos, out)))]
pub fn membership_current(facts: MembershipFreshness, max_age_nanos: u128) -> bool {
    facts.monotonic_live
        && facts.exact_credential
        && facts.credential_valid
        && facts.organization_named
        && facts.observed_by_now
        && facts.before_expiry
        && matches!(facts.age_nanos, Some(age) if age <= max_age_nanos)
}

// Rule — Select the earlier clock deadline and keep a new deadline when none is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures earliest_deadline_rule(retained, supplied, supplied_earlier, out)))]
pub fn earliest_deadline<T>(retained: Option<T>, supplied: T, supplied_earlier: bool) -> T {
    match retained {
        Some(retained) if !supplied_earlier => retained,
        _ => supplied,
    }
}

// Rule — An identified organization needs positive remaining observation and credential lifetimes.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures membership_expiry_rule(organization_named, observation_limit, credential_limit, observation_live, credential_live, credential_earlier, out)))]
pub fn membership_expiry<T>(
    organization_named: bool,
    observation_limit: Option<T>,
    credential_limit: T,
    observation_live: bool,
    credential_live: bool,
    credential_earlier: bool,
) -> Option<T> {
    if !organization_named || !observation_live || !credential_live || observation_limit.is_none() {
        return None;
    }
    Some(earliest_deadline(
        observation_limit,
        credential_limit,
        credential_earlier,
    ))
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures release_basis_match(same_basis, out)))]
pub fn matching_release_basis(same_basis: bool) -> Result<(), BasisMismatch> {
    if same_basis {
        Ok(())
    } else {
        Err(BasisMismatch)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BasisMismatch;

// Rule — Preserve a first refusal before doing a final check, then return
// the original successful value only if the final check succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires retained is Ok ==> recheck.requires(()), ensures retained_after_recheck(retained, recheck, out)))]
pub fn recheck_retained<T, E>(
    retained: Result<T, E>,
    recheck: impl FnOnce() -> Result<(), E>,
) -> Result<T, E> {
    let value = retained?;
    match recheck() {
        Ok(()) => Ok(value),
        Err(error) => Err(error),
    }
}

// Rule — Make the supplied read available only after authorization succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures authorized_scope_result(authorization, read, out)))]
pub fn authorized_scope<T, E>(authorization: Result<(), E>, read: T) -> Result<T, E> {
    authorization?;
    Ok(read)
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures ordered_opening_result(deferred, local, snapshot, out)))]
pub fn opening_result<T, E>(
    deferred: Result<(), E>,
    local: Result<(), E>,
    snapshot: Result<T, E>,
) -> Result<T, E> {
    match deferred {
        Err(error) => Err(error),
        Ok(()) => match local {
            Err(error) => Err(error),
            Ok(()) => snapshot,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpeningAuthorization {
    Binding { require_local: bool },
    Snapshot { require_local: bool },
}

// Rule — Binding custody resolves through the binding port. A local standing read is needed exactly when the deferred check does not cover this source and subject.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures opening_authorization_rule(binding, covered, out)))]
pub fn opening_authorization(binding: bool, covered: bool) -> OpeningAuthorization {
    let require_local = !covered;
    if binding {
        OpeningAuthorization::Binding { require_local }
    } else {
        OpeningAuthorization::Snapshot { require_local }
    }
}
