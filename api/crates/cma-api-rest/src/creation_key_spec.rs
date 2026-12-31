verus! {

pub open spec fn decimal_day_value(day: Seq<u8>) -> int
    decreases day.len(),
{
    if day.len() == 0 {
        0
    } else {
        10 * decimal_day_value(day.drop_last()) + (day.last() as int - b'0')
    }
}

pub open spec fn canonical_day_text(day: Seq<u8>) -> bool {
    &&& 1 <= day.len() <= 10
    &&& (day.len() > 1 ==> day[0] != b'0')
    &&& (forall|i: int| 0 <= i < day.len() ==> b'0' <= #[trigger] day[i] <= b'9')
    &&& decimal_day_value(day) <= u32::MAX
}

pub open spec fn canonical_day_rule(day: Seq<u8>, result: Option<u32>) -> bool {
    &&& (result.is_some() <==> canonical_day_text(day))
    &&& (result.is_some() ==> result.unwrap() as int == decimal_day_value(day))
}

spec fn day_places(places: nat) -> int
    decreases places,
{
    if places == 0 {
        1
    } else {
        10 * day_places((places - 1) as nat)
    }
}

pub open spec fn covered_creation_key_bytes(key: Seq<u8>) -> bool {
    let day_end = key.len() as int - 98;
    let epoch = key.subrange(5, 37);
    let day = key.subrange(38, day_end);
    let nonce = key.subrange(day_end + 1, day_end + 33);
    let binding = key.subrange(day_end + 34, key.len() as int);
    137 <= key.len() <= 146
        && key.take(5) == seq![b'c', b'm', b'a', b'1', b'.']
        && key[37] == b'.' && key[day_end] == b'.' && key[day_end + 33] == b'.'
        && crate::lower_hex_rule(epoch, 32, true)
        && canonical_day_text(day)
        && crate::lower_hex_rule(nonce, 32, true)
        && crate::lower_hex_rule(binding, 64, true)
}

pub open spec fn is_covered_creation_key_rule(key: &str, result: bool) -> bool {
    let bytes = vstd::utf8::encode_utf8(key@);
    &&& (result ==> covered_creation_key_bytes(bytes))
    &&& (covered_creation_key_bytes(bytes) ==> result)
}

pub open spec fn creation_key_rule(
    key: Seq<u8>, result: Option<CreationKeyFields>,
) -> bool {
    let day_end = key.len() as int - 98;
    let epoch = key.subrange(5, 37);
    let day = key.subrange(38, day_end);
    let nonce = key.subrange(day_end + 1, day_end + 33);
    let binding = key.subrange(day_end + 34, key.len() as int);
    &&& (result.is_some() <==> covered_creation_key_bytes(key))
    &&& (result.is_some() ==> {
        let fields = result.unwrap();
        fields.epoch@ == epoch && fields.day@ == day && fields.nonce@ == nonce
            && fields.binding@ == binding && fields.day_number as int == decimal_day_value(day)
    })
}


pub open spec fn lookup_operation_rule<Owner, Operation, Algorithm>(
    facts: LookupFacts, owner: &Owner, algorithm: Algorithm, sandbox: Operation, bootstrap: Operation,
    result: Result<IdentityFields<Owner, Operation, Algorithm>, IdentityError>,
) -> bool {
    let sandbox_lookup = facts.path@ == "/api/v1/sandboxes"@ && facts.operation_id.is_none();
    let bootstrap_lookup = facts.path@ == "/api/v1/agents"@ && facts.claim_id.is_none();
    let key = vstd::utf8::encode_utf8(facts.key@);
    let visible_key = 1 <= key.len() <= 255
        && (forall|i: int| 0 <= i < key.len() ==> 0x21 <= #[trigger] key[i] <= 0x7e);
    let valid =
        (sandbox_lookup || bootstrap_lookup)
        && facts.version == 1
        && facts.method@ == "POST"@
        && crate::lower_hex_rule(facts.deployment@, 64, true)
        && crate::lower_hex_rule(facts.wire_digest@, 64, true)
        && visible_key
        && (facts.claim_id.is_some() ==> crate::lower_hex_rule(facts.claim_id.unwrap()@, 32, true))
        && (facts.operation_id.is_some() ==> crate::lower_hex_rule(facts.operation_id.unwrap()@, 32, true));
    let same_deployment = facts.deployment@ == facts.expected_deployment@;
    &&& ((result is Ok) <==> valid && same_deployment)
    &&& ((result == Err(IdentityError::Invalid)) <==> !valid)
    &&& ((result == Err(IdentityError::Mismatch)) <==> valid && !same_deployment)
    &&& (result is Ok ==> {
        let identity = result->Ok_0;
        identity.owner == owner && identity.deployment == facts.deployment
            && identity.key == facts.key && identity.algorithm == algorithm
            && identity.wire_digest == facts.wire_digest
    })
    &&& ((result is Ok) && sandbox_lookup ==> result->Ok_0.operation == sandbox)
    &&& ((result is Ok) && bootstrap_lookup ==> result->Ok_0.operation == bootstrap)
}

}

verus! {

pub open spec fn creation_period_rule(
    covered: Option<CoveredKey>,
    nyxid_wire: bool,
    expected: &str,
    result: Result<Option<KeyPeriod>, IdentityError>,
) -> bool {
    let matched = covered.is_some() && nyxid_wire && covered.unwrap().binding@ == expected@;
    &&& ((result == Ok(None)) <==> covered.is_none())
    &&& ((result == Err(IdentityError::Mismatch)) <==> covered.is_some() && !matched)
    &&& (matched ==> result is Ok && result->Ok_0.is_some()
        && result->Ok_0.unwrap().epoch@ == covered.unwrap().epoch@
        && result->Ok_0.unwrap().day as int == covered.unwrap().day_number as int)
}

pub open spec fn bootstrap_proof_action_rule(
    period: Result<Option<KeyPeriod>, IdentityError>, result: BootstrapProofAction,
) -> bool {
    &&& (period is Ok ==> result == BootstrapProofAction::Continue)
    &&& (period == Err(IdentityError::Mismatch) ==> result == BootstrapProofAction::CheckAdmittedPayload)
    &&& (period == Err(IdentityError::Invalid) ==> result == BootstrapProofAction::RejectInvalid)
}

pub open spec fn bootstrap_proof_status_rule(admitted_mismatch: bool, result: u16) -> bool {
    result == if admitted_mismatch { 422u16 } else { 409u16 }
}

pub open spec fn creation_identity_http_status_rule(error: IdentityError, status: u16) -> bool {
    &&& (error is Invalid ==> status == 400)
    &&& (error is Mismatch ==> status == 409)
}

pub open spec fn creation_problem_metadata_rule(status: u16, metadata: (&str, &str)) -> bool {
    let (code, detail) = metadata;
    &&& (status == 400 ==> code@ == "invalid_creation_identity"@
        && detail@ == "The creation identity is invalid."@)
    &&& (status == 401 ==> code@ == "not_authenticated"@
        && detail@ == "A verified owner identity is required."@)
    &&& (status == 403 ==> code@ == "permission_denied"@
        && detail@ == "This caller cannot inspect creation evidence."@)
    &&& (status == 409 ==> code@ == "creation_identity_conflict"@
        && detail@ == "This creation identity cannot be used."@)
    &&& (status == 422 ==> code@ == "idempotency_key_reused"@
        && detail@ == "The idempotency key was already used for a different creation request."@)
    &&& (status != 400 && status != 401 && status != 403 && status != 409 && status != 422
        ==> code@ == "creation_outcome_unavailable"@
        && detail@ == "Creation evidence is temporarily unavailable."@)
}

pub open spec fn creation_lookup_intake_rule<A, Q, E>(
    authority: Option<A>, decoded: Result<Q, E>,
    result: Result<(A, Q), CreationLookupRefusal>,
) -> bool {
    &&& (authority.is_none() ==> result == Err(CreationLookupRefusal::Unauthenticated))
    &&& (authority.is_some() && decoded is Err ==> result == Err(CreationLookupRefusal::Malformed))
    &&& (authority.is_some() && decoded is Ok ==> result == Ok((authority.unwrap(), decoded->Ok_0)))
}

pub open spec fn creation_lookup_body_rule(body: Seq<u8>, result: bool) -> bool {
    &&& (result ==> body.len() <= 2048)
    &&& (body.len() <= 2048 ==> result)
}

pub open spec fn creation_lookup_deadline_rule<T, E, X>(
    timed: Result<Result<T, E>, X>, unavailable: E, result: Result<T, E>,
) -> bool {
    &&& (timed is Ok ==> result == timed->Ok_0)
    &&& (timed is Err ==> result == Err(unavailable))
}

pub open spec fn creation_submission_inputs_rule<B, K, D>(
    backend: Option<B>, key: Option<K>, digest: Option<D>, result: Result<Option<(B, K, D)>, ()>,
) -> bool {
    let enabled = backend.is_some() && key.is_some();
    &&& ((result == Ok(None)) <==> !enabled)
    &&& ((result == Err(())) <==> enabled && digest.is_none())
    &&& (enabled && digest.is_some() ==> result == Ok(Some((backend.unwrap(), key.unwrap(), digest.unwrap()))))
}

pub open spec fn creation_submission_receipt_rule<F>(
    operation_path: &str, receipt: CreationBegin<F>, result: CreationSubmissionReceipt<F>,
) -> bool {
    &&& (match receipt {
        CreationBegin::Acquired(fence) => result == CreationSubmissionReceipt::Acquired(fence),
        _ => true,
    })
    &&& (match receipt {
        CreationBegin::Existing { operation_id: Some(id), .. } =>
            operation_path@ == "/api/v1/agents"@ ==> result == CreationSubmissionReceipt::LinkedAgent(id),
        _ => true,
    })
    &&& (match receipt {
        CreationBegin::Existing { cached_response: Some(bytes), .. } =>
            operation_path@ == "/api/v1/sandboxes"@ ==> result == CreationSubmissionReceipt::CachedSandbox(bytes),
        _ => true,
    })
    &&& (if let CreationBegin::Existing { operation_id, cached_response } = receipt {
        if operation_path@ == "/api/v1/agents"@ {
            operation_id.is_none() ==> result is Conflict
        } else if operation_path@ == "/api/v1/sandboxes"@ {
            cached_response.is_none() ==> result is Conflict
        } else {
            result is Conflict
        }
    } else {
        (receipt is Closed) ==> result is Conflict
    })
}

pub open spec fn creation_lower_hex_rule(value: &str, length: usize, result: bool) -> bool {
    let bytes = vstd::utf8::encode_utf8(value@);
    &&& (result ==> bytes.len() == length)
    &&& (result ==> forall|i: int| 0 <= i < bytes.len() ==>
        b'0' <= #[trigger] bytes[i] <= b'9' || b'a' <= bytes[i] <= b'f')
    &&& (bytes.len() == length
        && (forall|i: int| 0 <= i < bytes.len() ==>
            b'0' <= #[trigger] bytes[i] <= b'9' || b'a' <= bytes[i] <= b'f')
        ==> result)
}

pub open spec fn creation_identity_fields_rule(
    owner: &str, deployment: &str, path: &str, key: &str, algorithm: &str,
    wire_digest: &str, fields: Seq<&str>,
) -> bool {
    &&& fields.len() == 8
    &&& fields[0]@ == "cma-creation-identity-v1"@
    &&& fields[1] == owner
    &&& fields[2] == deployment
    &&& fields[3]@ == "POST"@
    &&& fields[4] == path
    &&& fields[5] == key
    &&& fields[6] == algorithm
    &&& fields[7] == wire_digest
}

pub open spec fn creation_submission_fields_rule<F>(
    deployment: String, digest: String, fence: Option<F>, operation_id: Option<String>,
    result: CreationSubmission<F>,
) -> bool {
    &&& result.deployment == deployment
    &&& result.wire_digest == digest
    &&& result.fence == fence
    &&& result.replay_operation_id == operation_id
}

}
