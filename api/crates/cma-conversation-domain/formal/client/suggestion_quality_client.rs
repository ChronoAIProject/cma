use cma_conversation_domain::suggestion_quality::{suggestion_count_fits, suggestion_output_fits};

verus! {

pub fn check_suggestion_output(output: &str, at_limit: &str, over_limit: &str)
    requires at_limit.spec_bytes().len() == 4096, over_limit.spec_bytes().len() == 4097,
{
    let fits = suggestion_output_fits(output);
    let exact = suggestion_output_fits(at_limit);
    let excess = suggestion_output_fits(over_limit);
    let empty = suggestion_output_fits("");
    proof {
        reveal_strlit("");
        assert(""@ =~= Seq::<char>::empty());
        assert(vstd::utf8::encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
    }
    assert(fits == (output.spec_bytes().len() < 4097) && exact && !excess && empty); // checks suggestion_output_rule with check_suggestion_output in suggestion_quality::suggestion_output_uses_the_utf8_byte_limit
}

pub fn check_suggestion_count(count: usize) {
    let fits = suggestion_count_fits(count);
    let empty = suggestion_count_fits(0);
    let limit = suggestion_count_fits(3);
    let excess = suggestion_count_fits(4);
    assert(fits == (count <= 3) && empty && limit && !excess); // checks suggestion_count_rule with check_suggestion_count in suggestion_quality::suggestion_decoder_limits_count_before_filtering
}

} // verus!
