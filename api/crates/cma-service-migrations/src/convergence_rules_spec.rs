verus! {

pub open spec fn convergence_action_rule(status: &str, result: ConvergenceAction) -> bool {
    &&& result is KeepActive <==> status@ == "credential_rotating"@
    &&& result is ReturnPaused <==> status@ == "reviving"@
}

pub open spec fn convergence_work_rule(action: ConvergenceAction, result: &ConvergenceWork<'_>) -> bool {
    &&& result.clear_operation <==> !(action is KeepActive)
    &&& result.release_owner_slot <==> action is FailProvisioning
    &&& action is KeepActive ==> result.status@ == "active"@
    &&& action is ReturnPaused ==> result.status@ == "paused"@
    &&& action is FailProvisioning ==> result.status@ == "failed"@
}

pub open spec fn convergence_identity_rule(
    requested: &str, original_owner: &str, recorded: &str, recorded_owner: &str, result: bool,
) -> bool {
    result <==> (requested@, original_owner@) == (recorded@, recorded_owner@)
}

pub open spec fn convergence_counters_rule(
    revision: i64, embedded: i64, fence: i64, result: Option<(i64, i64)>,
) -> bool {
    &&& result is Some <==> revision == embedded && 1 <= revision < i64::MAX && 1 <= fence < i64::MAX
    &&& result matches Some((next_revision, next_fence)) ==>
        next_revision as int == revision as int + 1 && next_fence as int == fence as int + 1
}

pub open spec fn convergence_write_rule(modified: u64, result: bool) -> bool {
    result <==> modified == 1
}

pub open spec fn convergence_nonempty_rule(value: Option<&str>, result: Option<&str>) -> bool {
    &&& result is Some <==> (value matches Some(text) && text@.len() > 0)
    &&& result matches Some(text) ==> value == Some(text)
}

pub open spec fn convergence_inventory_rule(completed: bool, result: bool) -> bool {
    result != completed
}

pub open spec fn suspended_runtime_rule<T>(runtime: Option<&T>, receipt: bool, result: Option<&T>) -> bool {
    &&& receipt ==> result == runtime
    &&& !receipt ==> result is None
}

pub open spec fn revive_bootstrap_rule(active: Option<&str>, migration: &str, index_ready: bool, result: bool) -> bool {
    !result <==> index_ready && !(active matches Some(id) && id@ == migration@)
}

pub open spec fn revive_drain_rule(rows: usize, result: bool) -> bool {
    result <==> rows == 0
}


pub open spec fn convergence_integer_rule(input: StoredConvergenceInteger, result: Option<i64>) -> bool {
    &&& result is None <==> input is Invalid
    &&& (input matches StoredConvergenceInteger::Narrow(value) ==> result is Some && result->Some_0 as int == value as int)
    &&& (input matches StoredConvergenceInteger::Wide(value) ==> result == Some(value))
}

pub open spec fn convergence_document_rule<T>(input: &ConvergenceDocument<T>, result: &Result<Option<T>, &str>) -> bool {
    match input {
        ConvergenceDocument::Absent => result == &Ok(None),
        ConvergenceDocument::Present(doc) => result == &Ok(Some(*doc)),
        ConvergenceDocument::Invalid => result matches Err(reason) && reason@ == "invalid legacy sandbox record"@,
    }
}

pub open spec fn paused_recovery_rule<T>(recovery: Option<&T>, result: Option<&str>) -> bool {
    &&& result is Some <==> recovery is Some
    &&& result matches Some(path) ==> path@ == "record.lifecycle.home_recovery.resume_pause"@
}

pub open spec fn revive_row_identity_rule<T>(id: &Option<T>, result: &Result<T, ()>) -> bool {
    &&& result is Err <==> id is None
    &&& result matches Ok(value) ==> id == &Some(*value)
}

pub open spec fn convergence_shard_rule<T>(stored: &Option<T>, result: &ConvergenceShard<T>) -> bool {
    &&& result is DeriveFromId <==> stored is None
    &&& result matches ConvergenceShard::Preserve(value) ==> stored == &Some(*value)
}

}
