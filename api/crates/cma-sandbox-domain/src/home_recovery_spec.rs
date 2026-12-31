use cma_types::resource_access::has_non_whitespace;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn control_character(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn has_control_character(text: Seq<char>) -> bool {
    exists|i: int| 0 <= i < text.len() && control_character(#[trigger] text[i])
}

pub open spec fn resume_notice_rule(notice: Option<&str>, valid: bool) -> bool {
    valid <==> match notice {
        None => true,
        Some(text) => has_non_whitespace(text@) && vstd::utf8::encode_utf8(text@).len() <= 512 && !has_control_character(text@),
    }
}

pub open spec fn home_recovery_rule(
    recorded: &str, attached: Option<&str>, source_generation: u64, high_water: u64, notice: Option<&str>, valid: bool,
) -> bool {
    valid <==> {
        &&& attached matches Some(present) && present@ == recorded@
        &&& 1 <= source_generation <= high_water
        &&& resume_notice_rule(notice, true)
    }
}

pub open spec fn retained_runtime_rule<T>(current: Option<T>, suspended: Option<T>, retained: Option<T>) -> bool {
    match current {
        Some(_) => retained == current,
        None => retained == suspended,
    }
}

#[verifier::prophetic]
pub open spec fn revive_home_rule<L, H, F: FnOnce(L, L) -> bool, G: FnOnce(H, H) -> bool>(
    kind: MajorOpKind, phase: OpExecPhase, lease: (Option<L>, L), home: (Option<H>, H),
    same_lease: F, same_home: G, held: bool,
) -> bool {
    let present = kind is ReviveSandbox && phase is Executing && lease.0 is Some && home.0 is Some;
    &&& held ==> present && same_lease.ensures((lease.0->0, lease.1), true)
        && same_home.ensures((home.0->0, home.1), true)
    &&& !held ==> !present || same_lease.ensures((lease.0->0, lease.1), false)
        || same_home.ensures((home.0->0, home.1), false)
}

} // verus!
