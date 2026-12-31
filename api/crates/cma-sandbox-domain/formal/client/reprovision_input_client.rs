use cma_sandbox_domain::binding::reprovision::{bounded_id, unix_seconds};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_preparation_id(value: &str) {
    let result = bounded_id(value);
    let empty = bounded_id("");
    proof { reveal_strlit(""); }
    assert((result ==> 0 < value.spec_bytes().len() <= 512) && !empty); // checks preparation_id_rule with reprovision_input_client::check_preparation_id in reprovision_inputs::preparation_identifier_keeps_the_policy_alphabet_and_byte_limit
}

pub fn check_preparation_stamp(last: &str)
    requires last.spec_bytes() == seq![57u8,57,57,57,45,49,50,45,51,49,84,50,51,58,53,57,58,53,57,90],
{
    let expected = unix_seconds(last);
    assert(expected == Some(253402300799i64)); // checks preparation_stamp_rule with reprovision_input_client::check_preparation_stamp in reprovision_inputs::preparation_timestamp_uses_exact_signed_utc_seconds
}

}
