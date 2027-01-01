verus! {

pub open spec fn context_source_owned_view(observed: Option<ContextSourceOwner>) -> bool {
    match observed {
        None => true,
        Some(owner) => owner.source && owner.binding == Some(true),
    }
}

pub open spec fn context_source_owner_rule(observed: Option<ContextSourceOwner>, owned: bool) -> bool {
    owned <==> context_source_owned_view(observed)
}

pub open spec fn context_binding_owner_rule(root: bool, backend: Option<bool>,
    access: Option<ContextSourceOwner>, provider: Option<ContextSourceOwner>, owned: bool) -> bool {
    owned <==> root && backend == Some(true)
        && context_source_owned_view(access) && context_source_owned_view(provider)
}

pub open spec fn managed_status_ready_rule(identity: bool, filesystem: bool, credential: bool, restoring: bool, ready: bool) -> bool {
    ready <==> identity && filesystem && credential && !restoring
}

pub open spec fn managed_receipt_gate_rule(sequence: u64, matches: Option<bool>, exact: bool) -> bool {
    exact <==> sequence > 0 && matches == Some(true)
}

pub open spec fn managed_receipt_identity_rule(sequence: u64, observed: Option<&str>, supplied: &str, exact: bool) -> bool {
    exact <==> sequence != 0 && observed is Some && observed->Some_0@ == supplied@
}

pub open spec fn managed_instruction_write_rule(path: bool, digest: Option<bool>, bytes: Option<bool>, exact: bool) -> bool {
    exact <==> path && digest == Some(true) && bytes == Some(true)
}

pub open spec fn guidance_bytes_allowed(bytes: Seq<u8>) -> bool {
    0 < bytes.len() <= 16 * 1024 && forall |i: int| 0 <= i < bytes.len() ==> bytes[i] != 0
}

pub open spec fn managed_guidance_bytes_rule(bytes: Seq<u8>, allowed: bool) -> bool {
    allowed <==> guidance_bytes_allowed(bytes)
}

pub open spec fn managed_guidance_history_rule(count: usize, rows: Seq<&[u8]>, allowed: bool) -> bool {
    allowed <==> rows.len() == count <= 8 && forall |i: int| 0 <= i < rows.len() ==> guidance_bytes_allowed(#[trigger] rows[i]@)
}

pub open spec fn managed_guidance_size_rule(guidance: usize, owner: usize, result: Option<usize>) -> bool {
    let total = guidance as int + owner as int + if owner == 0 { 0int } else { 2int };
    match result {
        Some(bytes) => total <= 32 * 1024 && bytes == total,
        None => total > 32 * 1024,
    }
}

pub open spec fn managed_prefix_equal(original: Seq<u8>, prefix: Seq<u8>) -> bool {
    prefix.len() <= original.len() && forall |i: int| 0 <= i < prefix.len() ==> prefix[i] == original[i]
}

pub open spec fn managed_prefix_offset_rule(original: Seq<u8>, prefix: Seq<u8>, offset: Option<usize>) -> bool {
    let matched = managed_prefix_equal(original, prefix);
    let whole = original.len() == prefix.len();
    let separated = original.len() >= prefix.len() + 2
        && original[prefix.len() as int] == b'\n' && original[prefix.len() as int + 1] == b'\n';
    match offset {
        Some(start) => matched && ((whole && start == prefix.len()) || (separated && start == prefix.len() + 2)),
        None => !matched || !whole && !separated,
    }
}

pub open spec fn managed_prefix_selection_rule(rows: Seq<Option<usize>>, best: Option<usize>) -> bool {
    match best {
        None => forall |i: int| 0 <= i < rows.len() ==> rows[i] is None,
        Some(index) => index < rows.len() && rows[index as int] is Some
            && forall |i: int| 0 <= i < rows.len() && rows[i] is Some ==>
                rows[i]->Some_0 < rows[index as int]->Some_0
                || rows[i]->Some_0 == rows[index as int]->Some_0 && i <= index,
    }
}

pub open spec fn managed_goal_receipt_rule(fields: Option<usize>, version: bool, reported: Option<&str>, expected: &str, absent: bool, exact: bool) -> bool {
    exact <==> fields == Some(3) && version && (reported matches Some(session) && session@ == expected@) && absent
}

pub open spec fn managed_goal_stable_rule(receipt: bool, status: Option<bool>, accepted: bool) -> bool {
    accepted <==> receipt && status == Some(true)
}

pub open spec fn context_tool_authority_rule(access: bool, provider: bool, installed: Option<ContextToolAuthority>, selected: Option<ContextToolAuthority>) -> bool {
    let access_ok = access && !provider && (installed is None || installed == Some(ContextToolAuthority::Access));
    let provider_ok = provider && !access && (installed is None || installed == Some(ContextToolAuthority::Provider));
    match selected {
        Some(ContextToolAuthority::Access) => access_ok,
        Some(ContextToolAuthority::Provider) => provider_ok,
        None => !access_ok && !provider_ok,
    }
}

pub open spec fn managed_unique_tool_rule(rows: Seq<bool>, selected: Option<usize>) -> bool {
    match selected {
        Some(index) => index < rows.len() && rows[index as int]
            && forall |i: int| 0 <= i < rows.len() && i != index ==> !rows[i],
        None => (forall |i: int| 0 <= i < rows.len() ==> !rows[i])
            || exists |i: int, j: int| 0 <= i < j < rows.len() && rows[i] && rows[j],
    }
}


pub open spec fn managed_goal_identity_bytes_rule(
    strict: bool, sandbox: usize, home: usize, result: Option<usize>,
) -> bool {
    let sum = sandbox as int + home as int;
    if !strict {
        result == Some(0)
    } else {
        match result {
            Some(bytes) => bytes == sum,
            None => sum > usize::MAX as int,
        }
    }
}

pub open spec fn managed_goal_decode_error_rule<E>(
    strict: bool, error: AdmittedError<E>, result: AdmittedError<E>,
) -> bool {
    let malformed = error matches AdmittedError::Refused(AdmissionRefusal::InvalidPlan { phase })
        && phase@ == "admitted source JSON"@;
    if strict && malformed {
        result matches AdmittedError::Unsupported(message)
            && message@ == "retained native goal state does not permit transport refresh"@
    } else {
        result == error
    }
}


pub open spec fn instruction_reply_route_rule(
    expected: WireOperation, observed: InstructionReplyObservation, result: InstructionReplyRoute,
) -> bool {
    match observed {
        InstructionReplyObservation::Failure(operation) =>
            if operation == expected { result is Failure } else { result is Unexpected },
        InstructionReplyObservation::Frame(operation) =>
            if operation == Some(expected) { result is Continue } else { result is Unexpected },
    }
}

pub open spec fn instruction_decode_capacity_rule(encoded: usize, result: usize) -> bool {
    let bytes = encoded as int;
    let partial = if bytes % 4 == 0 { 0int } else { 1int };
    result as int == (bytes / 4 + partial) * 3
}


pub open spec fn context_transport_selection_rule<T>(
    explicit: Option<T>, installed: Option<T>, selected: Option<T>,
) -> bool {
    match explicit {
        Some(value) => selected == Some(value),
        None => selected == installed,
    }
}

pub open spec fn context_tool_refusal_rule(
    observed: Option<&AdapterError>, refusal: Option<&'static str>,
) -> bool {
    match observed {
        Some(AdapterError::Rejected(_)) =>
            refusal == Some("retained tool transport authority refused maintenance"),
        _ => refusal is None,
    }
}

}
