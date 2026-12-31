use cma_types::resource_access::has_non_whitespace;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn retained_runtime_version_rule(value: &str, valid: bool) -> bool {
    valid <==> (value.spec_bytes().len() <= 512
        && has_non_whitespace(value@) && !has_control(value@))
}

pub open spec fn has_control(text: Seq<char>) -> bool {
    exists|i: int| 0 <= i < text.len() && {
        let scalar = #[trigger] text[i];
        scalar <= '\u{1f}' || '\u{7f}' <= scalar <= '\u{9f}'
    }
}

}
