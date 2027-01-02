verus! {

pub open spec fn provision_sandbox_executes_result(
    kind: MajorOpKind, phase: OpExecPhase, result: bool,
) -> bool {
    result <==> (kind is ProvisionSandbox && phase is Executing)
}

pub open spec fn provision_bootstrap_entry_result(
    authority: ProvisionBootstrapAuthority<'_>, allowed: bool,
) -> bool {
    let parent_is_claimed = authority.status is Provisioning
        && authority.sandbox_resource
        && authority.parent_sandbox@ == authority.claimed_sandbox@;
    let lease_allows_bootstrap = authority.kind is ProvisionSandbox && authority.phase is Executing
        && authority.operation_id@.len() > 0
        && 0 < authority.origin_fence <= authority.write_fence;
    allowed <==> (parent_is_claimed && lease_allows_bootstrap && authority.credential_generation == Some(1))
}

pub open spec fn provision_uses_issuer_result(
    source: ProvisionCredentialSource, result: bool,
) -> bool {
    !result <==> (source is Provided || source is Binding)
}

pub open spec fn provision_clone_depth_result(admitted: Option<u32>, configured: u32, result: u32) -> bool {
    admitted == Some(result) || (admitted is None && result == configured)
}

pub open spec fn provision_rollback_entry_result(kind: MajorOpKind, enter: bool) -> bool {
    enter == (kind is ProvisionSandbox)
}

pub open spec fn provision_rollback_dispatch_result<Detached, Guard>(
    observed: ProvisionRollbackObservation<Detached, Guard>,
    action: ProvisionRollbackAction<Detached, Guard>,
) -> bool {
    match action {
        ProvisionRollbackAction::CheckPlacement =>
            (observed matches ProvisionRollbackObservation::Journal(present) && present)
            || (observed matches ProvisionRollbackObservation::InitialDetached(present) && present)
            || (observed matches ProvisionRollbackObservation::InitialGuard(present) && present),
        ProvisionRollbackAction::ReadInitialDetached =>
            observed matches ProvisionRollbackObservation::Journal(present) && !present,
        ProvisionRollbackAction::ReadInitialGuard =>
            observed matches ProvisionRollbackObservation::InitialDetached(present) && !present,
        ProvisionRollbackAction::ConfirmLocal =>
            observed matches ProvisionRollbackObservation::InitialGuard(present) && !present,
        ProvisionRollbackAction::ConfirmUnsent =>
            observed matches ProvisionRollbackObservation::Placement(present) && present,
        ProvisionRollbackAction::Finish(confirmed) => (
            (confirmed && (observed matches ProvisionRollbackObservation::Unsent(present) && present))
            || (!confirmed && ((observed matches ProvisionRollbackObservation::Placement(present) && !present)
                || (observed matches ProvisionRollbackObservation::Fenced(present) && !present)))
        ),
        ProvisionRollbackAction::ReadDetached =>
            observed matches ProvisionRollbackObservation::Unsent(present) && !present,
        ProvisionRollbackAction::FenceDetached(detached) =>
            observed matches ProvisionRollbackObservation::Detached(Some(actual)) && actual == detached,
        ProvisionRollbackAction::ReadGuard =>
            observed matches ProvisionRollbackObservation::Detached(None),
        ProvisionRollbackAction::FenceGuard(guard) =>
            observed matches ProvisionRollbackObservation::Guard(Some(actual)) && actual == guard,
        ProvisionRollbackAction::FenceProvider =>
            observed matches ProvisionRollbackObservation::Guard(None),
        ProvisionRollbackAction::RecheckPlacement =>
            observed matches ProvisionRollbackObservation::Fenced(present) && present,
    }
}

pub open spec fn provision_home_inventory_match(
    target: ProvisionHomeRequest<'_>, rows: Seq<ProvisionHomeRequest<'_>>, index: int,
) -> bool {
    0 <= index < rows.len()
        && (rows[index].sandbox@, rows[index].volume@) == (target.sandbox@, target.volume@)
}

pub open spec fn provision_home_inventory_result(
    target: ProvisionHomeRequest<'_>, rows: &[ProvisionHomeRequest<'_>], selected: ProvisionHomeSelection,
) -> bool {
    match selected {
        ProvisionHomeSelection::Missing => forall|index: int|
            !#[trigger] provision_home_inventory_match(target, rows@, index),
        ProvisionHomeSelection::Unique(index) => provision_home_inventory_match(target, rows@, index as int)
            && forall|other: int| #[trigger] provision_home_inventory_match(target, rows@, other)
                ==> other == index as int,
        ProvisionHomeSelection::Duplicate => exists|first: int, second: int| first < second
            && provision_home_inventory_match(target, rows@, first)
            && provision_home_inventory_match(target, rows@, second),
    }
}


