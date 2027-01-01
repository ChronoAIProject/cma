verus! {

pub open spec fn native_control_redaction_rule<T>(failure: Option<T>, token_bytes: usize, result: Option<T>) -> bool {
    result == if token_bytes == 0 { None } else { failure }
}

pub open spec fn native_control_class_rule(cache: bool, result: RuntimeWorkloadClass) -> bool {
    result == if cache { RuntimeWorkloadClass::Control } else { RuntimeWorkloadClass::Ordinary }
}

}
