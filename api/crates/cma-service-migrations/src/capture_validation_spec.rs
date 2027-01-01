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

pub open spec fn capture_retirement_array_budget_rule(fields: usize, result: bool) -> bool {
    !result <==> fields > 32
}

}
