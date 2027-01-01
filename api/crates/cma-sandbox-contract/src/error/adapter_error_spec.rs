verus! {

#[verifier::prophetic]
pub open spec fn decoded_fence_unique<F: FnOnce() -> Option<u64>>(read_fence: F) -> bool {
    forall |left: Option<u64>, right: Option<u64>|
        read_fence.ensures((), left) && read_fence.ensures((), right) ==> left == right
}

#[verifier::prophetic]
pub open spec fn stale_fence_conflict_rule<F: FnOnce() -> Option<u64>>(
    status: u16,
    read_fence: F,
    result: Option<AdapterError>,
) -> bool {
    if status != 409 {
        result is None
    } else {
        exists |decoded: Option<u64>| #[trigger] read_fence.ensures((), decoded)
            && match decoded {
                Some(fence) => result matches Some(AdapterError::StaleFence { current_fence })
                    && current_fence == fence,
                None => result is None,
            }
    }
}

pub open spec fn native_pool_binding_hold_rule(error: &AdapterError, result: bool) -> bool {
    result <==> (error is NativePoolConfigurationDrift || error is NativePoolDefinitionAbsent)
}

pub open spec fn native_home_identity_refusal_rule(error: &AdapterError, result: bool) -> bool {
    result <==> (error matches AdapterError::Rejected(detail)
        && detail@ == "native home identity changed or disappeared"@)
}

pub open spec fn adapter_runtime_loss_rule(error: &AdapterError, result: bool) -> bool {
    result <==> (error is Unavailable || error is RuntimeStartupHold)
}

#[verifier::external_type_specification]
pub struct CheckedNativeClaimGuardReason(NativeClaimGuardReason);

#[verifier::external_type_specification]
pub struct CheckedRuntimeContractMismatch(RuntimeContractMismatch);

#[verifier::external_type_specification]
pub struct CheckedWireValueError(WireValueError);

pub open spec fn adapter_error_context_rule(error: &AdapterError, result: &ContextApplication) -> bool {
    match error {
        AdapterError::PromptNotWritten(message) =>
            result matches ContextApplication::Format(category, original)
            && *category == ContextCategory::PromptNotWritten && original@ == message@,
        AdapterError::InputAuthorityUnavailable(message) =>
            result matches ContextApplication::Format(category, original)
            && *category == ContextCategory::InputAuthorityUnavailable && original@ == message@,
        AdapterError::Unavailable(message) =>
            result matches ContextApplication::Format(category, original)
            && *category == ContextCategory::Unavailable && original@ == message@,
        AdapterError::Rejected(message) =>
            result matches ContextApplication::Format(category, original)
            && *category == ContextCategory::Rejected && original@ == message@,
        AdapterError::OperationIdentityConflict(message) =>
            result matches ContextApplication::Format(category, original)
            && *category == ContextCategory::OperationIdentityConflict && original@ == message@,
        AdapterError::RuntimeLedgerHold(message) =>
            result matches ContextApplication::Format(category, original)
            && *category == ContextCategory::RuntimeLedgerHold && original@ == message@,
        AdapterError::AtCapacity(message) =>
            result matches ContextApplication::Format(category, original)
            && *category == ContextCategory::AtCapacity && original@ == message@,
        AdapterError::Unsupported(message) =>
            result matches ContextApplication::Format(category, original)
            && *category == ContextCategory::Unsupported && original@ == message@,
        _ => result matches ContextApplication::Unchanged(original) && original == error,
    }
}

pub open spec fn adapter_context_message_rule(category: ContextCategory, input: &String, result: &AdapterError) -> bool {
    match category {
        ContextCategory::PromptNotWritten =>
            result matches AdapterError::PromptNotWritten(message) && message@ == input@,
        ContextCategory::InputAuthorityUnavailable =>
            result matches AdapterError::InputAuthorityUnavailable(message) && message@ == input@,
        ContextCategory::Unavailable =>
            result matches AdapterError::Unavailable(message) && message@ == input@,
        ContextCategory::Rejected =>
            result matches AdapterError::Rejected(message) && message@ == input@,
        ContextCategory::OperationIdentityConflict =>
            result matches AdapterError::OperationIdentityConflict(message) && message@ == input@,
        ContextCategory::RuntimeLedgerHold =>
            result matches AdapterError::RuntimeLedgerHold(message) && message@ == input@,
        ContextCategory::AtCapacity =>
            result matches AdapterError::AtCapacity(message) && message@ == input@,
        ContextCategory::Unsupported =>
            result matches AdapterError::Unsupported(message) && message@ == input@,
    }
}

pub open spec fn wire_value_error_conversion_rule(error: &WireValueError, result: &AdapterError) -> bool {
    match error {
        WireValueError::Rejected(detail) => result matches AdapterError::Rejected(message) && message@ == detail@,
        WireValueError::Unavailable(detail) => result matches AdapterError::Unavailable(message) && message@ == detail@,
    }
}

}
