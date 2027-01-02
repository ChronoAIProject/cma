//! Shape and custody checks for predecessor checkpoint capture holds.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capture_validation_spec.rs");

use super::capture_rules::{
    capture_byte, expected_release_token, nonnegative_timestamp, resume_generation_plan,
    valid_release_authority_generation, ResumeGeneration,
};

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_timestamp_byte_rule(index, byte, result)))]
pub fn capture_timestamp_byte(index: usize, byte: u8) -> bool {
    match index {
        4 | 7 => byte == b'-',
        10 => byte == b'T',
        13 | 16 => byte == b':',
        17 => (b'0'..=b'5').contains(&byte),
        19 => byte == b'Z',
        _ => byte.is_ascii_digit(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_timestamp_shape_rule(bytes@, result)))]
pub fn capture_timestamp_shape(bytes: &[u8]) -> bool {
    if bytes.len() != 20 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes.len() == 20,
            forall |j: int| 0 <= j < index ==> timestamp_position(j, #[trigger] bytes@[j]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        if !capture_timestamp_byte(index, bytes[index]) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_text_rule(text, result)))]
pub fn capture_nonempty_text(text: Option<&str>) -> bool {
    matches!(text, Some(value) if !value.is_empty())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_runtime_generation_rule(generation, result)))]
pub fn capture_runtime_generation(generation: Option<i64>) -> bool {
    match generation {
        Some(number) => number > 0,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CaptureBoot<'a> {
    Absent,
    Text(&'a str),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CaptureBootPlan<'a> {
    Accept,
    Check(&'a str),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_boot_plan_rule(boot, generation, result)))]
pub fn plan_capture_boot(boot: CaptureBoot<'_>, generation: Option<i64>) -> CaptureBootPlan<'_> {
    match boot {
        CaptureBoot::Absent => CaptureBootPlan::Accept,
        CaptureBoot::Text(text) if generation.is_some() => CaptureBootPlan::Check(text),
        _ => CaptureBootPlan::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_runtime_field_rule(key, result)))]
pub fn valid_capture_runtime_field(key: &str) -> bool {
    key == "runtime_id"
        || key == "runtime_version"
        || key == "bound_at"
        || key == "provision_generation"
        || key == "boot_id"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CaptureFieldValue<'a, T> {
    Null,
    Text(&'a str),
    Number(i64),
    Boolean,
    Document(T),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CaptureWorkField<T> {
    Accept,
    Execution(T),
    Recovery(T),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_work_field_rule(key, &value, &result)))]
pub fn plan_capture_work_field<T>(
    key: &str,
    value: CaptureFieldValue<'_, T>,
) -> CaptureWorkField<T> {
    if key == "step"
        || key == "ready_at"
        || key == "attempts"
        || key == "next_fence"
        || key == "lease"
    {
        return CaptureWorkField::Accept;
    }
    if key == "authority_protocol" {
        if (matches!(value, CaptureFieldValue::Null)
            || matches!(value, CaptureFieldValue::Text(protocol) if protocol == "renewed_v1"))
        {
            return CaptureWorkField::Accept;
        }
        return CaptureWorkField::Refuse;
    }
    if key == "prepared_installation_digest" {
        return match value {
            CaptureFieldValue::Null | CaptureFieldValue::Text(_) => CaptureWorkField::Accept,
            _ => CaptureWorkField::Refuse,
        };
    }
    if key == "execution" {
        return match value {
            CaptureFieldValue::Null => CaptureWorkField::Accept,
            CaptureFieldValue::Document(document) => CaptureWorkField::Execution(document),
            _ => CaptureWorkField::Refuse,
        };
    }
    if key == "retirement_credential_recovery" {
        return match value {
            CaptureFieldValue::Null => CaptureWorkField::Accept,
            CaptureFieldValue::Document(document) => CaptureWorkField::Recovery(document),
            _ => CaptureWorkField::Refuse,
        };
    }
    CaptureWorkField::Refuse
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_execution_rule(fields, command, total, depth, result)))]
pub fn valid_capture_execution(
    fields: usize,
    command: Option<i64>,
    total: Option<i64>,
    depth: Option<i64>,
) -> bool {
    fields == 3
        && matches!(command, Some(seconds) if seconds >= 0)
        && matches!(total, Some(seconds) if seconds >= 0)
        && matches!(depth, Some(value) if super::capture_rules::attempts_fit(value))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CaptureRecoveryField<T> {
    Accept,
    VerifyAuthority(T),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_recovery_field_rule(key, &value, &result)))]
pub fn plan_capture_recovery_field<T>(
    key: &str,
    value: CaptureFieldValue<'_, T>,
) -> CaptureRecoveryField<T> {
    if key == "newer_than_ms" || key == "expected_scope" {
        return CaptureRecoveryField::Accept;
    }
    if key == "previous_token_generation" {
        return match value {
            CaptureFieldValue::Null => CaptureRecoveryField::Accept,
            CaptureFieldValue::Number(number) if number >= 0 => CaptureRecoveryField::Accept,
            _ => CaptureRecoveryField::Refuse,
        };
    }
    if key == "authorization_updated" && matches!(value, CaptureFieldValue::Boolean) {
        return CaptureRecoveryField::Accept;
    }
    if key == "admitted" {
        return match value {
            CaptureFieldValue::Null => CaptureRecoveryField::Accept,
            CaptureFieldValue::Document(document) => {
                CaptureRecoveryField::VerifyAuthority(document)
            }
            _ => CaptureRecoveryField::Refuse,
        };
    }
    CaptureRecoveryField::Refuse
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_grant_field_rule(key, &value, result)))]
pub fn valid_capture_grant_field<T>(key: &str, value: CaptureFieldValue<'_, T>) -> bool {
    key == "grant"
        || key == "scope"
        || key == "granted_at_ms"
        || (key == "token_generation"
            && matches!(
                value,
                CaptureFieldValue::Null | CaptureFieldValue::Number(0..=i64::MAX)
            ))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_byte_array_rule(bytes@, length, result)))]
