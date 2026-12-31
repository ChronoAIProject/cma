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

} // verus!
