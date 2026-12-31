use cma_journey_probe::config::identifier;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_journey_identifier(value: &str) {
    proof {
        reveal_strlit("probe:_-9.v");
        reveal_strlit("..");
        vstd::string::is_ascii_spec_bytes("probe:_-9.v");
        vstd::string::is_ascii_spec_bytes("..");
    }
    let valid = identifier("probe:_-9.v");
    let reserved = identifier("..");
    assert(valid && !reserved); // checks journey_identifier_rule with identifier_client::check_journey_identifier in configuration::initialization_accepts_only_valid_probe_identifiers
    let result = identifier(value);
    assert(result ==> 1 <= value.spec_bytes().len() <= 128);
}

}
