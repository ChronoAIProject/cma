use vstd::utf8::encode_utf8;

verus! {

pub closed spec fn volume_scope_text(scope: &HomeVolumeScope) -> Seq<char> {
    scope.0@
}

pub open spec fn volume_scope_view(scope: &HomeVolumeScope, text: &str) -> bool {
    text@ == volume_scope_text(scope)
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


pub open spec fn home_volume_identifier_text(text: Seq<char>) -> bool {
    &&& 1 <= encode_utf8(text).len() <= 256
    &&& (forall |i: int| 0 <= i < text.len() ==> {
        let code = (#[trigger] text[i]) as u32;
        code > 31 && (code < 127 || code > 159)
    })
    &&& text.len() > 0 ==> !text.first().is_whitespace() && !text.last().is_whitespace()
}

pub open spec fn home_volume_validation_result(
    policy: &HomeVolumePolicy,
    allocation: Option<(&str, &str, Option<&HomeVolumeScope>)>,
    refusal: Option<&str>,
) -> bool {
    let seed_matches_mode = if policy.mode is LegacySnapshot {
        home_volume_identifier_text(policy.template_name@)
            && home_volume_identifier_text(policy.template_generation@)
    } else {
        policy.template_name@.len() == 0 && policy.template_generation@.len() == 0
    };
    if !(1 <= policy.capacity_gib <= 1_024
        && home_volume_identifier_text(policy.storage_class@) && seed_matches_mode) {
        refusal matches Some(detail) && detail@ == "home storage policy is invalid"@
    } else {
        match allocation {
            None => refusal is None,
            Some((volume, sandbox, scope)) => {
                let scope_bad = scope matches Some(scope) && !crate::runtime_ledger_maintenance::ledger_hex_sha256_rule(encode_utf8(volume_scope_text(scope)));
                if scope_bad {
                    refusal matches Some(detail) && detail@ == "home provider scope is invalid"@
                } else if !volume_identifier_rule(volume) || !volume_identifier_rule(sandbox) {
                    refusal matches Some(detail) && detail@ == "home allocation lineage is invalid"@
                } else {
                    refusal is None
                }
            },
        }
    }
}


pub open spec fn home_native_layout_result(mode: HomeVolumeMode, native: bool) -> bool {
    native <==> mode is NativeVctEmptyV1 || mode is NativeVctFullHomeV2
}

}
