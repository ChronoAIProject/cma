use layer2_core::sandbox::channel_usage::{
    retained_channel_identifier, retained_channel_reference, ChannelBindingIdentity,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_retained_channel_identifier(value: &str) {
    let actual = retained_channel_identifier(value);
    let accepted = retained_channel_identifier("Az0_-.:");
    let empty = retained_channel_identifier("");
    let path = retained_channel_identifier("a/b");
    proof {
        reveal_strlit("Az0_-.:");
        reveal_strlit("");
        reveal_strlit("a/b");
        assert(vstd::string::is_ascii("Az0_-.:"));
        assert(vstd::string::is_ascii(""));
        assert(vstd::string::is_ascii("a/b"));
        vstd::string::is_ascii_spec_bytes("Az0_-.:");
        vstd::string::is_ascii_spec_bytes("");
        vstd::string::is_ascii_spec_bytes("a/b");
    }
    assert((actual == (1 <= value.spec_bytes().len() <= 128
        && forall |i: int| 0 <= i < value.spec_bytes().len() ==> {
            let byte = #[trigger] value.spec_bytes()[i];
            48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
                || byte == 45 || byte == 46 || byte == 58 || byte == 95
        }))
        && accepted && !empty && !path); // checks retained_channel_identifier_rule with check_retained_channel_identifier in sandbox::store::memory::agent_admission_tests::channel_usage::channel_reference_validation_preserves_the_exact_wire_bounds
}

pub fn check_retained_channel_reference(generation: u64, previous: Option<&str>) {
    let base = ChannelBindingIdentity {
        binding: "b", bridge: "bridge", partition: "partition", generation, previous,
    };
    let actual = retained_channel_reference(base);
    let first = retained_channel_reference(ChannelBindingIdentity { generation: 1, previous: None, ..base });
    let missing = retained_channel_reference(ChannelBindingIdentity { generation: 2, previous: None, ..base });
    let last = retained_channel_reference(ChannelBindingIdentity {
        generation: i64::MAX as u64, previous: Some("a"), ..base
    });
    let reused = retained_channel_reference(ChannelBindingIdentity {
        generation: 2, previous: Some("b"), ..base
    });
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("bridge");
        reveal_strlit("partition");
        assert(vstd::string::is_ascii("a"));
        assert(vstd::string::is_ascii("b"));
        assert(vstd::string::is_ascii("bridge"));
        assert(vstd::string::is_ascii("partition"));
        vstd::string::is_ascii_spec_bytes("a");
        vstd::string::is_ascii_spec_bytes("b");
        vstd::string::is_ascii_spec_bytes("bridge");
        vstd::string::is_ascii_spec_bytes("partition");
    }
    assert((actual ==> 1 <= generation <= i64::MAX
        && ((generation == 1) == (previous is None))
        && (previous matches Some(id) ==> id@ != "b"@))
        && first && last && !missing && !reused); // checks retained_channel_reference_rule with check_retained_channel_reference in sandbox::store::memory::agent_admission_tests::channel_usage::channel_reference_validation_preserves_the_exact_wire_bounds
}

}
