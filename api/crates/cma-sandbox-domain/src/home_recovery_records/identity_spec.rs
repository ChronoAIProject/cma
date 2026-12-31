use cma_types::resource_access::has_non_whitespace;
use vstd::utf8::encode_utf8;

use crate::runtime_update_records::has_control;

verus! {

pub open spec fn home_recovery_source_matches(
    recovery: &SandboxHomeRecovery,
    observed_identity: &str,
    valid: bool,
) -> bool {
    valid <==> (recovery.home_identity@ == observed_identity@ && recovery.source_generation > 0)
}

pub open spec fn home_recovery_position_valid(
    recovery: &SandboxHomeRecovery,
    high_water: u64,
    valid: bool,
) -> bool {
    let has_valid_notice = match recovery.resume_pause {
        Some(pause) => match &pause.notice {
            Some(notice) => encode_utf8(notice@).len() <= 512
                && has_non_whitespace(notice@) && !has_control(notice@),
            None => true,
        },
        None => true,
    };
    valid <==> (recovery.source_generation <= high_water && has_valid_notice)
}

}