pub fn capture_byte_array(bytes: &[Option<i64>], length: usize) -> bool {
    if bytes.len() != length {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes.len() == length,
            forall |j: int| 0 <= j < index ==> super::capture_rules::capture_byte_rule(#[trigger] bytes@[j], true),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        if !capture_byte(bytes[index]) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_hold_key_rule(key, result)))]
pub fn valid_capture_hold_key(key: &str) -> bool {
    key == "authority"
        || key == "runtime"
        || key == "checkpoint_epoch"
        || key == "phase"
        || key == "work"
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_authority_key_rule(key, result)))]
pub fn valid_capture_authority_key(key: &str) -> bool {
    key == "operation_id"
        || key == "generation"
        || key == "requested_at"
        || key == "writer_resume_generation"
        || key == "writer_resume_token"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CaptureKeySet {
    Runtime,
    Hold,
    Authority,
}

// Rule — Every original field must belong to its own capture record schema.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == capture_keys_known_rule(keys@, schema)))]
pub fn capture_keys_known(keys: &[&str], schema: CaptureKeySet) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys.len(),
            forall |i: int| 0 <= i < index ==> capture_key_in_schema(#[trigger] keys@[i], schema),
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        let key = keys[index];
        let known = match schema {
            CaptureKeySet::Runtime => valid_capture_runtime_field(key),
            CaptureKeySet::Hold => valid_capture_hold_key(key),
            CaptureKeySet::Authority => valid_capture_authority_key(key),
        };
        if !known {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!capture_key_in_schema(keys@[index as int], schema));
            }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Every projected runtime identity field must contain nonempty trimmed text.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == capture_runtime_texts_rule(fields@)))]
