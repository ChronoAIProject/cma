use vstd::utf8::encode_utf8;

verus! {

pub closed spec fn volume_scope_text(scope: &HomeVolumeScope) -> Seq<char> {
    scope.0@
}

pub open spec fn volume_scope_view(scope: &HomeVolumeScope, result: &str) -> bool {
    result@ == volume_scope_text(scope)
}

pub open spec fn volume_identifier_rule(value: &str) -> bool {
    let text = value@;
    &&& 1 <= encode_utf8(text).len() <= 256
    &&& (forall |i: int| 0 <= i < text.len() ==> {
        let code = (#[trigger] text[i]) as u32;
        code > 31 && (code < 127 || code > 159)
    })
    &&& text.len() > 0 ==> !text.first().is_whitespace() && !text.last().is_whitespace()
}

}
