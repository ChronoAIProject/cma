use cma_sandbox_domain::agent_skill_records::reference::{
    valid_live_skill_id, valid_live_skill_reference, valid_live_skill_version,
};
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_live_skill_id() {
    let reserved = valid_live_skill_id("nyxid");
    let accepted = valid_live_skill_id("-");
    proof {
        reveal_strlit("nyxid");
        reveal_strlit("-");
        reveal_strlit("ornn-agent-manual-cli");
        is_ascii_spec_bytes("-");
        assert("-".spec_bytes() =~= seq![45u8]);
    }
    assert(accepted && !reserved); // checks live_skill_id_rule with skill_reference_client::check_live_skill_id in skill_material::skill_reference_keeps_reserved_ids_and_exact_versions
}

pub fn check_live_skill_version() {
    let absent = valid_live_skill_version(None);
    let accepted = valid_live_skill_version(Some("v"));
    proof {
        reveal_strlit("v");
        is_ascii_spec_bytes("v");
    }
    assert(accepted && !absent); // checks live_skill_version_rule with skill_reference_client::check_live_skill_version in skill_material::skill_reference_keeps_reserved_ids_and_exact_versions
}

pub fn check_live_skill_reference() {
    let accepted = valid_live_skill_reference("x", Some("v"));
    let reserved_prefix = valid_live_skill_reference(".", Some("v"));
    proof {
        reveal_strlit("x");
        reveal_strlit("v");
        reveal_strlit(".");
        reveal_strlit("nyxid");
        reveal_strlit("ornn-agent-manual-cli");
        is_ascii_spec_bytes("x");
        is_ascii_spec_bytes("v");
        is_ascii_spec_bytes(".");
        assert("x".spec_bytes() =~= seq![120u8]);
        assert(".".spec_bytes() =~= seq![46u8]);
    }
    assert(accepted && !reserved_prefix); // checks live_skill_reference_rule with skill_reference_client::check_live_skill_reference in skill_material::skill_reference_keeps_reserved_ids_and_exact_versions
}

}
