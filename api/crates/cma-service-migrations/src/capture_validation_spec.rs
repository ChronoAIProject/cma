use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn timestamp_position(index: int, byte: u8) -> bool {
    if index == 4 || index == 7 {
        byte == 45
    } else if index == 10 {
        byte == 84
    } else if index == 13 || index == 16 {
        byte == 58
    } else if index == 17 {
        48 <= byte < 54
    } else if index == 19 {
        byte == 90
    } else {
        48 <= byte < 58
    }
}

pub open spec fn capture_timestamp_byte_rule(index: usize, byte: u8, result: bool) -> bool {
    result == timestamp_position(index as int, byte)
}

pub open spec fn capture_timestamp_shape_rule(bytes: Seq<u8>, result: bool) -> bool {
    result <==> bytes.len() == 20 &&
        forall |index: int| 0 <= index < bytes.len() ==> timestamp_position(index, #[trigger] bytes[index])
}

pub open spec fn capture_text_rule(text: Option<&str>, result: bool) -> bool {
    result <==> text is Some && text->Some_0@.len() != 0
}

pub open spec fn capture_runtime_generation_rule(generation: Option<i64>, result: bool) -> bool {
    !result <==> (generation matches Some(number) && number < 1)
}

pub open spec fn capture_boot_plan_rule(boot: CaptureBoot<'_>, generation: Option<i64>, result: CaptureBootPlan<'_>) -> bool {
    &&& result is Accept <==> boot is Absent
    &&& result is Check <==> boot is Text && generation is Some
    &&& result matches CaptureBootPlan::Check(text) ==> (boot matches CaptureBoot::Text(original) && text == original)
}

pub open spec fn capture_runtime_field_rule(key: &str, result: bool) -> bool {
    result <==> set!["runtime_id"@, "runtime_version"@, "bound_at"@, "provision_generation"@, "boot_id"@].contains(key@)
}

pub open spec fn capture_work_field_rule<T>(key: &str, value: &CaptureFieldValue<'_, T>, result: &CaptureWorkField<T>) -> bool {
    let main = set!["step"@, "ready_at"@, "attempts"@, "next_fence"@, "lease"@];
    let optional = set!["authority_protocol"@, "prepared_installation_digest"@, "execution"@, "retirement_credential_recovery"@];
    &&& result is Accept <==> main.contains(key@)
        || (optional.contains(key@) && value is Null)
        || (key@ == "prepared_installation_digest"@ && value is Text)
        || (key@ == "authority_protocol"@ && (value matches CaptureFieldValue::Text(protocol) && protocol@ == "renewed_v1"@))
    &&& result is Execution <==> key@ == "execution"@ && value is Document
    &&& result is Recovery <==> key@ == "retirement_credential_recovery"@ && value is Document
    &&& result matches CaptureWorkField::Execution(document) ==> value == &CaptureFieldValue::Document(*document)
    &&& result matches CaptureWorkField::Recovery(document) ==> value == &CaptureFieldValue::Document(*document)
}

pub open spec fn capture_execution_rule(fields: usize, command: Option<i64>, total: Option<i64>, depth: Option<i64>, result: bool) -> bool {
    result <==> fields == 3
        && (command matches Some(seconds) && 0 <= seconds)
        && (total matches Some(seconds) && 0 <= seconds)
        && (depth matches Some(level) && 0 <= level < 4_294_967_296)
}

pub open spec fn capture_recovery_field_rule<T>(key: &str, value: &CaptureFieldValue<'_, T>, result: &CaptureRecoveryField<T>) -> bool {
    &&& result is Accept <==> key@ == "newer_than_ms"@ || key@ == "expected_scope"@
        || (key@ == "authorization_updated"@ && value is Boolean)
        || (key@ == "admitted"@ && value is Null)
        || (key@ == "previous_token_generation"@ && (value is Null || (value matches CaptureFieldValue::Number(number) && *number >= 0)))
    &&& result is VerifyAuthority <==> key@ == "admitted"@ && value is Document
    &&& result matches CaptureRecoveryField::VerifyAuthority(document) ==> value == &CaptureFieldValue::Document(*document)
}

pub open spec fn capture_grant_field_rule<T>(key: &str, value: &CaptureFieldValue<'_, T>, result: bool) -> bool {
    result <==> set!["grant"@, "scope"@, "granted_at_ms"@].contains(key@)
        || (key@ == "token_generation"@ && (value is Null || (value matches CaptureFieldValue::Number(number) && *number >= 0)))
}

pub open spec fn capture_byte_array_rule(bytes: Seq<Option<i64>>, length: usize, result: bool) -> bool {
    result <==> bytes.len() == length
        && forall |index: int| 0 <= index < bytes.len() ==> (#[trigger] bytes[index] matches Some(value) && 0 <= value < 256)
}

pub open spec fn capture_hold_key_rule(key: &str, result: bool) -> bool {
    result <==> set!["authority"@, "runtime"@, "checkpoint_epoch"@, "phase"@, "work"@].contains(key@)
}

pub open spec fn capture_authority_key_rule(key: &str, result: bool) -> bool {
    result <==> set!["operation_id"@, "generation"@, "requested_at"@,
        "writer_resume_generation"@, "writer_resume_token"@].contains(key@)
}

pub open spec fn capture_key_in_schema(key: &str, schema: CaptureKeySet) -> bool {
    match schema {
        CaptureKeySet::Runtime => capture_runtime_field_rule(key, true),
        CaptureKeySet::Hold => capture_hold_key_rule(key, true),
        CaptureKeySet::Authority => capture_authority_key_rule(key, true),
    }
}

pub open spec fn capture_keys_known_rule(keys: Seq<&str>, schema: CaptureKeySet) -> bool {
    forall |i: int| 0 <= i < keys.len() ==> capture_key_in_schema(#[trigger] keys[i], schema)
}

pub open spec fn capture_runtime_texts_rule(fields: Seq<Option<&str>>) -> bool {
    forall |i: int| 0 <= i < fields.len() ==> capture_text_rule(#[trigger] fields[i], true)
}

pub open spec fn capture_grant_fields_rule<T>(fields: Seq<(&str, CaptureFieldValue<'_, T>)>) -> bool {
    forall |i: int| 0 <= i < fields.len()
        ==> capture_grant_field_rule((#[trigger] fields[i]).0, &fields[i].1, true)
}

#[verifier::prophetic]
pub open spec fn capture_recovery_field_accepted<T, F: Fn(T) -> bool>(
    field: (&str, CaptureFieldValue<'_, T>), authority: F,
) -> bool {
    ||| capture_recovery_field_rule(field.0, &field.1, &CaptureRecoveryField::Accept)
    ||| (field.1 matches CaptureFieldValue::Document(value)
        && capture_recovery_field_rule(field.0, &field.1, &CaptureRecoveryField::VerifyAuthority(value))
        && authority.ensures((value,), true))
}

#[verifier::prophetic]
pub open spec fn one_answer_per_recovery_authority<T, F: Fn(T) -> bool>(
    fields: Seq<(&str, CaptureFieldValue<'_, T>)>, authority: F,
) -> bool {
    forall |i: int| 0 <= i < fields.len() ==> {
        let field = #[trigger] fields[i];
        if let CaptureFieldValue::Document(value) = field.1 {
            capture_recovery_field_rule(field.0, &field.1, &CaptureRecoveryField::VerifyAuthority(value))
                ==> authority.requires((value,))
                    && (authority.ensures((value,), true) <==> !authority.ensures((value,), false))
        } else {
            true
        }
    }
}

#[verifier::prophetic]
pub open spec fn capture_recovery_fields_rule<T, F: Fn(T) -> bool>(
    fields: Seq<(&str, CaptureFieldValue<'_, T>)>, authority: F, accepted: bool,
) -> bool {
    accepted == (forall |i: int| 0 <= i < fields.len()
        ==> capture_recovery_field_accepted(#[trigger] fields[i], authority))
}

}

verus! {

pub open spec fn scope_bytes(scope: Option<&[Option<i64>]>, length: int) -> bool {
    scope matches Some(bytes) && bytes@.len() == length
        && forall |index: int| 0 <= index < bytes@.len()
            ==> (#[trigger] bytes@[index] matches Some(value) && 0 <= value < 256)
}

pub open spec fn capture_retirement_scope_rule(scope: Option<&[Option<i64>]>, timestamp: Option<i64>, result: bool) -> bool {
    result <==> (timestamp matches Some(date) && date >= 0) && scope_bytes(scope, 32)
}

pub open spec fn capture_retirement_grant_rule(
    grant: Option<&[Option<i64>]>, scope: Option<&[Option<i64>]>, timestamp: Option<i64>, result: bool,
) -> bool {
    result <==> scope_bytes(grant, 16) && scope_bytes(scope, 32)
        && (timestamp matches Some(date) && date >= 0)
}

#[verifier::prophetic]
pub open spec fn one_capture_field_projection<'a, T, F>(project: F) -> bool
    where F: FnOnce() -> Vec<(&'a str, CaptureFieldValue<'a, T>)>,
{
    &&& project.requires(())
    &&& exists |fields: Vec<(&'a str, CaptureFieldValue<'a, T>)>| #[trigger] project.ensures((), fields)
    &&& forall |one: Vec<(&'a str, CaptureFieldValue<'a, T>)>, other: Vec<(&'a str, CaptureFieldValue<'a, T>)>|
        #[trigger] project.ensures((), one) && #[trigger] project.ensures((), other) ==> one@ == other@
}

#[verifier::prophetic]
pub open spec fn capture_retirement_authority_answers<'a, T, F>(
    grant: Option<&[Option<i64>]>, scope: Option<&[Option<i64>]>, timestamp: Option<i64>, project: F,
) -> bool
    where F: FnOnce() -> Vec<(&'a str, CaptureFieldValue<'a, T>)>,
{
    capture_retirement_grant_rule(grant, scope, timestamp, true)
        ==> one_capture_field_projection(project)
}

#[verifier::prophetic]
pub open spec fn capture_retirement_authority_rule<'a, T, F>(
    grant: Option<&[Option<i64>]>, scope: Option<&[Option<i64>]>, timestamp: Option<i64>, project: F, accepted: bool,
) -> bool
    where F: FnOnce() -> Vec<(&'a str, CaptureFieldValue<'a, T>)>,
{
    accepted == (capture_retirement_grant_rule(grant, scope, timestamp, true)
        && exists |fields: Vec<(&'a str, CaptureFieldValue<'a, T>)>| #[trigger] project.ensures((), fields)
            && capture_grant_fields_rule(fields@))
}

#[verifier::prophetic]
pub open spec fn capture_retirement_recovery_answers<'a, T, F, A>(
    scope: Option<&[Option<i64>]>, timestamp: Option<i64>, project: F, authority: A,
) -> bool
    where F: FnOnce() -> Vec<(&'a str, CaptureFieldValue<'a, T>)>, A: Fn(T) -> bool,
{
    capture_retirement_scope_rule(scope, timestamp, true) ==> {
        &&& one_capture_field_projection(project)
        &&& forall |fields: Vec<(&'a str, CaptureFieldValue<'a, T>)>|
            #[trigger] project.ensures((), fields) ==> one_answer_per_recovery_authority(fields@, authority)
    }
}

#[verifier::prophetic]
pub open spec fn capture_retirement_recovery_rule<'a, T, F, A>(
    scope: Option<&[Option<i64>]>, timestamp: Option<i64>, project: F, authority: A, accepted: bool,
) -> bool
    where F: FnOnce() -> Vec<(&'a str, CaptureFieldValue<'a, T>)>, A: Fn(T) -> bool,
{
    accepted == (capture_retirement_scope_rule(scope, timestamp, true)
        && exists |fields: Vec<(&'a str, CaptureFieldValue<'a, T>)>| #[trigger] project.ensures((), fields)
            && capture_recovery_fields_rule(fields@, authority, true))
}

pub open spec fn capture_boot_evidence_valid(boot: &CaptureBoot<'_>, generation: Option<i64>) -> bool {
    match boot {
        CaptureBoot::Absent => true,
        CaptureBoot::Text(text) => generation is Some && super::lower_hex_rule(text.spec_bytes(), 32, true),
        CaptureBoot::Invalid => false,
    }
}

#[verifier::prophetic]
pub open spec fn capture_timestamp_answer<Time: FnOnce() -> bool>(timestamp: Time) -> bool {
    timestamp.requires(()) && (timestamp.ensures((), true) == !timestamp.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn capture_keys_answer<'a, Keys: FnOnce() -> Vec<&'a str>>(keys: Keys) -> bool {
    &&& keys.requires(())
    &&& exists |fields: Vec<&'a str>| #[trigger] keys.ensures((), fields)
    &&& forall |one: Vec<&'a str>, other: Vec<&'a str>|
        #[trigger] keys.ensures((), one) && #[trigger] keys.ensures((), other) ==> one@ == other@
}

#[verifier::prophetic]
pub open spec fn capture_projected_keys_known<'a, Keys: FnOnce() -> Vec<&'a str>>(keys: Keys, schema: CaptureKeySet) -> bool {
    exists |fields: Vec<&'a str>| #[trigger] keys.ensures((), fields) && capture_keys_known_rule(fields@, schema)
}

#[verifier::prophetic]
pub open spec fn capture_runtime_answers<'a, Time: FnOnce() -> bool, Keys: FnOnce() -> Vec<&'a str>>(
    identity: &[Option<&str>], generation: Option<i64>, boot: &CaptureBoot<'_>, timestamp: Time, keys: Keys,
) -> bool {
    &&& (capture_runtime_texts_rule(identity@) ==> capture_timestamp_answer(timestamp))
    &&& (capture_runtime_texts_rule(identity@) && timestamp.ensures((), true)
        && capture_runtime_generation_rule(generation, true) && capture_boot_evidence_valid(boot, generation)
        ==> capture_keys_answer(keys))
}

#[verifier::prophetic]
pub open spec fn capture_runtime_valid_rule<'a, Time: FnOnce() -> bool, Keys: FnOnce() -> Vec<&'a str>>(
    identity: &[Option<&str>], generation: Option<i64>, boot: &CaptureBoot<'_>, timestamp: Time, keys: Keys, accepted: bool,
) -> bool {
    accepted == (capture_runtime_texts_rule(identity@) && timestamp.ensures((), true)
        && capture_runtime_generation_rule(generation, true) && capture_boot_evidence_valid(boot, generation)
        && capture_projected_keys_known(keys, CaptureKeySet::Runtime))
}

#[verifier::prophetic]
pub open spec fn capture_operation_answer<Render: FnOnce() -> String>(render: Render) -> bool {
    &&& render.requires(())
    &&& exists |operation: String| #[trigger] render.ensures((), operation)
    &&& forall |one: String, other: String|
        #[trigger] render.ensures((), one) && #[trigger] render.ensures((), other) ==> one@ == other@
}

#[verifier::prophetic]
pub open spec fn capture_operation_matches<Render: FnOnce() -> String>(operation: &str, render: Render) -> bool {
    exists |expected: String| #[trigger] render.ensures((), expected) && operation@ == expected@
}

#[verifier::prophetic]
pub open spec fn capture_release_authority_answers<'a, Render: FnOnce() -> String, Time: FnOnce() -> bool, Keys: FnOnce() -> Vec<&'a str>>(
    generation: i64, next: Option<i64>, operation: &str, render: Render, timestamp: Time, keys: Keys,
) -> bool {
    super::capture_rules::release_authority_generation_rule(generation, next, true) ==> {
        &&& capture_operation_answer(render)
        &&& (capture_operation_matches(operation, render) ==> capture_timestamp_answer(timestamp))
        &&& (capture_operation_matches(operation, render) && timestamp.ensures((), true) ==> capture_keys_answer(keys))
    }
}

#[verifier::prophetic]
pub open spec fn capture_release_authority_rule<'a, Render: FnOnce() -> String, Time: FnOnce() -> bool, Keys: FnOnce() -> Vec<&'a str>>(
    generation: i64, next: Option<i64>, operation: &str, render: Render, timestamp: Time, keys: Keys, accepted: bool,
) -> bool {
    accepted == (super::capture_rules::release_authority_generation_rule(generation, next, true)
        && capture_operation_matches(operation, render) && timestamp.ensures((), true)
        && capture_projected_keys_known(keys, CaptureKeySet::Authority))
}

pub open spec fn same_capture_release_value<A>(
    first: CaptureReleaseValue<'_, A>, second: CaptureReleaseValue<'_, A>,
) -> bool {
    match (first, second) {
        (CaptureReleaseValue::ExpectedOperation(a), CaptureReleaseValue::ExpectedOperation(b)) => a@ == b@,
        (CaptureReleaseValue::AuthorityKeys(a), CaptureReleaseValue::AuthorityKeys(b)) => a@ == b@,
        (CaptureReleaseValue::Token(a, b), CaptureReleaseValue::Token(c, d)) => a == c && b@ == d@,
        _ => first == second,
    }
}

#[verifier::prophetic]
pub open spec fn capture_release_answer_at<'a, A, Read>(read: Read, request: CaptureReleaseRead<'a, A>) -> bool
    where Read: Fn(CaptureReleaseRead<'a, A>) -> CaptureReleaseValue<'a, A>,
{
    &&& read.requires((request,))
    &&& exists |value: CaptureReleaseValue<'a, A>| #[trigger] read.ensures((request,), value)
    &&& forall |first: CaptureReleaseValue<'a, A>, second: CaptureReleaseValue<'a, A>|
        #[trigger] read.ensures((request,), first) && #[trigger] read.ensures((request,), second)
            ==> same_capture_release_value(first, second)
}

#[verifier::prophetic]
pub open spec fn capture_release_reader_answers<'a, A, Read>(read: Read) -> bool
    where Read: Fn(CaptureReleaseRead<'a, A>) -> CaptureReleaseValue<'a, A>,
{
    forall |request: CaptureReleaseRead<'a, A>| #[trigger] capture_release_answer_at(read, request)
}

#[verifier::prophetic]
pub open spec fn capture_release_value<'a, A, Read>(read: Read, request: CaptureReleaseRead<'a, A>) -> CaptureReleaseValue<'a, A>
    where Read: Fn(CaptureReleaseRead<'a, A>) -> CaptureReleaseValue<'a, A>,
{
    choose |value: CaptureReleaseValue<'a, A>| read.ensures((request,), value)
}

#[verifier::prophetic]
pub open spec fn capture_release_token_rule<'a, A, Read>(
    hold_keys: Seq<&str>, read: Read, result: Result<&'a str, CaptureReleaseRefusal>,
) -> bool
    where Read: Fn(CaptureReleaseRead<'a, A>) -> CaptureReleaseValue<'a, A>,
{
    use CaptureReleaseRefusal as Refusal;
    if !capture_keys_known_rule(hold_keys, CaptureKeySet::Hold) {
        result == Err(Refusal::HoldKeys)
    } else if let CaptureReleaseValue::Authority(authority) =
        capture_release_value(read, CaptureReleaseRead::Authority)
    {
        let generation = capture_release_value(read, CaptureReleaseRead::Generation(authority));
        let operation = capture_release_value(read, CaptureReleaseRead::Operation(authority));
        match (generation, operation) {
            (CaptureReleaseValue::Integer(Some(generation)), CaptureReleaseValue::Text(Some(operation)))
                if operation@.len() > 0 =>
            {
                let next = capture_release_value(read, CaptureReleaseRead::NextAuthority);
                let expected = capture_release_value(read, CaptureReleaseRead::ExpectedOperation(generation));
                let timestamp = capture_release_value(read, CaptureReleaseRead::Timestamp(authority));
                let keys = capture_release_value(read, CaptureReleaseRead::AuthorityKeys(authority));
                let resume_field = capture_release_value(read, CaptureReleaseRead::ResumeGeneration(authority));
                let resume = match resume_field {
                    CaptureReleaseValue::Resume(None) => Some(0),
                    CaptureReleaseValue::Resume(Some(Ok(value))) => Some(value),
                    _ => None,
                };
                if !(next matches CaptureReleaseValue::Integer(Some(next)) && 0 < generation && generation < next) {
                    result == Err(Refusal::AuthorityGeneration)
                } else if !(expected matches CaptureReleaseValue::ExpectedOperation(expected) && operation@ == expected@) {
                    result == Err(Refusal::Operation)
                } else if !(timestamp matches CaptureReleaseValue::Timestamp(true)) {
                    result == Err(Refusal::Timestamp)
                } else if !(keys matches CaptureReleaseValue::AuthorityKeys(keys) && capture_keys_known_rule(keys@, CaptureKeySet::Authority)) {
                    result == Err(Refusal::AuthorityKeys)
                } else if let Some(resume) = resume {
                    if resume < 0 {
                        result == Err(Refusal::ResumeGeneration)
                    } else {
                        let resumed = if resume == 0 { None } else { Some(resume) };
                        let token = capture_release_value(read, CaptureReleaseRead::Token { authority, operation, resumed });
                        match token {
                            CaptureReleaseValue::Token(actual, expected) if actual@.len() > 0 => {
                                if actual@ == expected@ {
                                    result == Ok(actual)
                                } else {
                                    result == Err(Refusal::TokenMismatch)
                                }
                            },
                            _ => result == Err(Refusal::TokenField),
                        }
                    }
                } else {
                    result == Err(Refusal::ResumeField)
                }
            },
            (CaptureReleaseValue::Integer(Some(_)), _) => result == Err(Refusal::OperationField),
            _ => result == Err(Refusal::GenerationField),
        }
    } else {
        result == Err(Refusal::Authority)
    }
}

pub open spec fn capture_retirement_array_budget_rule(fields: usize, result: bool) -> bool {
    !result <==> fields > 32
}

}
