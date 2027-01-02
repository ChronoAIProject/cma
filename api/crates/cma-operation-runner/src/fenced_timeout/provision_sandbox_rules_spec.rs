use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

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

pub open spec fn provision_roster_result<C, R>(
    observation: ProvisionRosterObservation<C, R>, action: ProvisionRosterAction<C, R>,
) -> bool {
    match action {
        ProvisionRosterAction::Empty => observation matches ProvisionRosterObservation::Pins(count) && count == 0,
        ProvisionRosterAction::ReadCapabilities => observation matches ProvisionRosterObservation::Pins(count) && count > 0,
        ProvisionRosterAction::ReadRevisions(capabilities) =>
            observation matches ProvisionRosterObservation::Capabilities(original, supported)
                && supported && original == capabilities,
        ProvisionRosterAction::Ready(capabilities, revisions) =>
            observation matches ProvisionRosterObservation::Revisions(original, pinned)
                && (original, pinned) == (capabilities, revisions),
        ProvisionRosterAction::Retry => observation is Unavailable,
        ProvisionRosterAction::Refuse => observation is Invalid
            || (observation matches ProvisionRosterObservation::Capabilities(_, supported) && !supported),
    }
}

pub open spec fn provision_runtime_boot_result(
    binding: Option<&RuntimeBinding>, generation: u64, selected: Option<&str>,
) -> bool {
    let matching = binding matches Some(runtime) && runtime.provision_generation == Some(generation)
        && runtime.boot_id is Some
        && cma_sandbox_domain::runtime_binding::runtime_boot_id_shape_rule(runtime, runtime.boot_id is Some);
    match selected {
        Some(boot) => matching && (binding matches Some(runtime) && runtime.boot_id->0@ == boot@),
        None => !matching,
    }
}

pub open spec fn provision_home_ack_result(
    observed: Option<ProvisionHomeReceipt<'_>>, acknowledged: ProvisionHomeReceipt<'_>,
    same_native_authority: bool, verify: bool,
) -> bool {
    !verify <==> same_native_authority
        && (observed matches Some(actual)
            && (actual.volume@, actual.request_digest@, actual.storage_reference@, actual.storage_generation@)
                == (acknowledged.volume@, acknowledged.request_digest@, acknowledged.storage_reference@, acknowledged.storage_generation@))
}

pub open spec fn provision_workspace_name_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
        || byte == b'.' || byte == b'_' || byte == b'-'
}

