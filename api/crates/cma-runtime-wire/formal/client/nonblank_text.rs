use cma_runtime_wire::has_non_whitespace;
use vstd::prelude::*;

verus! {

pub fn check_nonblank_text(value: &str) {
    proof {
        reveal_strlit("");
        reveal_strlit("m");
        assert(""@.len() == 0);
        assert("m"@.len() == 1 && "m"@[0] == 'm' && !'m'.is_whitespace());
    }
    let blank = has_non_whitespace("");
    assert(!blank); // checks nonblank_text_rule with nonblank_text::check_nonblank_text in sandbox_owner::nonblank_text_uses_unicode_whitespace
    let nonblank = has_non_whitespace("m");
    assert(nonblank);
    let result = has_non_whitespace(value);
    let ghost text = value@;
    assert(!result <==> forall |i: int| 0 <= i < text.len() ==> (#[trigger] text[i]).is_whitespace());
}

}
