verus! {

pub open spec fn endpoint_length_rule(bytes: usize, result: bool) -> bool {
    result <==> 1 <= bytes <= 2_048
}

pub open spec fn endpoint_mode_rule(mode: EndpointMode, result: bool) -> bool {
    result <==> !(mode is Unsupported)
}

} // verus!