pub open spec fn provision_commit_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn provision_commit_bytes(bytes: Seq<u8>) -> bool {
    (bytes.len() == 40 || bytes.len() == 64)
        && forall|i: int| 0 <= i < bytes.len() ==> provision_commit_byte(#[trigger] bytes[i])
}

pub open spec fn provision_optional_commit(commit: Option<&str>) -> bool {
    commit is None
        || (commit matches Some(text) && provision_commit_bytes(text.spec_bytes()))
}

pub open spec fn provision_bootstrap_command(command: CommandReceipt, index: int) -> bool {
    &&& command.index as int == index
    &&& command.exit_code == 0
    &&& cma_runtime_wire::provider_finality::provider_finality_digest_rule(encode_utf8(command.stdout_sha256@))
    &&& cma_runtime_wire::provider_finality::provider_finality_digest_rule(encode_utf8(command.stderr_sha256@))
}

pub open spec fn provision_bootstrap_envelope(
    plan: ProvisionBootstrapPlan<'_>, readback: ProvisionBootstrapReadback<'_>,
) -> bool {
    let name = encode_utf8(plan.workspace.name@);
    let observed = readback.workspace;
    let source = match &plan.workspace.source {
        WorkspaceSource::RepositorySnapshot { .. } =>
            observed.source_commit matches Some(commit) && provision_commit_bytes(encode_utf8(commit@)),
        WorkspaceSource::PublicRepositorySnapshot { commit, .. } =>
            observed.source_commit matches Some(source) && source@ == commit@
                && provision_commit_bytes(encode_utf8(commit@)),
        _ => observed.source_commit is None,
    };
    &&& (readback.fence, readback.operation@) == (plan.fence, plan.operation@)
    &&& (observed.workspace_id@, observed.name@, observed.path@) == (plan.workspace.workspace_id@, plan.workspace.name@, plan.path@)
    &&& 0 < name.len() <= 64 && name[0] != b'.'
    &&& forall|i: int| 0 <= i < name.len() ==> provision_workspace_name_byte(#[trigger] name[i])
    &&& provision_commit_bytes(encode_utf8(observed.resolved_commit@))
    &&& source
}

pub open spec fn provision_bootstrap_wire(
    plan: ProvisionBootstrapPlan<'_>, readback: ProvisionBootstrapReadback<'_>,
) -> bool {
    &&& provision_bootstrap_envelope(plan, readback)
    &&& readback.commands@.len() == plan.command_count
    &&& forall|i: int| 0 <= i < readback.commands@.len() ==> provision_bootstrap_command(#[trigger] readback.commands@[i], i)
}

pub open spec fn provision_bootstrap_pin(
    plan: ProvisionBootstrapPlan<'_>, readback: ProvisionBootstrapReadback<'_>,
) -> bool {
    !(plan.workspace.source matches WorkspaceSource::RepositorySnapshot { reference: Some(pin), .. }
        && readback.workspace.source_commit matches Some(actual)
        && {
            let expected = encode_utf8(pin@);
            let observed = encode_utf8(actual@);
            (expected.len() == 40 || expected.len() == 64)
                && crate::workspace::hex_prefix(expected, expected.len() as int)
                && (observed.len() != expected.len()
                    || !crate::workspace::ascii_prefix(observed, expected, observed.len() as int))
        })
}

pub open spec fn provision_bootstrap_receipt_result(
    plan: ProvisionBootstrapPlan<'_>, readback: ProvisionBootstrapReadback<'_>,
    result: Result<(), ProvisionBootstrapRefusal>,
) -> bool {
    let wire = provision_bootstrap_wire(plan, readback);
    let pinned = provision_bootstrap_pin(plan, readback);
    &&& (result == Err(ProvisionBootstrapRefusal::Wire)) <==> !wire
    &&& (result == Err(ProvisionBootstrapRefusal::Startup)) <==> (wire && !pinned)
    &&& (result == Ok(())) <==> (wire && pinned)
}

pub open spec fn provision_execution_matches(execution: Option<(u64, u64, u32)>, planned: u32) -> bool {
    execution matches Some((_, _, depth)) && depth == planned
}

pub open spec fn provision_bootstrap_request_action_result<Target, Error>(
    observed: ProvisionBootstrapRequestObservation<'_, Target, Error>,
    action: ProvisionBootstrapRequestAction<'_, Target, Error>,
) -> bool {
    match action {
        ProvisionBootstrapRequestAction::ReadBoot =>
            observed matches ProvisionBootstrapRequestObservation::Entry(entry)
                && provision_bootstrap_entry_result(entry, action is ReadBoot),
        ProvisionBootstrapRequestAction::ReadHome(boot) =>
            observed matches ProvisionBootstrapRequestObservation::Boot(Some(original))
                && boot@ == original@,
        ProvisionBootstrapRequestAction::ReadExecution(target, boot) =>
            observed matches ProvisionBootstrapRequestObservation::Home(original, Ok(expected))
                && (target, boot@) == (expected, original@),
        ProvisionBootstrapRequestAction::Build(target, boot, command, total) =>
            observed matches ProvisionBootstrapRequestObservation::Execution {
                target: expected, boot: original, admitted: Some((cmd, max, depth)), planned_depth,
            } && depth == planned_depth
                && (target, boot@, command, total) == (expected, original@, cmd, max),
        ProvisionBootstrapRequestAction::InvalidAuthority => match observed {
            ProvisionBootstrapRequestObservation::Entry(entry) =>
                provision_bootstrap_entry_result(entry, action is ReadBoot),
            ProvisionBootstrapRequestObservation::Execution { admitted, planned_depth, .. } =>
                !provision_execution_matches(admitted, planned_depth),
            _ => observed matches ProvisionBootstrapRequestObservation::Boot(None),
        },
        ProvisionBootstrapRequestAction::Refuse(error) =>
            observed matches ProvisionBootstrapRequestObservation::Home(_, Err(original)) && error == original,
    }
}

pub open spec fn provision_rollback_home_result<Request>(
    detached: bool, dispatched: bool, home: Option<ProvisionRollbackHome<Request>>, selected: Option<Request>,
) -> bool {
    let eligible = !detached && dispatched
        && (home matches Some(original) && !original.released && !original.native_claim && !original.receipt);
    &&& selected is Some <==> eligible
    &&& selected matches Some(actual) ==> (home matches Some(original) && actual == original.request)
}

pub open spec fn provision_progress_write_result(
    write: ProvisionProgressWrite, action: ProvisionProgressAction,
) -> bool {
    &&& action is Continue <==> write is Applied
    &&& action is LoseCustody <==> write is StaleFence
    &&& action is Retry <==> (write is Superseded || write is Unavailable)
}

pub open spec fn provision_progress_timestamp_result(retained: &str, sampled: &str, selected: &str) -> bool {
    let precedes = crate::writer::lexically_before(sampled.spec_bytes(), retained.spec_bytes());
    (precedes ==> selected@ == retained@) && (!precedes ==> selected@ == sampled@)
}

pub open spec fn provision_credential_result(
    observed: ProvisionCredentialObservation<'_>, action: ProvisionCredentialAction,
) -> bool {
    let original = observed matches ProvisionCredentialObservation::Material { sandbox, owner, same_source, generation }
        && (sandbox.0@, owner.0@) == (sandbox.1@, owner.1@) && same_source && generation == 1;
    let source = observed matches ProvisionCredentialObservation::Source(allowed) && allowed;
    let managed = observed matches ProvisionCredentialObservation::Connection(allowed, managed)
        && allowed && managed;
    let provided = observed matches ProvisionCredentialObservation::Connection(allowed, managed)
        && allowed && !managed;
    let parsed = observed matches ProvisionCredentialObservation::Expiry(Some(_), _);
    let grant = observed matches ProvisionCredentialObservation::Grant { actual, expected: Some(expected), .. }
        && actual@ == expected@;
    let expiring = observed matches ProvisionCredentialObservation::Grant { expires, now, margin, .. }
        && expires as int <= now as int + margin as int;
    &&& action is ValidateSource <==> original
    &&& action is ValidateConnection <==> source
    &&& action is ReadExpiry <==> managed
    &&& match action {
        ProvisionCredentialAction::ReadGrant { expires, now } =>
            observed matches ProvisionCredentialObservation::Expiry(Some(original_expiry), sampled)
                && (expires, now) == (original_expiry, sampled),
        _ => !parsed,
    }
    &&& action is Ready <==> (provided || (grant && !expiring))
    &&& action is Expiring <==> (grant && expiring)
    &&& action is Refuse <==> !(original || source || managed || provided || parsed || grant)
}

pub open spec fn provision_home_capture_result<Storage, Inventory, Receipt, Error>(
    observed: ProvisionHomeCaptureObservation<Storage, Inventory, Receipt, Error>,
    action: ProvisionHomeCaptureAction<Storage, Inventory, Receipt, Error>,
) -> bool {
    use ProvisionHomeCaptureObservation as Observation;
    match action {
        ProvisionHomeCaptureAction::CheckScope(storage) =>
            observed matches Observation::Storage(Some(original)) && storage == original,
        ProvisionHomeCaptureAction::ReadInventory(storage) =>
            observed matches Observation::Scope(original, in_scope) && in_scope && storage == original,
        ProvisionHomeCaptureAction::Validate(index, rows) =>
            observed matches Observation::Inventory(Ok((ProvisionHomeReadback::Validate(original), inventory)))
                && (index, rows) == (original, inventory),
        ProvisionHomeCaptureAction::ConfirmExpiry =>
            observed matches Observation::Inventory(Ok((ProvisionHomeReadback::Missing, _))),
        ProvisionHomeCaptureAction::Pending =>
            observed matches Observation::Expired(Ok(expired)) && !expired,
        ProvisionHomeCaptureAction::Outstanding =>
            observed matches Observation::Expired(Ok(expired)) && expired,
        ProvisionHomeCaptureAction::Observed(receipt) =>
            observed matches Observation::Receipt(Ok(original)) && receipt == original,
        ProvisionHomeCaptureAction::MissingStorage => observed matches Observation::Storage(None),
        ProvisionHomeCaptureAction::Conflict =>
            (observed matches Observation::Scope(_, in_scope) && !in_scope)
                || observed matches Observation::Inventory(Ok((ProvisionHomeReadback::Conflict, _))),
        ProvisionHomeCaptureAction::Refuse(error) => match observed {
            Observation::Inventory(Err(original))
            | Observation::Receipt(Err(original))
            | Observation::Expired(Err(original)) => error == original,
            _ => !(action is Refuse),
        },
    }
}

pub open spec fn provision_warm_pool_entry_result<Pool>(
    entry: ProvisionWarmPoolEntry<Pool>, action: ProvisionWarmPoolAction<Pool>,
) -> bool {
    let recover = entry.attempt > 1 || entry.write_fence > entry.origin_fence;
    match action {
        ProvisionWarmPoolAction::OrdinaryHome => entry.canary || entry.pool is None,
        ProvisionWarmPoolAction::ReadOriginal(pool) => !entry.canary && entry.pool == Some(pool) && recover,
        ProvisionWarmPoolAction::Fresh(pool) => !entry.canary && entry.pool == Some(pool) && !recover,
    }
}

pub open spec fn provision_execution_entry_result<Execution>(
    admitted: Option<Execution>, configured: Execution, has_home: bool,
    action: ProvisionExecutionAction<Execution>,
) -> bool {
    match action {
        ProvisionExecutionAction::Keep(original) => admitted == Some(original),
        ProvisionExecutionAction::Pin(new, save) => admitted is None && new == configured && save == has_home,
    }
}

pub open spec fn provision_home_prepare_result<Home, Storage, Plan, Error>(
    observed: ProvisionHomePrepareObservation<Home, Storage, Plan, Error>,
    action: ProvisionHomePrepareAction<Home, Storage, Plan, Error>,
) -> bool {
    use ProvisionHomePrepareObservation as Observation;
    match action {
        ProvisionHomePrepareAction::CheckPlacement(home) => observed == Observation::Home(Some(home)),
        ProvisionHomePrepareAction::ReadStorage(home) => observed == Observation::BeforePlan(home, Ok(())),
        ProvisionHomePrepareAction::Plan(home, storage) => observed == Observation::Storage(home, Some(storage)),
        ProvisionHomePrepareAction::RecheckPlacement(home, storage, plan) => observed == Observation::Plan(home, storage, Ok(plan)),
        ProvisionHomePrepareAction::RequestGrant(home, storage, plan) => observed == Observation::BeforeGrant(home, storage, plan, Ok(())),
        ProvisionHomePrepareAction::MissingHomeOrStorage =>
            (observed matches Observation::Home(None))
                || (observed matches Observation::Storage(_, None)),
        ProvisionHomePrepareAction::Refuse(error) =>
            (observed matches Observation::BeforePlan(_, Err(original)) && error == original)
            || (observed matches Observation::Plan(_, _, Err(original)) && error == original)
            || (observed matches Observation::BeforeGrant(_, _, _, Err(original)) && error == original),
    }
}

pub open spec fn provision_warm_pool_selection_result<Release, Home, Error>(
    observed: ProvisionWarmPoolObservation<'_, Release, Home, Error>,
    action: ProvisionWarmPoolSelection<'_, Release, Home, Error>,
) -> bool {
    use ProvisionWarmPoolObservation as Observation;
    match action {
        ProvisionWarmPoolSelection::Guarded(pool) =>
            observed matches Observation::Select(Some(original), _, _) && original@ == pool@,
        ProvisionWarmPoolSelection::CheckRelease(release) =>
            observed matches Observation::Select(None, required, Some(original)) && required && release == original,
        ProvisionWarmPoolSelection::Fresh =>
            (observed matches Observation::Select(None, required, release) && (!required || release is None))
                || (observed matches Observation::ReleaseCurrent(current) && current),
        ProvisionWarmPoolSelection::RefreshRelease =>
            observed matches Observation::ReleaseCurrent(current) && !current,
        ProvisionWarmPoolSelection::Save(home) => observed == Observation::Adopt(Ok(Some(home))),
        ProvisionWarmPoolSelection::ReadOpenClaim => observed == Observation::Adopt(Ok(None)),
        ProvisionWarmPoolSelection::OrdinaryHome =>
            observed matches Observation::OpenClaim(Ok(open)) && !open,
        ProvisionWarmPoolSelection::Retry =>
            observed matches Observation::OpenClaim(Ok(open)) && open,
        ProvisionWarmPoolSelection::Refuse(error) =>
            observed == Observation::Adopt(Err(error)) || observed == Observation::OpenClaim(Err(error)),
    }
}

pub open spec fn provision_bootstrap_parent_result<Parent, Error>(
    observed: ProvisionBootstrapParentObservation<Parent, Error>,
    action: ProvisionBootstrapParentAction<Parent, Error>,
) -> bool {
    use ProvisionBootstrapParentObservation as Observation;
    match action {
        ProvisionBootstrapParentAction::ReadParent =>
            observed matches Observation::Entry(kind, phase, None)
                && kind is ProvisionSandbox && phase is Executing,
        ProvisionBootstrapParentAction::ReadRuntime(parent, fresh) =>
            (fresh && (observed matches Observation::Entry(kind, phase, Some(original))
                && kind is ProvisionSandbox && phase is Executing && original == parent))
            || (!fresh && observed == Observation::Read(Ok(Some(parent)))),
        ProvisionBootstrapParentAction::Run(parent, fresh) =>
            observed matches Observation::Runtime(original, came_from_bind, present)
                && present && (original, came_from_bind) == (parent, fresh),
        ProvisionBootstrapParentAction::RuntimeMissing =>
            observed matches Observation::Runtime(_, _, present) && !present,
        ProvisionBootstrapParentAction::LoseCustody =>
            (observed matches Observation::Entry(kind, phase, _)
                && !(kind is ProvisionSandbox && phase is Executing))
            || observed matches Observation::Read(Ok(None)),
        ProvisionBootstrapParentAction::Refuse(error) => observed == Observation::Read(Err(error)),
    }
}

pub open spec fn provision_bootstrap_send_result<Handle, Response, StoreError, ProviderError>(
    observed: ProvisionBootstrapSendObservation<'_, Handle, Response, StoreError, ProviderError>,
    action: ProvisionBootstrapSendAction<'_, Handle, Response, StoreError, ProviderError>,
) -> bool {
    use ProvisionBootstrapSendObservation as Observation;
    match action {
        ProvisionBootstrapSendAction::Fresh(binding) =>
            observed matches Observation::Binding(fresh, Some(original))
                && fresh && binding == original,
        ProvisionBootstrapSendAction::Adopt =>
            observed matches Observation::Binding(fresh, _) && !fresh,
        ProvisionBootstrapSendAction::BindingMissing =>
            observed matches Observation::Binding(fresh, None) && fresh,
        ProvisionBootstrapSendAction::ConfirmReceiver(handle) => observed == Observation::Handle(Ok(handle)),
        ProvisionBootstrapSendAction::ReceiverMissing => observed matches Observation::Reply(Ok(None)),
        ProvisionBootstrapSendAction::ReceiverError(error) => observed == Observation::Reply(Err(error)),
        ProvisionBootstrapSendAction::ValidateReceipt(response) => observed == Observation::Reply(Ok(Some(Ok(response)))),
        ProvisionBootstrapSendAction::Complete(response) => observed == Observation::Receipt(response, Ok(())),
        ProvisionBootstrapSendAction::Refuse(error) =>
            observed == Observation::Handle(Err(error))
                || (observed matches Observation::Receipt(_, Err(original)) && error == original),
        ProvisionBootstrapSendAction::SendRefused(error) =>
            observed == Observation::Reply(Ok(Some(Err(error)))),
    }
}

pub open spec fn provision_issuance_result<Issuer, Material, Error, CustodyError>(
    observed: ProvisionIssuanceObservation<Issuer, Material, Error, CustodyError>,
    action: ProvisionIssuanceAction<Issuer, Material, Error>,
) -> bool {
    use ProvisionIssuanceObservation as Observation;
    match action {
        ProvisionIssuanceAction::Issue(issuer) => observed == Observation::Issuer(Some(issuer)),
        ProvisionIssuanceAction::MissingIssuer => observed == Observation::Issuer(None),
        ProvisionIssuanceAction::Ready(material) =>
            observed == Observation::Managed(Ok(material)) || observed == Observation::Supplied(Ok(Some(material))),
        ProvisionIssuanceAction::Settle(error) => observed == Observation::Managed(Err(error)),
        ProvisionIssuanceAction::Retry =>
            observed == Observation::Supplied(Ok(None)) || observed matches Observation::Supplied(Err(_)),
    }
}

pub open spec fn provision_issuance_ruling_is_terminal<Cause, StoreError>(
    ruling: Result<Confirmed<Cause>, StoreError>,
) -> bool {
    ruling matches Ok(Confirmed::Applied(_) | Confirmed::Replayed(_))
}

pub open spec fn provision_issuance_refusal_result<Error, Cause, StoreError>(
    observed: ProvisionIssuanceFailure<Error, Cause, StoreError>,
    action: ProvisionIssuanceRefusal<Error>,
) -> bool {
    use ProvisionIssuanceFailure as Observation;
    match action {
        ProvisionIssuanceRefusal::ReadRuling(error) =>
            observed matches Observation::Issuer(original, uncertain) && original == error && uncertain,
        ProvisionIssuanceRefusal::Classify(error) =>
            (observed matches Observation::Issuer(original, uncertain) && original == error && !uncertain)
                || (observed matches Observation::Ruling(original, ruling) && original == error && !provision_issuance_ruling_is_terminal(ruling)),
        ProvisionIssuanceRefusal::Fatal =>
            (observed matches Observation::Ruling(_, ruling) && provision_issuance_ruling_is_terminal(ruling))
                || (observed matches Observation::Classified(retryable) && !retryable),
        ProvisionIssuanceRefusal::Retry => observed matches Observation::Classified(retryable) && retryable,
    }
}

pub open spec fn provision_retained_warm_home_result<Detached, Guard, Error>(
    observed: Result<Option<ProvisionRetainedWarmHome<Detached, Guard>>, Error>,
    action: Result<ProvisionWarmHomeRecovery<Detached, Guard>, Error>,
) -> bool {
    use ProvisionRetainedWarmHome as Retained;
    use ProvisionWarmHomeRecovery as Action;
    match action {
        Err(error) => observed == Err(error),
        Ok(Action::SelectFresh) => observed == Ok(None),
        Ok(Action::SaveDetached(authority)) => observed == Ok(Some(Retained::Detached(authority))),
        Ok(Action::ReuseGuard(pool)) => observed == Ok(Some(Retained::Guarded(pool))),
    }
}

pub open spec fn provision_home_merge_compares<Parent>(
    observed: ProvisionHomeMerge<'_, Parent>,
) -> bool {
    observed matches ProvisionHomeMerge::Order {
        observed_revision, current_revision, observed_activity, current_activity,
    } && current_revision >= observed_revision
        && !crate::writer::lexically_before(current_activity.spec_bytes(), observed_activity.spec_bytes())
}

pub open spec fn provision_home_merge_result<Parent>(
    observed: ProvisionHomeMerge<'_, Parent>,
    action: ProvisionHomeMergeAction<Parent>,
) -> bool {
    let compares = provision_home_merge_compares(observed);
    match action {
        ProvisionHomeMergeAction::ComparePreimage => compares,
        ProvisionHomeMergeAction::Retain(parent) =>
            observed matches ProvisionHomeMerge::Preimage { current, unchanged }
                && current == parent && unchanged,
        ProvisionHomeMergeAction::Refuse => !compares
            && (observed is Order
                || (observed matches ProvisionHomeMerge::Preimage { unchanged, .. } && !unchanged)),
    }
}

pub open spec fn provision_home_recheck_result<Parent, Error>(
    observed: ProvisionHomeRecheck<Parent, Error>,
    action: ProvisionHomeRecheckAction<Parent, Error>,
) -> bool {
    use ProvisionHomeRecheck as Observation;
    use ProvisionHomeRecheckAction as Action;
    match action {
        Action::ReadParent(now_ms) => observed == Observation::Clock(Ok(now_ms)),
        Action::RefuseRead(error) => observed == Observation::Clock(Err(error))
            || (observed matches Observation::Parent(_, Err(original)) && original == error),
        Action::LoseCustody =>
            (observed matches Observation::Parent(_, Ok(None)))
            || (observed matches Observation::Lease { ends, .. } && ends is None),
        Action::Retry => observed matches Observation::Parent(_, Ok(Some((_, bound, same_home))))
            && (bound || !same_home),
        Action::ReadLease(parent, now_ms) =>
            observed matches Observation::Parent(sample, Ok(Some((current, bound, same_home))))
                && sample == now_ms && current == parent && !bound && same_home,
        Action::SetTimer(timer) => observed matches Observation::Lease { now_ms, ends: Some((lease, deadline)) }
            && ({
                let end = if lease <= deadline { lease } else { deadline };
                let ms = super::bounded_timestamp(end as int - now_ms as int);
                &&& (timer is None <==> ms < 0)
                &&& (timer matches Some(value) ==> value as int == ms)
            }),
    }
}

pub open spec fn provision_release_selection_result<Release>(
    selection: ProvisionReleaseSelection<'_, Release>,
    action: ProvisionReleaseAction<'_, Release>,
) -> bool {
    use ProvisionReleaseAction as Action;
    let explicit = selection.explicit_image matches Some(image) && image@.len() > 0;
    let matched = explicit && (selection.admitted matches Some((_, _, member)) && member);
    let agent_fallback = !explicit && (selection.admitted matches Some((_, agent, _)) && agent@.len() > 0);
    match action {
        Action::Use(release, version) =>
            (matched && (selection.admitted matches Some((original, _, _))
                && release == Some(original) && version@ == selection.configured_version@))
            || (agent_fallback && (selection.admitted matches Some((original, agent, _))
                && release == Some(original) && version@ == agent@))
            || (!matched && !agent_fallback
                && (selection.explicit_image is Some
                    || (selection.home_reservation && selection.configured is None)
                    || (!selection.home_reservation && !selection.has_lane_revisions))
                && release == selection.configured && version@ == selection.configured_version@),
        Action::CheckCurrent(release, version) =>
            !matched && !agent_fallback && selection.explicit_image is None && selection.home_reservation
                && selection.configured == Some(release) && version@ == selection.configured_version@,
        Action::ReserveLegacy =>
            !matched && !agent_fallback && selection.explicit_image is None
                && !selection.home_reservation && selection.has_lane_revisions,
    }
}

pub open spec fn provision_native_home_retry_result<Failure, Delay, Class>(
    observed: ProvisionNativeHomeRetry<Failure, Delay, Class>,
    action: ProvisionNativeHomeRetryAction<Failure, Delay, Class>,
) -> bool {
    use ProvisionNativeHomeRetry as Observation;
    use ProvisionNativeHomeRetryAction as Action;
    match action {
        Action::Return(failure) =>
            (observed matches Observation::Classified { failure: original, retryable, .. }
                && !retryable && original == failure)
            || (observed matches Observation::Home { failure: original, unresolved_native, .. }
                && !unresolved_native && original == failure),
        Action::ReadHome(failure, pending) =>
            observed matches Observation::Classified { failure: original, retryable, claim_pending }
                && retryable && original == failure && claim_pending == pending,
        Action::ReadClass =>
            observed matches Observation::Home { unresolved_native, claim_pending, .. }
                && unresolved_native && claim_pending,
        Action::FromStart(delay) =>
            (observed matches Observation::Home { unresolved_native, claim_pending, configured, .. }
                && unresolved_native && !claim_pending && configured == delay)
            || (observed matches Observation::Class { configured, class, .. }
                && class is None && configured == delay),
        Action::FromObservation(delay, class) =>
            observed matches Observation::Class {
                class: Some(original), configured, one_second, configured_below_cap,
            } && original == class
                && ((configured_below_cap && delay == configured)
                    || (!configured_below_cap && delay == one_second)),
    }
}

}
