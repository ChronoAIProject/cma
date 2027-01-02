use super::{claim_fence, claim_identity};

#[test]
fn claim_tokens_keep_original_holder_and_fence() {
    for (token, holder, fence) in [
        ("claim:holder:1", "holder", 1_i64),
        ("claim:é:owner:+00042", "é:owner", 42),
        ("claim:::1", ":", 1),
        ("claim: :2", " ", 2),
        ("claim:holder:9223372036854775807", "holder", i64::MAX),
    ] {
        assert_eq!(claim_identity(token), Some((holder, fence)), "{token:?}");
        assert_eq!(claim_fence(token), Some(fence as u64), "{token:?}");
    }
    for token in [
        "",
        "claims:holder:1",
        "claim:holder",
        "claim::1",
        "claim:h:",
        "claim:h:+",
        "claim:h:-1",
        "claim:h:0",
        "claim:h:-0",
        "claim:h:+0",
        "claim:h: 1",
        "claim:h:1 ",
        "claim:h:１",
        "claim:h:9223372036854775808",
        "claim:h:18446744073709551616",
    ] {
        assert_eq!(claim_identity(token), None, "{token:?}");
        assert_eq!(claim_fence(token), None, "{token:?}");
    }
}

#[test]
fn claim_decimal_has_no_artificial_length_limit() {
    let token = format!("claim:h:+{}7", "0".repeat(512));
    assert_eq!(claim_identity(&token), Some(("h", 7)));
    assert_eq!(claim_fence(&token), Some(7));
}