pub open spec fn provision_home_request_equal(
    left: ProvisionHomeRequest<'_>, right: ProvisionHomeRequest<'_>,
) -> bool {
    let left_scope = match left.scope { Some(scope) => Some(scope@), None => None };
    let right_scope = match right.scope { Some(scope) => Some(scope@), None => None };
    (left.sandbox@, left.volume@, left.mode, left.storage_class@, left.capacity_gib,
        left.template_name@, left.template_generation@, left_scope)
        == (right.sandbox@, right.volume@, right.mode, right.storage_class@, right.capacity_gib,
            right.template_name@, right.template_generation@, right_scope)
}

pub open spec fn provision_home_readback_result(
    target: ProvisionHomeRequest<'_>, rows: &[ProvisionHomeRequest<'_>], action: ProvisionHomeReadback,
) -> bool {
    match action {
        ProvisionHomeReadback::Missing => provision_home_inventory_result(target, rows, ProvisionHomeSelection::Missing),
        ProvisionHomeReadback::Conflict => provision_home_inventory_result(target, rows, ProvisionHomeSelection::Duplicate)
            || exists|index: usize| #[trigger] provision_home_inventory_result(target, rows, ProvisionHomeSelection::Unique(index))
                && !provision_home_request_equal(target, rows@[index as int]),
        ProvisionHomeReadback::Validate(index) => provision_home_inventory_result(target, rows, ProvisionHomeSelection::Unique(index))
            && provision_home_request_equal(target, rows@[index as int]),
    }
}

pub open spec fn provision_forward_action_result<P, W, R, Q, M, B, E>(
    observed: ProvisionForwardObservation<P, W, R, Q, M, B, E>,
    action: ProvisionForwardAction<P, W, R, Q, M, B, E>,
) -> bool {
    match action {
        ProvisionForwardAction::Admit =>
            observed matches ProvisionForwardObservation::Start(kind, phase)
                && kind is ProvisionSandbox && phase is Executing,
        ProvisionForwardAction::RefuseCustody =>
            observed matches ProvisionForwardObservation::Start(kind, phase)
                && !(kind is ProvisionSandbox && phase is Executing),
        ProvisionForwardAction::ReturnError(error) =>
            (observed matches ProvisionForwardObservation::Admitted(Err(actual)) && actual == error)
                || (observed matches ProvisionForwardObservation::Roster(_, _, Err(actual)) && actual == error)
                || (observed matches ProvisionForwardObservation::Plan(_, _, Err(actual)) && actual == error)
                || (observed matches ProvisionForwardObservation::Bound(_, _, _, Err(actual)) && actual == error)
                || (observed matches ProvisionForwardObservation::Credential(_, _, Err(actual)) && actual == error)
                || (observed matches ProvisionForwardObservation::Bootstrapped(_, Err(actual)) && actual == error),
        ProvisionForwardAction::ReadRoster(parent, workspace) =>
            observed matches ProvisionForwardObservation::Admitted(Ok(values))
                && values == (parent, workspace),
        ProvisionForwardAction::BuildPlan(parent, seed) =>
            observed matches ProvisionForwardObservation::Roster(p, workspace, Ok(roster))
                && (p, workspace, roster) == (parent, seed.workspace, seed.roster),
        ProvisionForwardAction::Bind(parent, seed, plan) =>
            observed matches ProvisionForwardObservation::Plan(p, w, Ok(q))
                && (p, w, q) == (parent, seed, plan),
        ProvisionForwardAction::ReadCredentialSource(parent, seed, bootstrap) =>
            observed matches ProvisionForwardObservation::Bound(p, w, plan, Ok(bound))
                && (p, w, plan, bound) == (parent, seed, bootstrap.plan, bootstrap.freshly_bound),
        ProvisionForwardAction::IssueManaged(parent, seed, bootstrap) =>
            observed matches ProvisionForwardObservation::CredentialSource(p, w, request, source)
                && (p, w, request) == (parent, seed, bootstrap)
                && (source is Managed || source is ManagedConnection),
        ProvisionForwardAction::ReadProvided(parent, seed, bootstrap) =>
            observed matches ProvisionForwardObservation::CredentialSource(p, w, request, source)
                && (p, w, request) == (parent, seed, bootstrap)
                && (source is Provided || source is Binding),
        ProvisionForwardAction::Bootstrap(seed, bootstrap, material) =>
            observed matches ProvisionForwardObservation::Credential(w, request, Ok(m))
                && (w, request, m) == (seed, bootstrap, material),
        ProvisionForwardAction::Finish(seed, response) =>
            observed matches ProvisionForwardObservation::Bootstrapped(w, Ok(b))
                && (w, b) == (seed, response),
    }
}

