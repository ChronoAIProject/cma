verus! {

pub open spec fn command_integer_result(value: CommandInteger, result: Option<i64>) -> bool {
    match value {
        CommandInteger::Int32(value) => result matches Some(n) && n as int == value as int,
        CommandInteger::Int64(value) => result == Some(value),
        CommandInteger::Other => result.is_none(),
    }
}

pub open spec fn command_optional_unsigned_result(value: Option<Option<u64>>, result: Option<Option<u64>>) -> bool {
    match result {
        Some(None) => value.is_none(),
        Some(Some(n)) => value == Some(Some(n)),
        None => value == Some(None),
    }
}

pub open spec fn command_status_text(outer: &str) -> Seq<char> {
    if outer@ == "admitted"@ || outer@ == "pending_startup"@ {
        "queued"@
    } else if outer@ == "running"@ {
        "in_progress"@
    } else if outer@ == "interrupted"@ {
        "cancelled"@
    } else {
        outer@
    }
}

pub open spec fn command_status_projection_result(outer: &str, nested: Option<&str>, result: Option<&str>) -> bool {
    let agrees = nested matches Some(status) && status@ == outer@;
    match result {
        None => !agrees,
        Some(value) => agrees && value@ == command_status_text(outer),
    }
}

pub open spec fn command_interruption_result(
    fence: Option<i64>, cursor: Option<i64>, receipt: u64, at: bool, failure: bool, result: bool,
) -> bool {
    result <==> at && !failure
        && (fence matches Some(value) && 0 < value)
        && (cursor matches Some(value) && receipt as int <= value as int)
}

pub open spec fn command_guarded_input_result(has_input: bool, terminal: bool, dispatched: bool, result: bool) -> bool {
    !result <==> !has_input || terminal || dispatched
}

pub open spec fn command_queued_marker_value_result(required: bool, result: Option<i32>) -> bool {
    &&& (result == Some(1) <==> required)
    &&& (result.is_none() <==> !required)
}

pub open spec fn command_queued_marker_result(marker: QueuedMarker, required: bool, result: bool) -> bool {
    result <==> if required { marker == QueuedMarker::Present(CommandInteger::Int32(1)) }
        else { marker == QueuedMarker::Missing }
}

pub open spec fn command_failure_sidecar_result<B>(
    kind: CommandFailureKind<B>, result: &CommandFailureSidecar<B>,
) -> bool {
    match result {
        CommandFailureSidecar::Budget(reason) => kind == CommandFailureKind::Budget(*reason),
        CommandFailureSidecar::Capacity(label) => kind == CommandFailureKind::Capacity && label@ == "session_capacity_unavailable"@,
        CommandFailureSidecar::None => kind == CommandFailureKind::Other,
    }
}

pub open spec fn command_failure_restore_result(
    sidecar: StoredFailureSidecar<'_>, failed: bool, dispatched: bool, legacy_failure: bool, result: bool,
) -> bool {
    let compatible = failed && !dispatched && legacy_failure;
    match sidecar {
        StoredFailureSidecar::Budget => result == compatible,
        StoredFailureSidecar::Capacity(value) =>
            result == (compatible && (value matches Some(label) && label@ == "session_capacity_unavailable"@)),
    }
}

pub open spec fn command_mirror_result(field: &str, result: CommandMirror) -> bool {
    &&& ((result is Aggregate) <==> field@ == "record"@)
    &&& ((result is NormalizedStatus) <==> field@ == "status"@)
}

pub open spec fn command_status_mirror_result(stored: Option<&str>, projected: &str, result: bool) -> bool {
    result <==> (stored matches Some(value) && value@ == projected@)
}

// Two values are compared only when both are there. The comparison then has one answer.
#[verifier::prophetic]
pub open spec fn exact_mirror_answers_once<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    expected: Option<&'a T>, stored: Option<&'a T>, equal: F,
) -> bool {
    match (expected, stored) {
        (Some(left), Some(right)) => forall |one: bool, other: bool|
            #[trigger] equal.ensures((left, right), one) && #[trigger] equal.ensures((left, right), other) ==> one == other,
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn command_exact_mirror_result<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    expected: Option<&'a T>, stored: Option<&'a T>, equal: F, result: bool,
) -> bool {
    match (expected, stored) {
        (Some(left), Some(right)) => equal.ensures((left, right), result),
        _ => result == (expected.is_none() && stored.is_none()),
    }
}

#[verifier::prophetic]
pub open spec fn mirrored_field_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    field: MirroredField<'a, T>, projected: &str, equal: F, agrees: bool,
) -> bool {
    if field.name@ == "record"@ {
        agrees
    } else if field.name@ == "status"@ {
        command_status_mirror_result(field.text, projected, agrees)
    } else {
        command_exact_mirror_result(Some(field.expected), field.stored, equal, agrees)
    }
}

