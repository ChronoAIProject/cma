use cma_core_store::agent_log_codec::key::{agent_log_key, decimal_representation, header_matches};
use vstd::prelude::*;

verus! {

fn log_decimal_appends_twenty_digits_after_the_entire_prefix() {
    proof {
        reveal_strlit("agt_example");
        reveal_strlit("agt_example:");
    }
    let key = agent_log_key("agt_example", 10);
    assert(key@.len() == 32 && key@.take(12) =~= "agt_example:"@); // checks agent_log_decimal_append_rule with log_decimal_appends_twenty_digits_after_the_entire_prefix in agent_log_codec_key::log_key_keeps_twenty_digits_and_the_original_agent_id
}

fn log_key_encodes_a_durable_coordinate() {
    proof {
        reveal_strlit("agt_example");
        reveal_strlit("18446744073709551615");
        reveal_strlit("agt_example:18446744073709551615");
    }
    let key = agent_log_key("agt_example", u64::MAX);
    assert(decimal_representation(u64::MAX, 20) == "18446744073709551615"@) by (compute);
    assert(key@ =~= "agt_example:18446744073709551615"@); // checks agent_log_key_rule with log_key_encodes_a_durable_coordinate in agent_log_codec_key::log_key_keeps_twenty_digits_and_the_original_agent_id
}

fn log_header_requires_the_exact_three_mirrors() {
    proof {
        reveal_strlit("agt_example");
        reveal_strlit("agt_other");
        reveal_strlit("00000000000000000010");
        reveal_strlit("agt_example:00000000000000000010");
        reveal_strlit("agt_example:00000000000000000011");
    }
    assert(decimal_representation(10, 20) == "00000000000000000010"@) by (compute);
    assert("agt_example"@.push(':') + "00000000000000000010"@ =~= "agt_example:00000000000000000010"@);
    assert("agt_example:00000000000000000010"@[31] != "agt_example:00000000000000000011"@[31]);
    assert("agt_example"@.len() != "agt_other"@.len());
    let accepted = header_matches("agt_example", 10, Some("agt_example:00000000000000000010"),
                                  Some("agt_example"), Some(10));
    let different_id = header_matches("agt_example", 10, Some("agt_example:00000000000000000011"),
                                      Some("agt_example"), Some(10));
    let different_agent = header_matches("agt_example", 10, Some("agt_example:00000000000000000010"),
                                         Some("agt_other"), Some(10));
    let different_seq = header_matches("agt_example", 10, Some("agt_example:00000000000000000010"),
                                       Some("agt_example"), Some(11));
    let absent_seq = header_matches("agt_example", 10, Some("agt_example:00000000000000000010"),
                                    Some("agt_example"), None);
    assert(accepted && !different_id && !different_agent && !different_seq && !absent_seq); // checks agent_log_mirror_rule with log_header_requires_the_exact_three_mirrors in agent_log_codec_key::log_record_requires_every_mirrored_field_with_its_stored_type
}

}
