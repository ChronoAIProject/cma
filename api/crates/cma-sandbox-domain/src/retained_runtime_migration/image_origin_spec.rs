verus! {

pub open spec fn runtime_image_origin_equality_rule(
    current: Option<SandboxRuntimeImageOrigin>,
    next: Option<SandboxRuntimeImageOrigin>,
    equal: bool,
) -> bool {
    equal == (current == next)
}

} // verus!