#[verifier::prophetic]
pub open spec fn command_mirrors_result<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    event: (Option<&'a T>, Option<&'a T>), fields: &[MirroredField<'a, T>], projected: &str, equal: F, agree: bool,
) -> bool {
    if agree {
        command_exact_mirror_result(event.0, event.1, equal, true)
            && forall |i: int| 0 <= i < fields@.len() ==> mirrored_field_answer(#[trigger] fields@[i], projected, equal, true)
    } else {
        command_exact_mirror_result(event.0, event.1, equal, false)
            || exists |i: int| 0 <= i < fields@.len() && mirrored_field_answer(#[trigger] fields@[i], projected, equal, false)
    }
}

pub open spec fn command_status_write_result(status: &str, result: [CommandStatusWrite<'_>; 2]) -> bool {
    &&& result@[0] matches CommandStatusWrite::Outer { field, status: supplied }
        && field@ == "status"@ && supplied@ == status@
    &&& result@[1] matches CommandStatusWrite::Nested { record, field, status: supplied }
        && record@ == "record"@ && field@ == "status"@ && supplied@ == status@
}

pub open spec fn reconcile_agent_id_result(id: &str, result: Option<&str>) -> bool {
    match result {
        Some(bound) => bound@ == id@ && id@.len() > 0,
        None => id@.len() == 0,
    }
}

// The shard is asked only for a Sandbox ID that both rows name. That ID then has one shard.
#[verifier::prophetic]
pub open spec fn sandbox_shard_answers_once<'a, F: Fn(&'a str) -> u16>(
    outer: Option<&'a str>, nested: Option<&str>, shard_for: F,
) -> bool {
    match (outer, nested) {
        (Some(id), Some(parent)) => id@.len() > 0 && parent@ == id@ ==> forall |one: u16, other: u16|
            #[trigger] shard_for.ensures((id,), one) && #[trigger] shard_for.ensures((id,), other) ==> one == other,
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn reconcile_sandbox_identity_result<'a, F: Fn(&'a str) -> u16>(
    outer: Option<&'a str>, nested: Option<&str>, shard: Option<u64>, shard_for: F, result: Option<&str>,
) -> bool {
    let same_parent = outer matches Some(id) && id@.len() > 0
        && (nested matches Some(parent) && parent@ == id@);
    if same_parent {
        let id = outer->Some_0;
        exists |actual: u16| #[trigger] shard_for.ensures((id,), actual)
            && (match result {
                Some(kept) => kept@ == id@ && shard == Some(actual as u64),
                None => shard != Some(actual as u64),
            })
    } else {
        result.is_none()
    }
}

pub open spec fn reconcile_working_without_approval_result(
    working: bool, policy: ReconcileApprovalPolicy, result: bool,
) -> bool {
    !result <==> !working || policy == ReconcileApprovalPolicy::Malformed
        || policy == (ReconcileApprovalPolicy::Policy { approval_present: true })
}

pub open spec fn dispatched_status_list_rule(statuses: [&'static str; 3]) -> bool {
    &&& statuses@[0]@ == "running"@
    &&& statuses@[1]@ == "in_progress"@
    &&& statuses@[2]@ == "waiting_action"@
}

pub open spec fn runnable_status_list_rule(statuses: [&'static str; 4]) -> bool {
    &&& statuses@[0]@ == "queued"@
    &&& statuses@[1]@ == "running"@
    &&& statuses@[2]@ == "in_progress"@
    &&& statuses@[3]@ == "waiting_action"@
}

pub open spec fn claimable_status_list_rule(statuses: [&'static str; 2]) -> bool {
    &&& statuses@[0]@ == "queued"@
    &&& statuses@[1]@ == "waiting_action"@
}
}
