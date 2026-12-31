use cma_sandbox_domain::home_recovery::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_resume_notice() {
    proof {
        reveal_strlit("Paused");
        reveal_strlit("");
        reveal_strlit("a\n");
    }
    let absent = resume_notice_valid(None);
    let empty = resume_notice_valid(Some(""));
    let control = resume_notice_valid(Some("a\n"));
    proof {
        assert("a\n"@[1] == '\n');
        assert(control_character("a\n"@[1]));
    }
    assert(absent && !empty && !control); // checks resume_notice_rule with home_recovery_client::check_resume_notice in home_recovery_cases::a_pause_notice_is_a_short_plain_text
}

pub fn check_home_recovery(recorded: &str, attached: Option<&str>, generation: u64, high_water: u64) {
    let valid = home_recovery_valid(recorded, attached, generation, high_water, None);
    let current = home_recovery_valid("home", Some("home"), 4, 4, None);
    let detached = home_recovery_valid("home", None, 4, 4, None);
    let unreserved = home_recovery_valid("home", Some("home"), 5, 4, None);
    let unset = home_recovery_valid("home", Some("home"), 0, 4, None);
    let ghost exact = current && !detached && !unreserved && !unset
        && (valid <==> attached is Some && attached->0@ == recorded@ && generation > 0 && generation <= high_water);
    assert(exact); // checks home_recovery_rule with home_recovery_client::check_home_recovery in home_recovery_cases::a_retained_home_names_its_attachment_and_a_reserved_generation
}

} // verus!
