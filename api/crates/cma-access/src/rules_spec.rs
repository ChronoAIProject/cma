verus! {

pub open spec fn opening_task_selection<T>(pending: Option<T>, out: OpeningTask<T>) -> bool {
    &&& (out is Absent <==> pending is None)
    &&& (pending is Some ==> out == OpeningTask::Pending(pending->Some_0))
}

pub open spec fn provider_membership_result(
    principal: bool, credential: bool, caller: bool, count: usize, organization: bool, out: bool,
) -> bool {
    !out <==> !principal || !credential || !caller || count != 1 || !organization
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

pub open spec fn inventory_subject_result(bytes: usize, trimmed: bool, out: bool) -> bool {
    out <==> trimmed && 1 <= bytes <= 128
}

pub open spec fn inventory_choice_result<T, E>(
    evidence: Result<T, E>, discovered: bool, not_member: bool, out: Result<Option<T>, E>,
) -> bool {
    &&& (out == Ok(None) <==> evidence is Err && discovered && not_member)
    &&& (evidence is Ok ==> out == Ok(Some(evidence->Ok_0)))
    &&& (evidence is Err && !(discovered && not_member) ==> out == Err(evidence->Err_0))
}

#[verifier::prophetic]
pub open spec fn providers_permit<F: Fn(usize) -> bool>(count: usize, permits: F) -> bool {
    forall |i: usize| i < count ==> !#[trigger] permits.ensures((i,), false)
}

#[verifier::prophetic]
pub open spec fn standing_claim_result<F: FnOnce() -> bool>(same: bool, swap: F, out: bool) -> bool {
    &&& (!same ==> !out)
    &&& (same ==> swap.ensures((), !out))
}

pub open spec fn opening_authorization_rule(binding: bool, covered: bool, out: OpeningAuthorization) -> bool {
    let requires_local = match out {
        OpeningAuthorization::Binding { require_local } => require_local,
        OpeningAuthorization::Snapshot { require_local } => require_local,
    };
    &&& (out is Binding <==> binding)
    &&& (requires_local <==> !covered)
}

pub open spec fn revocation_totals_result(
    stopped: u32, unresolved: u32, completed: bool, pending: u32, out: (u32, u32),
) -> bool {
    &&& out.1 as int == unresolved as int + pending
    &&& (completed ==> out.0 as int == stopped as int + 1)
    &&& (!completed ==> out.0 == stopped)
}

pub open spec fn retained_effect(
    member_matches: bool,
    sequence: u64,
    after: u32,
    frozen_effects: u32,
    terminal: bool,
    unresolved: u32,
    out: Option<(u32, u32)>,
) -> bool {
    let retained = member_matches && after < sequence <= frozen_effects && sequence == after as int + 1;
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
    allowed: bool, present: bool, other: bool, out: CapabilityResult,
) -> bool {
    &&& (out == CapabilityResult::Granted <==> allowed)
    &&& (out == CapabilityResult::Revalidate <==> !allowed && present)
    &&& (out == CapabilityResult::Hidden <==> !allowed && !present && !other)
    &&& (out == CapabilityResult::Forbidden <==> !allowed && !present && other)
}

pub open spec fn live_capability(
    independent: bool, present: bool, before_deadline: bool, out: bool,
) -> bool {
    &&& (independent ==> out)
    &&& (!independent ==> (out <==> present && before_deadline))
}

pub open spec fn owner_capability(same_subject: bool, authorized: bool, out: bool) -> bool {
    &&& (out ==> same_subject && authorized)
    &&& (!out ==> !same_subject || !authorized)
}

pub open spec fn current_opening(same_source: bool, same_subject: bool, out: bool) -> bool {
    !out <==> !same_source || !same_subject
}

pub open spec fn status_stage(
    participants: u32, stopped: u32, has_receipt: bool, out: Option<RevocationStage>,
) -> bool {
    &&& (out.is_none() <==> has_receipt && stopped != participants)
    &&& (out == Some(RevocationStage::Effective) <==> has_receipt && stopped == participants)
    &&& (out == Some(RevocationStage::EvidenceReceived) <==> !has_receipt && stopped == participants)
    &&& (out == Some(RevocationStage::Pending) <==> !has_receipt && stopped != participants)
}

pub open spec fn page_action(size: usize, awaiting_member: bool, out: PageAction) -> bool {
    &&& (out == PageAction::Read <==> 1 <= size && size <= 32)
    &&& (out == PageAction::End <==> size == 0 && !awaiting_member)
    &&& (out == PageAction::Corrupt <==> size > 32 || size == 0 && awaiting_member)
}

pub open spec fn retained_member_rule(expected: Option<u32>, observed: u32, epoch_matches: bool, out: bool) -> bool {
    !out <==> expected is None || (expected is Some && expected->Some_0 != observed) || !epoch_matches
}

pub open spec fn refresh_action(
    same_identity: bool, same_erasure: bool, monotone_erasure: bool, out: RevocationRefresh,
) -> bool {
    &&& (out == RevocationRefresh::Mismatch <==> !same_identity || !monotone_erasure)
    &&& (out == RevocationRefresh::Reuse <==> same_identity && monotone_erasure && same_erasure)
    &&& (out == RevocationRefresh::Retry <==> same_identity && monotone_erasure && !same_erasure)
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
pub open spec fn binding_lineage_result<S, P, E, F: FnOnce() -> E>(
    evidence: Result<bool, E>, snapshot: S, binding: P, hidden: F, out: Result<(S, P), E>,
) -> bool {
    &&& (evidence == Ok(true) <==> out == Ok((snapshot, binding)))
    &&& (evidence is Err ==> out == Err(evidence->Err_0))
    &&& (evidence == Ok(false) ==> out is Err && hidden.ensures((), out->Err_0))
}

pub open spec fn eligible_home_edit(owner: bool, current_link: bool, out: bool) -> bool {
    !out <==> !owner && !current_link
}

pub open spec fn home_link_evidence(
    view_write: bool, live: bool, retained_revision: bool, accepted: bool, out: bool,
) -> bool {
    !out <==> !view_write || !live || !retained_revision || !accepted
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

pub open spec fn accepted_binding_credential(
    source: bool, issuer: bool, capability: bool, actor: bool, out: bool,
) -> bool {
    !out <==> !source || !issuer || !capability || !actor
}

pub open spec fn exact_binding_lineage(
    owner: bool, sandbox: bool, workspace: bool, worktree: bool, agent: bool, agent_owner: bool, out: bool,
) -> bool {
    !out <==> !owner || !sandbox || !workspace || !worktree || !agent || !agent_owner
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

pub open spec fn retained_principal(
    unexpired: bool, valid_custody: bool, credential_subject: bool, actor_subject: bool, out: bool,
) -> bool {
    !out <==> !unexpired || !valid_custody || !credential_subject || !actor_subject
}

pub open spec fn delegated_principal(
    actor_grant: bool, matching_custody: bool, delegated_custody: bool, out: bool,
) -> bool {
    &&& (actor_grant ==> (out <==> matching_custody))
    &&& (!actor_grant ==> (out <==> !delegated_custody))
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

pub open spec fn request_bound_authority(is_read: bool, unexpired: bool, out: bool) -> bool {
    !out <==> !is_read || !unexpired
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

pub open spec fn short_read_projection(retained: CapabilityGrant, out: CapabilityGrant) -> bool {
    capability_groups(
        out,
        (retained.view_details, retained.view_history, false, false),
        (false, false, false),
        (false, false, false),
    )
}

pub open spec fn selected_key_rule<T>(granted: bool, key: T, selected: Option<T>) -> bool {
    &&& (selected is Some <==> granted)
    &&& (granted ==> selected == Some(key))
}

pub open spec fn selected_grant_keys<T>(
    grant: CapabilityGrant, keys: Seq<T>, selected: Seq<Option<T>>,
) -> bool {
    &&& keys.len() == 10
    &&& selected.len() == 10
    &&& selected_key_rule(grant.view_details, keys[0], selected[0])
    &&& selected_key_rule(grant.view_history, keys[1], selected[1])
    &&& selected_key_rule(grant.view_artifacts, keys[2], selected[2])
    &&& selected_key_rule(grant.view_files, keys[3], selected[3])
    &&& selected_key_rule(grant.interact, keys[4], selected[4])
    &&& selected_key_rule(grant.resolve_approval, keys[5], selected[5])
    &&& selected_key_rule(grant.operate_agent, keys[6], selected[6])
    &&& selected_key_rule(grant.manage_sandbox, keys[7], selected[7])
    &&& selected_key_rule(grant.manage_bridge, keys[8], selected[8])
    &&& selected_key_rule(grant.manage_sharing, keys[9], selected[9])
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

pub open spec fn organization_owner_capabilities(admin: bool, out: CapabilityGrant) -> bool {
    capability_groups(out, (true, true, true, true), (admin, admin, admin), (admin, admin, admin))
}

pub open spec fn link_capabilities(view_write: bool, out: CapabilityGrant) -> bool {
    capability_groups(
        out,
        (true, true, true, true),
        (view_write, view_write, view_write),
        (false, false, false),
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
    active: bool, same_organization: bool, role_share: bool, out: bool,
) -> bool {
    !out <==> !active || !same_organization || !role_share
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

#[verifier::prophetic]
pub open spec fn first_membership<F: Fn(usize) -> bool>(
    matches: F, limit: usize, first: Option<usize>,
) -> bool {
    match first {
        None => forall |i: usize| i < limit && #[trigger] matches.ensures((i,), true) ==> false,
        Some(index) => index < limit && matches.ensures((index,), true)
            && forall |i: usize| i < index && #[trigger] matches.ensures((i,), true) ==> false,
    }
}

#[verifier::prophetic]
pub open spec fn match_count_unique<F: Fn(usize) -> bool>(
    matches: F, limit: usize, first: Option<usize>,
) -> bool {
    forall |i: usize| i < limit && #[trigger] matches.ensures((i,), true) ==> first == Some(i)
}

#[verifier::prophetic]
pub open spec fn membership_match_result<F: Fn(usize) -> bool>(
    count: usize, matches: F, out: Option<(usize, bool)>,
) -> bool {
    match out {
        None => first_membership(matches, count, None),
        Some((index, unique)) => {
            &&& first_membership(matches, count, Some(index))
            &&& (unique <==> match_count_unique(matches, count, Some(index)))
        },
    }
}

pub open spec fn credential_deadline_result<T>(observed: T, projected: Option<T>, out: T) -> bool {
    &&& (projected is None ==> out == observed)
    &&& (projected is Some ==> out == projected->Some_0)
}

pub open spec fn current_membership(facts: MembershipFreshness, max_age_nanos: u128, out: bool) -> bool {
    let same_authority = facts.exact_credential && facts.credential_valid && facts.organization_named;
    let live_window = facts.observed_by_now && facts.before_expiry && facts.monotonic_live;
    let bounded = facts.age_nanos is Some && facts.age_nanos->Some_0 <= max_age_nanos;
    out <==> same_authority && live_window && bounded
}

pub open spec fn earliest_deadline_rule<T>(
    retained: Option<T>, supplied: T, supplied_earlier: bool, out: T,
) -> bool {
    &&& (retained is Some && !supplied_earlier ==> out == retained->Some_0)
    &&& (retained is None || supplied_earlier ==> out == supplied)
}

pub open spec fn membership_expiry_rule<T>(
    organization_named: bool, observation_limit: Option<T>, credential_limit: T,
    observation_live: bool, credential_live: bool, credential_earlier: bool, out: Option<T>,
) -> bool {
    &&& (out is Some <==> organization_named && observation_limit is Some && observation_live && credential_live)
    &&& (out is Some && credential_earlier ==> out->Some_0 == credential_limit)
    &&& (out is Some && !credential_earlier ==> out->Some_0 == observation_limit->Some_0)
}

pub open spec fn release_basis_match(same_basis: bool, out: Result<(), BasisMismatch>) -> bool {
    &&& (out == Ok(()) <==> same_basis)
    &&& (!same_basis ==> out == Err(BasisMismatch))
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

pub open spec fn authorized_scope_result<T, E>(
    authorization: Result<(), E>, read: T, out: Result<T, E>,
) -> bool {
    match authorization {
        Err(error) => out == Err(error),
        Ok(()) => out == Ok(read),
    }
}

}
