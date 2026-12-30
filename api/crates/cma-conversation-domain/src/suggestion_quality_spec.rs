use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn suggestion_output_rule(output: &str, fits: bool) -> bool {
    fits <==> output.spec_bytes().len() <= 4096
}

pub open spec fn suggestion_count_rule(count: usize, fits: bool) -> bool {
    fits <==> count < 4
}

} // verus!
