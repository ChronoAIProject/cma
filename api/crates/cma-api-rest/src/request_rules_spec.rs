verus! {

pub open spec fn page_limit_rule<T>(requested: Option<T>, default: T, result: T) -> bool {
    (requested.is_none() ==> result == default)
        && (requested.is_some() ==> result == requested.unwrap())
}

pub open spec fn revalidation_rule(malformed: bool, matched: bool, result: bool) -> bool {
    (result <==> matched && !malformed)
}

pub open spec fn covered_key_rule(
    covered: bool,
    post: bool,
    collection: bool,
    query_present: bool,
    backend_present: bool,
    result: bool,
) -> bool {
    (!result <==> covered && (!backend_present || query_present || !collection || !post))
}

pub open spec fn operator_key_rule(bytes: Seq<u8>, result: bool) -> bool {
    (result <==> 1 <= bytes.len() <= 128
        && forall|index: int| 0 <= index < bytes.len() ==> 33 <= #[trigger] bytes[index] <= 126)
}

}

verus! {

pub open spec fn key_problem_rule(
    problem: IdempotencyProblem,
    result: (u16, &'static str, &'static str, &'static str),
) -> bool {
    let (status, slug, code, detail) = result;
    &&& ((status == 400) <==> (problem is Missing || problem is Invalid))
    &&& ((status == 409) <==> (problem is Pending || problem is RecoveryRequired))
    &&& ((status == 422) <==> (problem is Reused))
    &&& (problem is Missing ==> slug == "missing-idempotency-key"
        && code == "missing_idempotency_key"
        && detail == "This operation requires an Idempotency-Key header.")
    &&& (problem is Invalid ==> slug == "invalid-idempotency-key"
        && code == "invalid_idempotency_key"
        && detail == "Idempotency-Key must contain between 1 and 255 visible ASCII bytes.")
    &&& (problem is Pending ==> slug == "idempotency-in-flight"
        && code == "idempotency_in_flight"
        && detail == "An operation with this Idempotency-Key is still in progress. Retry shortly.")
    &&& (problem is RecoveryRequired ==> slug == "idempotency-recovery-required"
        && code == "idempotency_recovery_required"
        && detail == "The previous execution ended without a replay receipt. This Idempotency-Key remains fenced unless the original execution records its exact result; manual review of durable state is required.")
    &&& (problem is Reused ==> slug == "idempotency-key-reused"
        && code == "idempotency_key_reused"
        && detail == "This Idempotency-Key already names a different request.")
}

pub open spec fn idempotency_fields_rule(
    first: Option<&[u8]>,
    repeated: bool,
    result: Result<Option<&[u8]>, IdempotencyProblem>,
) -> bool {
    &&& ((result is Err) <==> first.is_some() && repeated)
    &&& (result is Err ==> result->Err_0 is Invalid)
    &&& (result is Ok ==> result->Ok_0 == first)
}

pub open spec fn required_key_rule<T>(key: Option<T>, result: Result<T, IdempotencyProblem>) -> bool {
    &&& ((result is Ok) <==> key.is_some())
    &&& (result is Ok ==> result->Ok_0 == key.unwrap())
    &&& (result is Err ==> result->Err_0 is Missing)
}


pub open spec fn live_audience_rule(thought: bool, personal_owner: bool, result: bool) -> bool {
    (!result <==> thought && !personal_owner)
}

pub open spec fn desktop_origin_rule(count: usize, allowed_origin: bool, has_cookie: bool, result: bool) -> bool {
    (result <==> (count == 0 && !has_cookie) || (count == 1 && allowed_origin))
}

pub open spec fn profile_reader_rule(manages_profiles: bool, uses_sandboxes: bool, result: bool) -> bool {
    (!result <==> !manages_profiles && !uses_sandboxes)
}

pub open spec fn profile_visibility_rule(
    is_owner: bool, uses_sandboxes: bool, public: bool, retired: bool, result: bool,
) -> bool {
    (!result <==> !is_owner && (!uses_sandboxes || !public || retired))
}


pub open spec fn owner_session_rule<T>(other_auth: bool, authority: Option<T>, result: Option<T>) -> bool {
    &&& (result.is_some() <==> authority.is_some() && !other_auth)
    &&& (result.is_some() ==> result == authority)
}

pub open spec fn guild_share_person_rule(
    has_caller: bool,
    other_auth: bool,
    session_matches: bool,
    signed_person_matches: bool,
    result: bool,
) -> bool {
    (!result <==> has_caller && (other_auth || (!session_matches && !signed_person_matches)))
}


pub open spec fn lowercase_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn lower_hex_rule(bytes: Seq<u8>, length: usize, result: bool) -> bool {
    (result <==> bytes.len() == length
        && forall|i: int| 0 <= i < bytes.len() ==> lowercase_hex_byte(#[trigger] bytes[i]))
}

pub open spec fn body_read_rule(is_json: bool, has_key: bool, result: bool) -> bool {
    (!result <==> !is_json && !has_key)
}

pub open spec fn embed_identifier_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 95 || byte == 45
}

pub open spec fn embed_identifier_rule(bytes: Seq<u8>, result: bool) -> bool {
    (result <==> 1 <= bytes.len() <= 128
        && forall|i: int| 0 <= i < bytes.len() ==> embed_identifier_byte(#[trigger] bytes[i]))
}

}
