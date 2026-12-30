verus! {

pub open spec fn inspection_refusal_rule(refused: InspectionOwner<'_>, admitted: InspectionOwner<'_>, observed_runtime: &str, bound_runtime: Option<&str>, result: bool) -> bool {
    let authorized = (admitted.agent@, admitted.member@, admitted.epoch, admitted.protocol);
    let returned = (refused.agent@, refused.member@, refused.epoch, refused.protocol);
    result == (returned == authorized && bound_runtime.is_some() && bound_runtime.unwrap()@ == observed_runtime@)
}

pub open spec fn inspection_start_exception_rule(starting: bool, transient: bool, result: bool) -> bool {
    result == ((starting, transient) != (true, true))
}

}
