verus! {

pub open spec fn metadata_reply_rule(
    status: u16, flavor: Option<&str>, length: Option<u64>, accepted: bool,
) -> bool {
    accepted == (200 <= status < 300
        && flavor is Some && flavor->Some_0@ == "Google"@
        && (length is None || length->Some_0 <= 65_536))
}

pub open spec fn metadata_chunk_rule(retained: usize, incoming: usize, fits: bool) -> bool {
    fits == (retained as int + incoming as int <= 65_536)
}

pub open spec fn metadata_token_byte_allowed(byte: u8) -> bool {
    33 <= byte < 127 || 128 <= byte
}

pub open spec fn metadata_token_rule(
    kind: &str, expires: u64, token: Seq<u8>, accepted: bool,
) -> bool {
    accepted == (kind@ == "Bearer"@ && 60 < expires <= 86_400
        && 1 <= token.len() <= 16_384
        && (forall |i: int| 0 <= i < token.len() ==> metadata_token_byte_allowed(#[trigger] token[i])))
}

pub open spec fn metadata_folded_byte(byte: u8) -> int {
    if 65 <= byte <= 90 { byte as int + 32 } else { byte as int }
}

pub open spec fn metadata_ascii_fold_rule(byte: u8, result: u8) -> bool {
    result as int == metadata_folded_byte(byte)
}

pub open spec fn metadata_bytes_equal(left: u8, right: u8, fold_ascii: bool) -> bool {
    if fold_ascii {
        metadata_folded_byte(left) == metadata_folded_byte(right)
    } else {
        left == right
    }
}

pub open spec fn metadata_components_equal(
    received: Option<&[u8]>, expected: Option<&[u8]>, fold_ascii: bool,
) -> bool {
    match (received, expected) {
        (None, _) => true,
        (Some(left), Some(right)) => left@.len() == right@.len()
            && forall |i: int| 0 <= i < left@.len() ==>
                metadata_bytes_equal(#[trigger] left@[i], right@[i], fold_ascii),
        _ => false,
    }
}

pub open spec fn metadata_component_rule(
    received: Option<&[u8]>, expected: Option<&[u8]>, fold_ascii: bool, result: bool,
) -> bool {
    result == metadata_components_equal(received, expected, fold_ascii)
}

pub open spec fn metadata_target_rule(
    authority: Option<&[u8]>, scheme: Option<&[u8]>, host: Option<&[u8]>,
    target_authority: Option<&[u8]>, target_scheme: Option<&[u8]>, accepted: bool,
) -> bool {
    accepted == (metadata_components_equal(authority, target_authority, true)
        && metadata_components_equal(scheme, target_scheme, true)
        && metadata_components_equal(host, target_authority, false))
}

pub open spec fn metadata_freshness_rule(observed: Ordering, fresh: bool) -> bool {
    fresh == (observed is Less)
}

pub open spec fn metadata_refresh_delay_rule(lease: u64, delay: Option<u64>) -> bool {
    match delay {
        Some(seconds) => 60 < lease <= 86_400 && seconds as int == lease as int - 60,
        None => lease <= 60 || lease > 86_400,
    }
}

}
