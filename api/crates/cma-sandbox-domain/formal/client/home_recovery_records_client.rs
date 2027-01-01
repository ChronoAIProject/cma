use cma_sandbox_domain::home_recovery_records::{SandboxHomeRecovery, SandboxRecoveryPause};
use vstd::prelude::*;

verus! {

pub fn check_home_recovery_source(identity: String, other: &str, generation: u64) {
    let record = SandboxHomeRecovery {
        home_identity: identity,
        source_generation: generation,
        resume_pause: None,
    };
    let exact = record.source_matches(record.home_identity.as_str());
    let compared = record.source_matches(other);
    assert(exact == (generation > 0) && compared == (record.home_identity@ == other@ && generation > 0)); // checks home_recovery_source_matches with home_recovery_records_client::check_home_recovery_source in home_recovery_records::retained_recovery_binds_home_generation_and_pause
}

pub fn check_home_recovery_position(identity: String, invalid_notice: String) {
    proof {
        reveal_strlit("");
    }
    let record = SandboxHomeRecovery {
        home_identity: identity,
        source_generation: 8,
        resume_pause: Some(SandboxRecoveryPause { notice: None }),
    };
    let current = record.position_is_valid(8);
    let future = record.position_is_valid(7);
    let other = SandboxHomeRecovery {
        home_identity: record.home_identity,
        source_generation: 8,
        resume_pause: Some(SandboxRecoveryPause { notice: Some(invalid_notice) }),
    };
    let notice_ok = other.position_is_valid(8);
    assert(current && !future && (other.resume_pause->0.notice->0@ == ""@ ==> !notice_ok)); // checks home_recovery_position_valid with home_recovery_records_client::check_home_recovery_position in home_recovery_records::retained_recovery_binds_home_generation_and_pause
}

}
