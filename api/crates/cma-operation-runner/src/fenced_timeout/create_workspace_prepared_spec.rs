use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn prepared_transfer_open_result(slot: Option<u16>, recovery_present: bool, allowed: bool) -> bool {
    allowed <==> slot == Some(0) && !recovery_present
}

pub open spec fn prepared_transfer_read_result<T,E>(observed: Result<Option<T>, E>, action: PreparedRead<T,E>) -> bool {
    &&& (action is Continue <==> observed matches Ok(Some(_)))
    &&& (action is Ordinary <==> observed == Ok(None))
    &&& (action is Error <==> observed is Err)
    &&& (action matches PreparedRead::Continue(value) ==> observed == Ok(Some(value)))
    &&& (action matches PreparedRead::Error(error) ==> observed == Err(error))
}

pub open spec fn prepared_transfer_settlement_result<E>(observed: Result<(),E>, settled: Result<bool,E>) -> bool {
    &&& (settled is Ok <==> observed is Ok)
    &&& (settled matches Ok(complete) ==> complete)
    &&& (settled matches Err(error) ==> observed == Err(error))
}

pub open spec fn prepared_completion_open_result<T,E>(inspection: Result<(),E>, execution: Option<T>, action: PreparedCompletionOpening<T,E>) -> bool {
    &&& (action is RetryInspection <==> inspection is Err)
    &&& (action is MissingExecution <==> inspection is Ok && execution is None)
    &&& (action is Validate <==> inspection is Ok && execution is Some)
    &&& (action matches PreparedCompletionOpening::RetryInspection(error) ==> inspection == Err(error))
    &&& (action matches PreparedCompletionOpening::Validate(value) ==> execution == Some(value))
}

pub open spec fn prepared_inspection_action_result(
    sandbox: &str, binding: Option<PreparedBinding<'_>>, observed: PreparedRuntime<'_>, status: Option<PreparedStatus>,
    process: PreparedProcess, action: PreparedInspectionAction,
) -> bool {
    let present = binding is Some && status is Some;
    let exact = binding matches Some(bound) && (bound.runtime@, Some(observed.generation), sandbox@)
        == (observed.handle@, bound.generation, observed.sandbox@) && observed.running && bound.boot is Some;
    let ready = status matches Some(ready) && ready.installation_ready && ready.credential_ready && !ready.restore_pending;
    &&& (action is MissingBinding <==> binding is None)
    &&& (action is MissingStatus <==> binding is Some && status is None)
    &&& (action is CheckProcess <==> present && exact && process is Unread)
    &&& (action is InvalidIdentity <==> present && exact && process is Invalid)
    &&& (action is Ready <==> present && exact && process is Same && ready)
    &&& (action is Unavailable <==> present && (!exact || (process is Foreign) || (process is Same && !ready)))
}


pub open spec fn prepared_identity_fields(identity: PreparedStepIdentity<'_>) -> (Seq<char>, Seq<char>, Seq<char>) {
    (identity.operation@, identity.request_digest@, identity.workspace@)
}

pub open spec fn prepared_commit_valid(commit: &str) -> bool {
    let bytes = commit.spec_bytes();
    (bytes.len() == 40 || bytes.len() == 64)
        && crate::workspace::hex_prefix(bytes, bytes.len() as int)
}

pub open spec fn prepared_source_matches(source: PreparedSource<'_>, recorded: Option<&str>) -> bool {
    let snapshot = source matches PreparedSource::Snapshot { reference, connected }
        && recorded matches Some(commit) && prepared_commit_valid(commit)
        && (!connected || (reference matches Some(pin) && pin@ == commit@));
    let public_snapshot = source matches PreparedSource::PublicSnapshot { commit }
        && recorded matches Some(value) && value@ == commit@;
    let other = source is Other && recorded is None;
    snapshot || public_snapshot || other
}

pub open spec fn prepared_directory_receipt_valid(request: PreparedDirectoryRequest<'_>, observed: PreparedDirectoryReceipt<'_>, path: &str) -> bool {
    &&& prepared_identity_fields(request.identity) == prepared_identity_fields(observed.identity)
    &&& (request.name@, path@) == (observed.name@, observed.path@)
    &&& prepared_commit_valid(observed.resolved_commit)
    &&& prepared_source_matches(request.source, observed.source_commit)
}