pub fn capture_runtime_texts_valid(fields: &[Option<&str>]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(),
            forall |i: int| 0 <= i < index ==> capture_text_rule(#[trigger] fields@[i], true),
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        if !capture_nonempty_text(fields[index]) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Validate every projected field of the retained retirement grant.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == capture_grant_fields_rule(fields@)))]
pub fn capture_grant_fields_valid<T: Copy>(fields: &[(&str, CaptureFieldValue<'_, T>)]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(),
            forall |i: int| 0 <= i < index
                ==> capture_grant_field_rule((#[trigger] fields@[i]).0, &fields@[i].1, true),
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        let (key, value) = fields[index];
        if !valid_capture_grant_field(key, value) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Each recovery field must be accepted or contain an admitted authority which passes validation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires one_answer_per_recovery_authority(fields@, authority),
    ensures capture_recovery_fields_rule(fields@, authority, accepted),
))]
pub fn capture_recovery_fields_valid<T: Copy>(
    fields: &[(&str, CaptureFieldValue<'_, T>)],
    authority: impl Fn(T) -> bool,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(),
            one_answer_per_recovery_authority(fields@, authority),
            forall |i: int| 0 <= i < index ==> capture_recovery_field_accepted(#[trigger] fields@[i], authority),
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        let (key, value) = fields[index];
        let valid = match plan_capture_recovery_field(key, value) {
            CaptureRecoveryField::Accept => true,
            CaptureRecoveryField::VerifyAuthority(admitted) => authority(admitted),
            CaptureRecoveryField::Refuse => false,
        };
        if !valid {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!capture_recovery_field_accepted(fields@[index as int], authority));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_retirement_scope_rule(scope, timestamp, result)))]
pub fn valid_capture_retirement_scope(
    scope: Option<&[Option<i64>]>,
    timestamp: Option<i64>,
) -> bool {
    nonnegative_timestamp(timestamp)
        && matches!(scope, Some(bytes) if capture_byte_array(bytes, 32))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_retirement_grant_rule(grant, scope, timestamp, result)))]
pub fn valid_capture_retirement_grant(
    grant: Option<&[Option<i64>]>,
    scope: Option<&[Option<i64>]>,
    timestamp: Option<i64>,
) -> bool {
    matches!(grant, Some(bytes) if capture_byte_array(bytes, 16))
        && matches!(scope, Some(bytes) if capture_byte_array(bytes, 32))
        && nonnegative_timestamp(timestamp)
}

// Rule — A retirement grant needs valid authority bytes and time before its complete retained fields can be accepted.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires capture_retirement_authority_answers(grant, scope, timestamp, project),
    ensures capture_retirement_authority_rule(grant, scope, timestamp, project, accepted),
))]
pub fn capture_retirement_authority_valid<'a, T: Copy, F>(
    grant: Option<&[Option<i64>]>,
    scope: Option<&[Option<i64>]>,
    timestamp: Option<i64>,
    project: F,
) -> bool
where
    F: FnOnce() -> Vec<(&'a str, CaptureFieldValue<'a, T>)>,
{
    if !valid_capture_retirement_grant(grant, scope, timestamp) {
        return false;
    }
    let fields = project();
    capture_grant_fields_valid(&fields)
}

// Rule — Retirement recovery accepts valid scope and time followed by every retained field and its admitted authority.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires capture_retirement_recovery_answers(scope, timestamp, project, authority),
    ensures capture_retirement_recovery_rule(scope, timestamp, project, authority, accepted),
))]
pub fn capture_retirement_recovery_valid<'a, T: Copy, F, A>(
    scope: Option<&[Option<i64>]>,
    timestamp: Option<i64>,
    project: F,
    authority: A,
) -> bool
where
    F: FnOnce() -> Vec<(&'a str, CaptureFieldValue<'a, T>)>,
    A: Fn(T) -> bool,
{
    if !valid_capture_retirement_scope(scope, timestamp) {
        return false;
    }
    let fields = project();
    capture_recovery_fields_valid(&fields, authority)
}

// Rule — A retained capture runtime needs both original identities, a valid timestamp and generation, valid boot evidence, and its complete key set.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires capture_runtime_answers(identity, generation, &boot, timestamp, keys),
    ensures capture_runtime_valid_rule(identity, generation, &boot, timestamp, keys, accepted),
))]
pub fn capture_runtime_valid<'a, Time, Keys>(
    identity: &[Option<&str>],
    generation: Option<i64>,
    boot: CaptureBoot<'_>,
    timestamp: Time,
    keys: Keys,
) -> bool
where
    Time: FnOnce() -> bool,
    Keys: FnOnce() -> Vec<&'a str>,
{
    let valid_boot = match plan_capture_boot(boot, generation) {
        CaptureBootPlan::Accept => true,
        CaptureBootPlan::Check(text) => super::release::is_lower_hex(text.as_bytes(), 32),
        CaptureBootPlan::Refuse => false,
    };
    capture_runtime_texts_valid(identity)
        && timestamp()
        && capture_runtime_generation(generation)
        && valid_boot
        && capture_keys_known(&keys(), CaptureKeySet::Runtime)
}