pub open spec fn provision_checkpoint_member_match(
    target: (&str, &str), members: Seq<NativePoolMember>, index: int,
) -> bool {
    0 <= index < members.len() && (members[index].name@, members[index].uid@) == (target.0@, target.1@)
}

pub open spec fn provision_checkpoint_member_result(
    target: (&str, &str), members: &[NativePoolMember], present: bool,
) -> bool {
    present <==> exists|index: int| #[trigger] provision_checkpoint_member_match(target, members@, index)
}

pub open spec fn provision_allocation_action_result<R, E>(
    observed: ProvisionAllocationObservation<R, E>, action: ProvisionAllocationAction<R, E>,
) -> bool {
    match action {
        ProvisionAllocationAction::ReuseBound =>
            observed matches ProvisionAllocationObservation::RuntimeBound(bound) && bound,
        ProvisionAllocationAction::CheckPlacement =>
            observed matches ProvisionAllocationObservation::RuntimeBound(bound) && !bound,
        ProvisionAllocationAction::ReadJournal =>
            observed matches ProvisionAllocationObservation::Placement(Ok(())),
        ProvisionAllocationAction::Preview =>
            observed matches ProvisionAllocationObservation::Journal(Ok(journaled), home)
                && !journaled && !home,
        ProvisionAllocationAction::BeginJournal(reservation) =>
            (observed matches ProvisionAllocationObservation::Journal(Ok(journaled), _)
                && journaled && reservation is None)
            || (observed matches ProvisionAllocationObservation::Preview(Ok((release, supports)))
                && supports && reservation == Some(release)),
        ProvisionAllocationAction::ConfirmPlain(reservation) =>
            (observed matches ProvisionAllocationObservation::Journal(Ok(journaled), home)
                && !journaled && home && reservation is None)
            || (observed matches ProvisionAllocationObservation::Preview(Ok((release, supports)))
                && !supports && reservation == Some(release))
            || (observed matches ProvisionAllocationObservation::JournalWrite(release, ProvisionJournalWrite::Refused)
                && reservation == release),
        ProvisionAllocationAction::BindJournaled(reservation) =>
            observed matches ProvisionAllocationObservation::JournalWrite(release, ProvisionJournalWrite::Applied)
                && reservation == release,
        ProvisionAllocationAction::BindPlain(reservation) =>
            observed matches ProvisionAllocationObservation::PlainWrite(release, Ok(())) && reservation == release,
        ProvisionAllocationAction::Refuse(error) =>
            (observed matches ProvisionAllocationObservation::Placement(Err(actual)) && actual == error)
            || (observed matches ProvisionAllocationObservation::Journal(Err(actual), _) && actual == error)
            || (observed matches ProvisionAllocationObservation::Preview(Err(actual)) && actual == error)
            || (observed matches ProvisionAllocationObservation::JournalWrite(_, ProvisionJournalWrite::Unavailable(actual))
                && actual == error)
            || (observed matches ProvisionAllocationObservation::PlainWrite(_, Err(actual)) && actual == error),
    }
}

pub open spec fn provision_home_send_result<P, A, E>(
    preparation: P, grant: Result<Option<ProvisionHomeGrant<A>>, E>, action: ProvisionHomeSend<P, A, E>,
) -> bool {
    match action {
        ProvisionHomeSend::Finish(plan) => grant matches Ok(Some(ProvisionHomeGrant::First)) && plan == preparation,
        ProvisionHomeSend::Observe(plan) => grant matches Ok(Some(ProvisionHomeGrant::Observe)) && plan == preparation,
        ProvisionHomeSend::ReadAcknowledged(plan, ack) =>
            grant matches Ok(Some(ProvisionHomeGrant::Accepted(original)))
                && (plan, ack) == (preparation, original),
        ProvisionHomeSend::CustodyLost => grant matches Ok(None),
        ProvisionHomeSend::Refuse(refusal) => grant == Err(refusal),
    }
}

}
