verus! {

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

}
