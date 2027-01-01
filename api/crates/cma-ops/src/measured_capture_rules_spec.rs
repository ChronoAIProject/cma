verus! {

pub open spec fn measured_writer_floor_rule<Floor, Unreadable>(
    observed: Result<Option<Floor>, Unreadable>, result: Result<Option<Floor>, &'static str>,
) -> bool {
    match observed {
        Ok(floor) => result == Ok(floor),
        Err(_) => result matches Err(error) && error@ == AUTHORITY@,
    }
}

pub open spec fn measured_route_rule(arguments: Seq<String>, route: MeasuredRoute<'_>) -> bool {
    match route {
        MeasuredRoute::Backfill(Some(predecessor)) => arguments.len() == 2
            && arguments[0]@ == "--measured-index-backfill"@ && predecessor@ == arguments[1]@,
        MeasuredRoute::Backfill(None) => arguments.len() == 1 && arguments[0]@ == "--measured-index-backfill"@,
        MeasuredRoute::Certify => arguments.len() == 1 && arguments[0]@ == "--measured-index-certify"@,
        MeasuredRoute::Batch(kind) => arguments.len() > 0 && match kind {
            MeasuredBatch::Freeze => arguments[0]@ == "--measured-freeze"@,
            MeasuredBatch::Evidence => arguments[0]@ == "--measured-evidence-read"@,
            MeasuredBatch::Period => arguments[0]@ == "--measured-period-read"@,
            MeasuredBatch::Replay => arguments[0]@ == "--measured-period-replay"@,
        },
        MeasuredRoute::Preview => arguments.len() > 0 && arguments[0]@ == "--measured-preview"@,
        MeasuredRoute::Capture => arguments.len() == 0 || (
            !((arguments.len() == 1 || arguments.len() == 2) && arguments[0]@ == "--measured-index-backfill"@)
            && !(arguments.len() == 1 && arguments[0]@ == "--measured-index-certify"@)
            && arguments[0]@ != "--measured-freeze"@
            && arguments[0]@ != "--measured-evidence-read"@
            && arguments[0]@ != "--measured-period-read"@
            && arguments[0]@ != "--measured-period-replay"@
            && arguments[0]@ != "--measured-preview"@
        ),
    }
}

pub open spec fn measured_target_prefix(bytes: Seq<u8>, preview: bool, offset: usize) -> bool {
    if preview {
        offset == 0 && bytes.len() == 64
    } else {
        offset == 4 && 5 <= bytes.len() <= 128
            && bytes[0] == b's' && bytes[1] == b'b' && bytes[2] == b'x' && bytes[3] == b'_'
    }
}

pub open spec fn measured_target_byte(byte: u8, preview: bool) -> bool {
    (b'0' <= byte <= b'9') || if preview {
        b'a' <= byte <= b'f'
    } else {
        (b'A' <= byte <= b'Z') || (b'a' <= byte <= b'z') || byte == b'_'
    }
}

pub open spec fn measured_target_rule(bytes: Seq<u8>, preview: bool, accepted: bool) -> bool {
    let offset: usize = if preview { 0 } else { 4 };
    accepted == (measured_target_prefix(bytes, preview, offset)
        && forall|j: int| offset <= j < bytes.len() ==> measured_target_byte(#[trigger] bytes[j], preview))
}

pub open spec fn measured_window_input_rule(arguments: Seq<String>, preview: bool, input: Option<MeasuredWindowInput<'_>>) -> bool {
    let name = if preview { "--measured-preview"@ } else { "--measured-capture"@ };
    let valid = arguments.len() == 4 && arguments[0]@ == name
        && measured_target_rule(vstd::utf8::encode_utf8(arguments[1]@), preview, true);
    match input {
        Some(input) => valid && input.target@ == arguments[1]@
            && input.from@ == arguments[2]@ && input.to@ == arguments[3]@,
        None => !valid,
    }
}

pub open spec fn measured_window_rule(from: u64, to: u64, now: u64, window: Option<MeasuredWindow>) -> bool {
    let valid = from < to && (to as int - from as int) <= 900 && to <= now;
    match window {
        Some(window) => valid && window.from == from && window.to == to,
        None => !valid,
    }
}

pub open spec fn measured_batch_input_rule(arguments: Seq<String>, input: Option<MeasuredBatchInput<'_>>) -> bool {
    match input {
        Some(paths) => arguments.len() == 3 && paths.file@ == arguments[1]@ && paths.destination@ == arguments[2]@,
        None => arguments.len() != 3,
    }
}

pub open spec fn measured_enabled_rule(observed: Option<&str>, enabled: bool) -> bool {
    enabled == (observed matches Some(value) && value@ == "true"@)
}

pub open spec fn measured_deadline_rule(kind: MeasuredDeadline, seconds: u64) -> bool {
    seconds == match kind {
        MeasuredDeadline::Preview => 30u64,
        MeasuredDeadline::Capture => 90u64,
        MeasuredDeadline::Batch => 45u64,
        MeasuredDeadline::Index => 300u64,
    }
}

pub open spec fn measured_cutoff_rule(cutoff_ms: u64, now: u64, allowed: bool) -> bool {
    allowed == (now as int * 1000 <= u64::MAX as int && cutoff_ms as int <= now as int * 1000)
}

pub open spec fn measured_index_authority_rule(
    indexed: bool, indexed_grant: bool, legacy_manifest_grant: bool, plan: MeasuredIndexAuthority,
) -> bool {
    match plan {
        MeasuredIndexAuthority::RequireSchema => indexed && indexed_grant,
        MeasuredIndexAuthority::MissingGrant => indexed && !indexed_grant,
        MeasuredIndexAuthority::CheckLegacyGeneration => !indexed && legacy_manifest_grant,
        MeasuredIndexAuthority::Ready => !indexed && !legacy_manifest_grant,
    }
}

pub open spec fn measured_legacy_writer_rule(started: bool, allowed: bool) -> bool {
    allowed == !started
}

pub open spec fn measured_pending_schema_rule(pending: usize, ready: bool) -> bool {
    ready == (pending == 0)
}

pub open spec fn measured_observer_revision_rule(value: Option<i64>, revision: Option<u64>) -> bool {
    match revision {
        Some(revision) => value matches Some(original) && original > 0 && revision as int == original as int,
        None => !(value matches Some(original) && original > 0),
    }
}

pub open spec fn measured_binding_query_limit_rule(limit: i64) -> bool {
    limit == 17
}

pub open spec fn measured_binding_observation_rule(
    count: usize, sandbox: &str, expected: &str, verified: bool,
    first_owner: Option<&str>, current_owner: &str, allowed: bool,
) -> bool {
    allowed == (count < 16 && sandbox@ == expected@ && verified
        && match first_owner { Some(owner) => owner@ == current_owner@, None => true })
}

pub open spec fn measured_binding_set_rule(count: usize, ready: bool) -> bool {
    ready == (count > 0)
}

pub open spec fn measured_source_metric_rule(volume: bool, home: bool, selected: bool) -> bool {
    selected == (volume == home)
}

pub open spec fn measured_source_name_rule(volume: bool, pvc: &str, pod: Option<&str>, name: Option<&str>) -> bool {
    name == if volume { Some(pvc) } else { pod }
}

pub open spec fn measured_active_window_rule(window: MeasuredWindow, active: bool) -> bool {
    active == (window.from != window.to)
}

pub open spec fn measured_source_identity_rule(volume: bool, identity: MeasuredSourceIdentity<'_>, accepted: bool) -> bool {
    let pvc = identity.pvc matches Some(actual) && actual@ == identity.retained_pvc@;
    let pod = identity.pod matches Some(actual)
        && identity.retained_pod matches Some(retained) && actual@ == retained@;
    let container = identity.container matches Some(actual)
        && identity.retained_container matches Some(retained) && actual@ == retained@;
    accepted == ((volume && pvc) || (!volume && pod && container))
}

pub open spec fn measured_observation_budget_rule(existing: usize, next: usize, allowed: bool) -> bool {
    allowed == (existing as int + next as int <= 2048)
}

pub open spec fn measured_no_observations_rule(count: usize, empty: bool) -> bool {
    empty == (count == 0)
}


pub open spec fn measured_required_schema_rule(
    schema: MeasuredSchema, ready: bool, result: Result<(), &'static str>,
) -> bool {
    match result {
        Ok(()) => ready,
        Err(message) => !ready && match schema {
            MeasuredSchema::Capture => message@ == "measured custody requires its explicit schema migration"@,
            MeasuredSchema::Batch => message@ == "measured batch custody requires its explicit schema migration"@,
        },
    }
}

pub open spec fn measured_operator_authority_rule(isolated: bool, allowed: bool) -> bool {
    allowed == isolated
}

pub open spec fn measured_unique_output_rule(exists: bool, allowed: bool) -> bool {
    allowed == !exists
}
}