// Rule — Release authority needs a valid generation, the exact original operation, a valid timestamp and its complete key set.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires capture_release_authority_answers(generation, next, operation, render, timestamp, keys),
    ensures capture_release_authority_rule(generation, next, operation, render, timestamp, keys, accepted),
))]
pub fn capture_release_authority_valid<'a, Render, Time, Keys>(
    generation: i64,
    next: Option<i64>,
    operation: &str,
    render: Render,
    timestamp: Time,
    keys: Keys,
) -> bool
where
    Render: FnOnce() -> String,
    Time: FnOnce() -> bool,
    Keys: FnOnce() -> Vec<&'a str>,
{
    valid_release_authority_generation(generation, next)
        && operation == render().as_str()
        && timestamp()
        && capture_keys_known(&keys(), CaptureKeySet::Authority)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CaptureReleaseRead<'a, A> {
    Authority,
    Generation(A),
    Operation(A),
    NextAuthority,
    ExpectedOperation(i64),
    Timestamp(A),
    AuthorityKeys(A),
    ResumeGeneration(A),
    Token { authority: A, operation: &'a str, resumed: Option<i64> },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CaptureReleaseValue<'a, A> {
    Authority(A),
    Integer(Option<i64>),
    Resume(Option<Result<i64, ()>>),
    Text(Option<&'a str>),
    ExpectedOperation(String),
    Timestamp(bool),
    AuthorityKeys(Vec<&'a str>),
    Token(&'a str, String),
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureReleaseRefusal {
    HoldKeys,
    Authority,
    GenerationField,
    OperationField,
    AuthorityGeneration,
    Operation,
    Timestamp,
    AuthorityKeys,
    ResumeField,
    ResumeGeneration,
    TokenField,
    TokenMismatch,
}

/// Read and validate the retained release token in predecessor custody order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires capture_release_reader_answers(read),
    ensures capture_release_token_rule(hold_keys@, read, result),
))]
pub fn resolve_capture_release_token<'a, A: Copy, Read>(
    hold_keys: &[&str],
    read: Read,
) -> Result<&'a str, CaptureReleaseRefusal>
where
    Read: Fn(CaptureReleaseRead<'a, A>) -> CaptureReleaseValue<'a, A>,
{
    use CaptureReleaseRefusal as Refusal;
    if !capture_keys_known(hold_keys, CaptureKeySet::Hold) {
        return Err(Refusal::HoldKeys);
    }
    macro_rules! observe {
        ($request:expr) => {{
            let request = $request;
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(capture_release_answer_at(read, request));
            }
            let value = read(request);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let answer = capture_release_value(read, request);
                assert(read.ensures((request,), answer));
                assert(same_capture_release_value(value, answer));
            }
            value
        }};
    }
    let CaptureReleaseValue::Authority(authority) = observe!(CaptureReleaseRead::Authority) else {
        return Err(Refusal::Authority);
    };
    let CaptureReleaseValue::Integer(Some(generation)) =
        observe!(CaptureReleaseRead::Generation(authority))
    else {
        return Err(Refusal::GenerationField);
    };
    let operation = match observe!(CaptureReleaseRead::Operation(authority)) {
        CaptureReleaseValue::Text(Some(operation)) if capture_nonempty_text(Some(operation)) => {
            operation
        }
        _ => return Err(Refusal::OperationField),
    };
    let next = match observe!(CaptureReleaseRead::NextAuthority) {
        CaptureReleaseValue::Integer(next) => next,
        _ => None,
    };
    if !valid_release_authority_generation(generation, next) {
        return Err(Refusal::AuthorityGeneration);
    }
    match observe!(CaptureReleaseRead::ExpectedOperation(generation)) {
        CaptureReleaseValue::ExpectedOperation(expected) if operation == expected.as_str() => {}
        _ => return Err(Refusal::Operation),
    }
    if !matches!(
        observe!(CaptureReleaseRead::Timestamp(authority)),
        CaptureReleaseValue::Timestamp(true)
    ) {
        return Err(Refusal::Timestamp);
    }
    match observe!(CaptureReleaseRead::AuthorityKeys(authority)) {
        CaptureReleaseValue::AuthorityKeys(keys) if capture_keys_known(&keys, CaptureKeySet::Authority) => {}
        _ => return Err(Refusal::AuthorityKeys),
    }
    let resume = match observe!(CaptureReleaseRead::ResumeGeneration(authority)) {
        CaptureReleaseValue::Resume(None) => 0,
        CaptureReleaseValue::Resume(Some(Ok(value))) => value,
        _ => return Err(Refusal::ResumeField),
    };
    let resumed = match resume_generation_plan(resume) {
        ResumeGeneration::Initial => None,
        ResumeGeneration::Continuation(generation) => Some(generation),
        ResumeGeneration::Invalid => return Err(Refusal::ResumeGeneration),
    };
    let (actual, expected) = match observe!(CaptureReleaseRead::Token { authority, operation, resumed }) {
        CaptureReleaseValue::Token(actual, expected) if capture_nonempty_text(Some(actual)) => {
            (actual, expected)
        }
        _ => return Err(Refusal::TokenField),
    };
    if !expected_release_token(actual, &expected) {
        return Err(Refusal::TokenMismatch);
    }
    Ok(actual)
}

/// A retained retirement grant has at most 32 integer elements per field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_retirement_array_budget_rule(fields, result)))]
pub fn capture_retirement_array_budget(fields: usize) -> bool {
    fields <= 32
}

#[cfg(test)]
#[path = "capture_validation_tests.rs"]
mod tests;
