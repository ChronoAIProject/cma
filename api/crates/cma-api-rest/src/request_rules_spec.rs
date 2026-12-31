verus! {

pub open spec fn sandbox_renewal_event_rule<T>(event: Result<T, u64>, view: (Result<T, u64>, bool)) -> bool {
    view.0 == event
        && (view.1 == event.is_err())
}

pub open spec fn sandbox_renewal_expiry_rule<T>(needs_approval: bool, expiry: Option<T>, view: Option<T>) -> bool {
    (!needs_approval ==> view.is_none()) && (needs_approval ==> view == expiry)
}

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

pub open spec fn ticket_resource_rule(
    expires_after_now: bool, stored: &str, requested: &str, result: bool,
) -> bool {
    (result <==> expires_after_now && stored@ == requested@)
}


pub open spec fn ticket_payload_rule<S, A, C>(
    expires_after_now: bool, stored: Seq<char>, requested: Seq<char>,
    subject: S, authorization: A, claim: C, result: Option<(S, A, C)>,
) -> bool {
    &&& (result.is_some() <==> expires_after_now && stored == requested)
    &&& (result.is_some() ==> result == Some((subject, authorization, claim)))
}

pub open spec fn ticket_remaining_live_rule(remaining_ns: Option<u128>, live: bool) -> bool {
    live <==> remaining_ns.is_some() && remaining_ns.unwrap() > 0
}

pub open spec fn taken_attachment_ticket_rule<S, A, C, E>(
    taken: &Result<Option<TakenAttachmentTicket<S, A, C>>, E>,
    requested: &str,
    result: &Result<Option<(S, A, C)>, E>,
) -> bool {
    match result {
        Err(error) => match taken { Err(original) => *error == *original, _ => false },
        Ok(None) => match taken {
            Ok(None) => true,
            Ok(Some(ticket)) => ticket.resource@ != requested@
                || ticket.remaining_ns.is_none() || ticket.remaining_ns.unwrap() == 0,
            Err(_) => false,
        },
        Ok(Some(payload)) => match taken {
            Ok(Some(ticket)) => ticket.resource@ == requested@
                && ticket.remaining_ns.is_some() && ticket.remaining_ns.unwrap() > 0
                && *payload == ticket.payload,
            _ => false,
        },
    }
}

pub open spec fn entry_intent_rule(deliberate: bool, always_review: bool, result: bool) -> bool {
    (!result <==> !deliberate || always_review)
}

pub open spec fn entry_age_rule(now: u64, timestamp: u64, result: bool) -> bool {
    (result <==> 0 <= (now as int) - timestamp <= 600)
}

pub open spec fn entry_cookie_rule(https: bool, has_value: bool, result: (&str, &str, u64)) -> bool {
    &&& (https ==> result.0 == "__Host-" && result.1 == "; Secure")
    &&& (!https ==> result.0 == "" && result.1 == "")
    &&& (has_value ==> result.2 == 600)
    &&& (!has_value ==> result.2 == 0)
}

pub open spec fn transcript_continuation_rule(
    requested_agent: &str,
    cursor_agent: Option<&str>,
    bounds: (Option<u64>, Option<u64>, Option<u64>),
    limit: Option<u16>,
    result: bool,
) -> bool {
    let (turn, after, through) = bounds;
    let initial = turn.is_none() && after.is_none() && through.is_none() && cursor_agent.is_none();
    let resume = cursor_agent.is_some() && cursor_agent.unwrap()@ == requested_agent@
        && turn.is_some() && after.is_some() && through.is_some() && limit.is_some();
    (result <==> initial || resume)
}

pub open spec fn worker_lookup_rule<E, T>(
    lookup: Result<Result<bool, E>, T>, result: Option<bool>,
) -> bool {
    &&& ((result is Some) <==> (lookup is Ok) && (lookup->Ok_0 is Ok))
    &&& (result is Some ==> result->Some_0 == lookup->Ok_0->Ok_0)
}

pub open spec fn launch_subject_rule(
    subject: &str, authenticated: &str, canonical: bool, result: Result<(), ExpectedSubjectError>,
) -> bool {
    let valid = canonical && subject@.len() > 0;
    &&& ((result is Ok) <==> valid && subject@ == authenticated@)
    &&& ((result == Err(ExpectedSubjectError::Invalid)) <==> !valid)
    &&& ((result == Err(ExpectedSubjectError::Mismatch)) <==> valid && subject@ != authenticated@)
}

pub open spec fn creation_binding_rule(nyxid_wire: bool, binding: &str, expected: &str, result: bool) -> bool {
    (!result <==> !nyxid_wire || binding@ != expected@)
}


pub open spec fn request_id_byte(index: int, byte: u8) -> bool {
    let separators = set![8int, 13int, 18int, 23int];
    (byte == b'-' && separators.contains(index))
        || (lowercase_hex_byte(byte) && !separators.contains(index))
}

pub open spec fn canonical_request_id_rule(bytes: Seq<u8>, result: bool) -> bool {
    (result <==> bytes.len() == 36
        && forall|i: int| 0 <= i < 36 ==> request_id_byte(i, #[trigger] bytes[i]))
}


pub open spec fn worker_input_rule(
    service: bool, digest: Option<&[u8]>, result: Result<&[u8], WorkerRequestError>,
) -> bool {
    let lexical_digest = digest.is_some() && lower_hex_rule(digest.unwrap()@, 64, true);
    &&& ((result is Ok) <==> service && lexical_digest)
    &&& ((result == Err(WorkerRequestError::AuthenticationRequired)) <==> !service)
    &&& ((result == Err(WorkerRequestError::InvalidDigest)) <==> service && !lexical_digest)
    &&& (result is Ok ==> result->Ok_0@ == digest.unwrap()@)
}


pub open spec fn subject_header_rule(field: Seq<u8>, repeated: bool, result: Option<&[u8]>) -> bool {
    &&& (result.is_some() <==> !repeated && 3 <= field.len() <= 4096 && field[0] == b'v' && field[1] == b'1' && field[2] == b'.')
    &&& (result.is_some() ==> result.unwrap()@ == field.subrange(3, field.len() as int))
}


pub open spec fn profile_page_rule(requested: Option<u16>, empty_admin_cursor: bool, result: Option<u16>) -> bool {
    let valid = !empty_admin_cursor && (requested.is_none() || 1 <= requested.unwrap() <= 200);
    &&& (result.is_some() <==> valid)
    &&& (valid && requested.is_some() ==> result == requested)
    &&& (valid && requested.is_none() ==> result == Some(100u16))
}

pub open spec fn public_trigger_rule(id: Seq<u8>, result: bool) -> bool {
    (result <==> embed_identifier_rule(id, true) && id.len() >= 4
        && id[0] == b'p' && id[1] == b'u' && id[2] == b'b' && id[3] == b'_')
}

pub open spec fn entry_ids_rule(public_id: Seq<u8>, placement_id: Seq<u8>, result: bool) -> bool {
    (result <==> embed_identifier_rule(public_id, true) && embed_identifier_rule(placement_id, true)
        && public_id.len() >= 4 && placement_id.len() >= 4
        && public_id[0] == b'p' && public_id[1] == b'u' && public_id[2] == b'b' && public_id[3] == b'_'
        && placement_id[0] == b'p' && placement_id[1] == b'l' && placement_id[2] == b'c' && placement_id[3] == b'_')
}


pub open spec fn request_whitespace(byte: u8) -> bool {
    byte == 32 || byte == 9 || byte == 10 || byte == 12 || byte == 13
}

pub open spec fn padded_id(bytes: Seq<u8>, start: int, end: int) -> bool {
    &&& 0 <= start <= end <= bytes.len()
    &&& canonical_request_id_rule(bytes.subrange(start, end), true)
    &&& forall|i: int| 0 <= i < start || end <= i < bytes.len() ==> request_whitespace(#[trigger] bytes[i])
}

proof fn exact_id_range(bytes: Seq<u8>, start: int, end: int)
    requires
        0 <= start <= end <= bytes.len(),
        start == bytes.len() || !request_whitespace(bytes[start]),
        end == start || !request_whitespace(bytes[end - 1]),
        forall|i: int| 0 <= i < start || end <= i < bytes.len() ==> request_whitespace(#[trigger] bytes[i]),
    ensures
        forall|a: int, b: int| #[trigger] padded_id(bytes, a, b) ==> a == start && b == end,
{
    assert forall|a: int, b: int| #[trigger] padded_id(bytes, a, b)
        implies a == start && b == end by {
        let id = bytes.subrange(a, b);
        assert(request_id_byte(0, id[0]));
        assert(request_id_byte(35, id[35]));
        assert(!request_whitespace(bytes[a]));
        assert(!request_whitespace(bytes[b - 1]));
        assert(start <= a && b <= end);
        assert(a == start && b == end);
    }
}

pub open spec fn normalized_id_rule(bytes: Seq<u8>, result: Option<&[u8]>) -> bool {
    let accepted = exists|start: int, end: int| #[trigger] padded_id(bytes, start, end);
    &&& (result.is_some() <==> accepted)
    &&& (result.is_some() ==> exists|start: int, end: int| {
        &&& 0 <= start <= end <= bytes.len()
        &&& result.unwrap()@ == bytes.subrange(start, end)
        &&& canonical_request_id_rule(result.unwrap()@, true)
        &&& forall|i: int| 0 <= i < start || end <= i < bytes.len() ==> request_whitespace(#[trigger] bytes[i])
    })
}

}

verus! {

pub open spec fn capacity_split_rule(limit: usize, reserved: usize, result: Option<(usize, usize)>) -> bool {
    &&& (result.is_some() <==> reserved <= limit)
    &&& (result.is_some() ==> {
        let slots = result.unwrap();
        slots.1 == reserved && slots.0 + slots.1 == limit
    })
}

pub open spec fn unpooled_reserve_rule(request: usize, unpooled: usize, result: Option<usize>) -> bool {
    &&& (result.is_some() <==> unpooled > request)
    &&& (result.is_some() ==> result.unwrap() == unpooled)
}

}

verus! {

pub open spec fn desktop_header_rule(
    count: usize, origin: Option<&str>, allowed: Seq<String>, has_cookie: bool, result: bool,
) -> bool {
    let permitted = origin.is_some() && exists|i: int| 0 <= i < allowed.len()
        && (#[trigger] allowed[i])@ == origin.unwrap()@;
    (result <==> (count == 0 && !has_cookie) || (count == 1 && permitted))
}

pub open spec fn account_read_evidence_rule<T>(
    binding: bool, owner: Option<T>, key: Option<T>, result: Option<T>,
) -> bool {
    &&& (result.is_some() <==> !binding && (owner.is_some() || key.is_some()))
    &&& (result.is_some() && owner.is_some() ==> result == owner)
    &&& (result.is_some() && owner.is_none() ==> result == key)
}

pub open spec fn account_read_subject_rule(caller: &str, reader: Option<&str>, result: bool) -> bool {
    (result <==> reader.is_some() && reader.unwrap()@ == caller@)
}

pub open spec fn guild_management_rule(
    caller: Option<&str>, binding: bool, session: Option<&str>, signed_person: Option<&str>,
    key_id_present: bool, digest_present: bool, result: bool,
) -> bool {
    let session_matches = session.is_some() && session.unwrap()@ == caller.unwrap()@;
    let signed_matches = signed_person.is_some() && signed_person.unwrap()@ == caller.unwrap()@;
    let has_key_proof = key_id_present && digest_present;
    (result <==> caller.is_none() || !binding && (session_matches || signed_matches || has_key_proof))
}

pub open spec fn subscription_caller_rule(
    configured: &str, requested: &str, person: bool, key_id: Option<&str>, digest: Option<&str>,
    result: SubscriptionCallerPlan,
) -> bool {
    let must_check_key = configured@ == requested@ && !person;
    let complete = key_id.is_some() && digest.is_some()
        && key_id.unwrap()@.len() != 0 && digest.unwrap()@.len() != 0;
    &&& ((result is Allow) <==> !must_check_key)
    &&& ((result is Refuse) <==> must_check_key && !complete)
    &&& (must_check_key && complete ==> result == SubscriptionCallerPlan::CheckOutside(key_id.unwrap(), digest.unwrap()))
}

pub open spec fn subscription_attribution_rule<T>(
    subscription: bool, success: bool, attribution: T, result: Option<T>,
) -> bool {
    &&& (result.is_some() <==> subscription && success)
    &&& (result.is_some() ==> result.unwrap() == attribution)
}

pub open spec fn management_audit_rule<T>(
    safe: bool, success: bool, agent_key: bool, signed: bool, key_id: Option<T>,
    result: Option<(&'static str, Option<T>)>,
) -> bool {
    &&& (result.is_some() <==> !safe && success)
    &&& (result.is_some() && agent_key ==> result.unwrap() == ("agent_key", key_id))
    &&& (result.is_some() && !agent_key && signed ==> result.unwrap() == ("signed_person", None))
    &&& (result.is_some() && !agent_key && !signed ==> result.unwrap() == ("owner", None))
}

pub open spec fn guild_subject_rule(
    caller: Option<&str>, other_auth: bool, session: Option<&str>, signed_person: Option<&str>, result: bool,
) -> bool {
    let session_ok = session.is_some() && session.unwrap()@ == caller.unwrap()@;
    let person_ok = signed_person.is_some() && signed_person.unwrap()@ == caller.unwrap()@;
    (result <==> caller.is_none() || (!other_auth && (session_ok || person_ok)))
}

pub open spec fn revision_reader_rule(
    owner: Seq<char>, reader: Seq<char>, uses_sandboxes: bool, public: bool, retired: bool, result: bool,
) -> bool {
    (result <==> owner == reader || (uses_sandboxes && public && !retired))
}

}

verus! {

pub open spec fn selected_path_rule<T>(path: Seq<char>, operations: Seq<(&str, T)>, result: bool) -> bool {
    (result <==> exists|i: int| 0 <= i < operations.len() && (#[trigger] operations[i]).0@ == path)
}

pub open spec fn named_method(name: Seq<char>, methods: Seq<&str>) -> bool {
    exists|i: int| 0 <= i < methods.len() && (#[trigger] methods[i])@ == name
}

pub open spec fn path_item_rule(key: Seq<char>, verbs: Seq<&str>, selected: Seq<&str>, result: bool) -> bool {
    (!result <==> named_method(key, verbs) && !named_method(key, selected))
}

}

verus! {

pub open spec fn worker_answer_rule<E, T>(lookup: Result<Result<bool, E>, T>, result: WorkerAnswer) -> bool {
    &&& ((result is KnownWorker) <==> lookup == Ok(Ok(true)))
    &&& ((result is Unknown) <==> lookup == Ok(Ok(false)))
    &&& (!(lookup == Ok(Ok(true)) || lookup == Ok(Ok(false))) ==> result == WorkerAnswer::Refused {
        status: 503,
        code: "worker_classifier_unavailable",
        detail: "Worker credential classification is temporarily unavailable.",
    })
}

pub open spec fn worker_refusal_rule(error: WorkerRequestError, result: (u16, &str, &str)) -> bool {
    &&& ((error is AuthenticationRequired) ==> result == (
        401u16, "worker_classifier_auth_required", "Gateway machine service authentication is required.",
    ))
    &&& ((error is InvalidDigest) ==> result == (
        400u16, "worker_classifier_invalid_digest", "Supply exactly one lowercase 64-character SHA-256 digest.",
    ))
}

}

verus! {

pub open spec fn launch_problem_rule(
    error: ExpectedSubjectError, result: (u16, &str, &str, &str),
) -> bool {
    &&& ((error is Invalid) ==> result == (
        400u16, "command-subject-condition-invalid", "A single canonical expected command account is required.",
        "command_subject_condition_invalid",
    ))
    &&& ((error is Mismatch) ==> result == (
        409u16, "command-subject-mismatch",
        "Sign in with the same CMA account that made this request. The original request remains unresolved.",
        "command_subject_mismatch",
    ))
}

}

verus! {

pub open spec fn single_header_rule(first: Option<&[u8]>, repeated: bool, expected: Seq<u8>, result: bool) -> bool {
    (result <==> first.is_some() && !repeated && first.unwrap()@ == expected)
}

pub open spec fn entry_origin_rule(origin: bool, site: Option<&[u8]>, result: bool) -> bool {
    (!result <==> !origin || (site.is_some() && site.unwrap()@ != b"same-origin"@))
}

}

verus! {

pub open spec fn entry_cookie_value_rule(bytes: Seq<u8>, result: Option<(&[u8], &[u8])>) -> bool {
    let has_separator = exists|i: int| 0 <= i < bytes.len() && #[trigger] bytes[i] == b'.';
    &&& (result.is_some() <==> has_separator)
    &&& (result.is_some() ==> {
        let fields = result.unwrap();
        let separator = fields.0@.len() as int;
        &&& 0 <= separator < bytes.len()
        &&& bytes[separator] == b'.'
        &&& forall|i: int| 0 <= i < separator ==> #[trigger] bytes[i] != b'.'
        &&& fields.0@ == bytes.subrange(0, separator)
        &&& fields.1@ == bytes.subrange(separator + 1, bytes.len() as int)
    })
}

}

verus! {

pub open spec fn entry_timestamp_digits(bytes: Seq<u8>) -> Seq<u8> {
    if bytes.len() > 0 && bytes[0] == b'+' {
        bytes.subrange(1, bytes.len() as int)
    } else {
        bytes
    }
}

pub open spec fn entry_timestamp_text(bytes: Seq<u8>) -> bool {
    let digits = entry_timestamp_digits(bytes);
    &&& digits.len() > 0
    &&& forall|i: int| 0 <= i < digits.len() ==> b'0' <= #[trigger] digits[i] <= b'9'
    &&& crate::creation_key::decimal_day_value(digits) <= u64::MAX
}

pub open spec fn entry_timestamp_rule(bytes: Seq<u8>, result: Option<u64>) -> bool {
    &&& (result.is_some() <==> entry_timestamp_text(bytes))
    &&& (result.is_some() ==> result.unwrap() as int ==
        crate::creation_key::decimal_day_value(entry_timestamp_digits(bytes)))
}

proof fn entry_timestamp_extension(digits: Seq<u8>, end: int)
    requires 0 < end <= digits.len(),
    ensures crate::creation_key::decimal_day_value(digits.take(end))
        == 10 * crate::creation_key::decimal_day_value(digits.take(end - 1))
            + (digits[end - 1] as int - b'0'),
{
    let next = digits.take(end);
    vstd::assert_seqs_equal!(next.drop_last() == digits.take(end - 1));
    assert(next.last() == digits[end - 1]);
    reveal_with_fuel(crate::creation_key::decimal_day_value, 2);
}

proof fn entry_timestamp_prefix_bound(digits: Seq<u8>, prefix: int, end: int)
    requires
        0 <= prefix <= end <= digits.len(),
        0 <= crate::creation_key::decimal_day_value(digits.take(prefix)),
        forall|i: int| 0 <= i < digits.len() ==> b'0' <= #[trigger] digits[i] <= b'9',
    ensures crate::creation_key::decimal_day_value(digits.take(prefix))
        <= crate::creation_key::decimal_day_value(digits.take(end)),
    decreases end - prefix,
{
    if prefix < end {
        entry_timestamp_prefix_bound(digits, prefix, end - 1);
        entry_timestamp_extension(digits, end);
        assert(b'0' <= digits[end - 1]);
    }
}

}
