verus! {

pub open spec fn refresh_writer_parent_rule<C>(owner: &str, parent_owner: &str, status: SandboxStatus, checkpoint: Option<&C>, result: bool) -> bool {
    result <==> owner@ == parent_owner@ && status is Active && checkpoint is None
}

pub open spec fn refresh_writer_operation_rule(sequence: u64, operation: Option<(u64, AgentOperationDelivery, bool)>, result: bool) -> bool {
    result <==> operation == Some((sequence, AgentOperationDelivery::DispatchFenced, true))
}

pub open spec fn refresh_parent_rule<P>(parent: P, queued: bool, result: Option<P>) -> bool {
    match result {
        Some(guard) => !queued && guard == parent,
        None => queued,
    }
}

pub open spec fn refresh_commit_rule<E>(admission: Result<(), RefreshAdmission<E>>, result: RefreshCommit<E>) -> bool {
    match result {
        RefreshCommit::Dispatch => admission is Ok,
        RefreshCommit::Retry => admission == Err(RefreshAdmission::Conflict),
        RefreshCommit::Return(error) => admission == Err(RefreshAdmission::Refused(error)),
    }
}

pub open spec fn refresh_guidance_rule(pinned: Option<&str>, requested: &str, result: &str) -> bool {
    (pinned is Some ==> pinned == Some(result)) && (pinned is None ==> result == requested)
}

pub open spec fn refresh_source_rule(origin: Option<&str>, result: RefreshSource<'_>) -> bool {
    match result {
        RefreshSource::Context => origin is None,
        RefreshSource::Transport(value) => origin == Some(value),
    }
}

pub open spec fn refresh_receipt_rule<R>(source: RefreshSource<'_>, receipt: Option<R>, result: Option<(R, Option<&str>)>) -> bool {
    match result {
        Some((value, origin)) => receipt == Some(value) && refresh_source_rule(origin, source),
        None => receipt is None,
    }
}

pub open spec fn refresh_pending_rule(settled: u64, requested: u64, result: bool) -> bool {
    result <==> requested > settled
}

pub open spec fn refresh_failure_rule(requested: u64, previous: Option<u64>, delivery: AgentOperationDelivery, result: bool) -> bool {
    result <==> previous is Some && previous->Some_0 == requested && delivery is PreWriteFailed
}

pub open spec fn valid_guidance_bytes(bytes: Seq<u8>) -> bool {
    0 < bytes.len() <= 16 * 1024 && forall|i: int| 0 <= i < bytes.len() ==> #[trigger] bytes[i] != 0
}

pub open spec fn guidance_entry(text: &[u8], prior: &[String], entry: int) -> Seq<u8> {
    if entry == 0 { text@ } else { vstd::utf8::encode_utf8(prior@[entry - 1]@) }
}

pub open spec fn guidance_rule(revision: Option<u64>, text: &[u8], prior: &[String], result: bool) -> bool {
    result <==> revision != Some(0u64) && prior@.len() <= 8
        && forall|i: int| 0 <= i <= prior@.len() ==> valid_guidance_bytes(#[trigger] guidance_entry(text, prior, i))
}

pub open spec fn refresh_cooldown_rule(times: Option<(u64, u64)>, result: bool) -> bool {
    result <==> times is Some && ((times->Some_0).1 as int) < (times->Some_0).0 as int + 30
}

}
