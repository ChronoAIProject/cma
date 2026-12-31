use crate::enforcement::{lowercase_hex, same_bytes};

verus! {

pub open spec fn control_token_format_rule(value: Seq<u8>, valid: bool) -> bool {
    &&& (valid ==> lowercase_hex(value, 64))
    &&& (lowercase_hex(value, 64) ==> valid)
}

pub open spec fn control_exempt_path_rule(path: Seq<u8>, exempt: bool) -> bool {
    let allowed = same_bytes(path, b"/livez"@)
        || same_bytes(path, b"/ready"@)
        || same_bytes(path, b"/readyz"@);
    &&& (allowed ==> exempt)
    &&& (exempt ==> allowed)
}

pub open spec fn single_control_token_rule<'a>(
    first: Option<&'a [u8]>, repeated: bool, selected: Option<&'a [u8]>,
) -> bool {
    &&& (selected is Some <==> first is Some && !repeated)
    &&& (selected is Some ==> selected == first)
}

}
