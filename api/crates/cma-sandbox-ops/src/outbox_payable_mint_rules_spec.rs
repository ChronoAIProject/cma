verus! {

pub open spec fn payable_request_rule<'a>(
    request: PayableRequest<'a>, result: Option<MintCoordinates<&'a str>>,
) -> bool {
    match result {
        Some(actual) => request == PayableRequest::Mint(actual),
        None => request is Key,
    }
}

pub open spec fn payable_kind_rule(kind: CompensationDebtKind, allowed: bool) -> bool {
    allowed <==> kind is CredentialRevoke
}

pub open spec fn payable_scope_field_rule(stored: &str, expected: &str, matches: bool) -> bool {
    matches <==> stored@ == expected@
}

pub open spec fn payable_same_resource(a: ReferenceResource<'_>, b: ReferenceResource<'_>) -> bool {
    match (a, b) {
        (ReferenceResource::Sandbox(required), ReferenceResource::Sandbox(actual))
        | (ReferenceResource::Workspace(required), ReferenceResource::Workspace(actual))
        | (ReferenceResource::Agent(required), ReferenceResource::Agent(actual)) => required@ == actual@,
        _ => false,
    }
}

pub open spec fn qualified_payable_reference(
    stored: Option<ReferenceOrigin<'_>>, retirement: ReferenceOrigin<'_>,
) -> bool {
    match stored {
        None => true,
        Some(stored) => !payable_same_resource(stored.resource, retirement.resource)
            || stored.op_fence < retirement.op_fence
            || (stored.op_fence == retirement.op_fence && stored.op_id@ == retirement.op_id@),
    }
}

pub open spec fn payable_reference_origin_rule(
    stored: Option<ReferenceOrigin<'_>>, retirement: ReferenceOrigin<'_>, matches: bool,
) -> bool {
    matches <==> qualified_payable_reference(stored, retirement)
}

pub open spec fn payable_phase_rule(status: OutboxStatus, phase: PayablePhase) -> bool {
    match phase {
        PayablePhase::Pending => status is Pending,
        PayablePhase::Settled => status is Settled,
        PayablePhase::Refused => status is GuardPending || status is DeadLetter,
    }
}

pub open spec fn payable_exact_coordinates(
    stored: MintCoordinates<String>, requested: MintCoordinates<&str>,
) -> bool {
    &&& stored.operation@ == requested.operation@
    &&& stored.provider@ == requested.provider@
    &&& stored.digest@ == requested.digest@
}

pub open spec fn payable_target_matches(
    stored: Option<MintCoordinates<String>>, requested: MintCoordinates<&str>,
) -> bool {
    match stored {
        Some(stored) => payable_exact_coordinates(stored, requested),
        None => false,
    }
}

pub open spec fn payable_target_roster(payload: PayablePayload) -> Seq<Option<MintCoordinates<String>>> {
    match payload {
        PayablePayload::Targets(targets) => targets@,
        PayablePayload::Historical { mint, .. } => seq![mint],
        PayablePayload::Other => Seq::empty(),
    }
}

pub open spec fn payable_roster_allowed(payload: PayablePayload) -> bool {
    match payload {
        PayablePayload::Targets(_) => true,
        PayablePayload::Historical { keys, unobserved, .. } => keys == 0 && !unobserved,
        PayablePayload::Other => false,
    }
}

pub open spec fn qualified_payable_payload(
    payload: PayablePayload, requested: &MintCoordinates<&str>,
) -> bool {
    let targets = payable_target_roster(payload);
    payable_roster_allowed(payload) && (exists|i: int| 0 <= i < targets.len()
        && payable_target_matches(#[trigger] targets[i], *requested))
}

pub open spec fn payable_payload_rule(
    payload: PayablePayload, requested: &MintCoordinates<&str>, payable: bool,
) -> bool {
    payable <==> qualified_payable_payload(payload, requested)
}

}