pub open spec fn prepared_directory_receipt_result(request: PreparedDirectoryRequest<'_>, observed: PreparedDirectoryReceipt<'_>, path: &str, valid: bool) -> bool {
    valid <==> prepared_directory_receipt_valid(request, observed, path)
}

pub open spec fn prepared_digest_valid(digest: &str) -> bool {
    let bytes = digest.spec_bytes();
    bytes.len() == 64 && crate::workspace::hex_prefix(bytes, bytes.len() as int)
}

pub open spec fn prepared_commands_prefix(commands: Seq<crate::workspace::Command<'_>>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> {
        let command = #[trigger] commands[i];
        command.index == i as u32 && command.exit_code == 0
            && prepared_digest_valid(command.stdout_sha256) && prepared_digest_valid(command.stderr_sha256)
    }
}

pub open spec fn prepared_setup_receipt_valid(request: PreparedSetupRequest<'_>, observed: PreparedSetupReceipt<'_>) -> bool {
    prepared_identity_fields(request.identity) == prepared_identity_fields(observed.identity)
        && request.command_count == observed.commands@.len()
        && prepared_commands_prefix(observed.commands@, observed.commands@.len() as int)
}

pub open spec fn prepared_setup_receipt_result(request: PreparedSetupRequest<'_>, observed: PreparedSetupReceipt<'_>, valid: bool) -> bool {
    valid <==> prepared_setup_receipt_valid(request, observed)
}

pub open spec fn prepared_completion_receipts_result(
    empty_source: bool, credential_count: usize, path: &str, directory: PreparedDirectoryRequest<'_>, directory_receipt: PreparedDirectoryReceipt<'_>,
    setup: PreparedSetupRequest<'_>, setup_receipt: PreparedSetupReceipt<'_>, valid: bool,
) -> bool {
    valid <==> empty_source && credential_count == 0 && setup.command_count == 0
        && prepared_directory_receipt_valid(directory, directory_receipt, path)
        && prepared_setup_receipt_valid(setup, setup_receipt)
}


pub open spec fn prepared_inspection_binding_result<T>(binding: Option<T>, result: Result<T,PreparedInspectionAction>) -> bool {
    &&& (result is Ok <==> binding is Some)
    &&& (result == Err(PreparedInspectionAction::MissingBinding) <==> binding is None)
    &&& (result matches Ok(value) ==> binding == Some(value))
}

pub open spec fn prepared_process_observation_result<E>(observed: Result<bool,E>, process: PreparedProcess) -> bool {
    let same = observed matches Ok(agrees) && agrees;
    let foreign = observed matches Ok(agrees) && !agrees;
    &&& (process is Invalid <==> observed is Err)
    &&& (process is Foreign <==> foreign)
    &&& (process is Same <==> same)
    &&& (!(process is Unread))
}


pub open spec fn prepared_inspection_continuation_result<T>(action: PreparedInspectionAction, status: Option<T>, next: PreparedInspectionContinuation<T>) -> bool {
    match (action, status) {
        (PreparedInspectionAction::CheckProcess, Some(status)) => next == PreparedInspectionContinuation::Check(status),
        (PreparedInspectionAction::CheckProcess, None) => next == PreparedInspectionContinuation::Finish(PreparedInspectionAction::MissingStatus),
        (other, _) => next == PreparedInspectionContinuation::Finish(other),
    }
}

pub open spec fn prepared_inspection_reply_result(action: PreparedInspectionAction, result: Result<(), PreparedInspectionRefusal>) -> bool {
    match action {
        PreparedInspectionAction::MissingBinding => (result matches Err(PreparedInspectionRefusal::Rejected(detail)) && detail@ == "prepared runtime missing"@),
        PreparedInspectionAction::MissingStatus => (result matches Err(PreparedInspectionRefusal::Rejected(detail)) && detail@ == "prepared runtime status missing"@),
        PreparedInspectionAction::InvalidIdentity => (result matches Err(PreparedInspectionRefusal::Rejected(detail)) && detail@ == "prepared runtime identity invalid"@),
        PreparedInspectionAction::Ready => result is Ok,
        PreparedInspectionAction::Unavailable | PreparedInspectionAction::CheckProcess => (result matches Err(PreparedInspectionRefusal::Unavailable(detail)) && detail@ == "prepared Workspace runtime is no longer ready"@),
    }
}

}
