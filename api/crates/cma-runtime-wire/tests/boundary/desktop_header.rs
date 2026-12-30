use cma_runtime_wire::desktop_ownership::wire::{
    desktop_refusal_state, is_failed_desktop_header, DESKTOP_OWNER_HEADER,
    DESKTOP_RECEIVER_LEASE_MS, DESKTOP_STATE_FAILED, DESKTOP_STATE_HEADER, DESKTOP_STATE_STARTING,
};
use http::{HeaderMap, HeaderName, HeaderValue};

#[test]
fn desktop_attempt_header_requires_one_version_four_uuid() {
    use cma_runtime_wire::desktop_ownership::diagnostics::{from_headers, ATTEMPT_HEADER};

    let mut headers = HeaderMap::new();
    assert_eq!(from_headers(&headers), None);
    for (input, expected) in [
        (
            "d637a4be-005d-4b56-828a-fce47f3b46c6",
            Some(0xd637a4be005d4b56828afce47f3b46c6),
        ),
        (
            "D637A4BE-005D-4B56-828A-FCE47F3B46C6",
            Some(0xd637a4be005d4b56828afce47f3b46c6),
        ),
        ("d637a4be-005d-1b56-828a-fce47f3b46c6", None),
        ("d637a4be005d4b56828afce47f3b46c6", None),
        ("d637a4bg-005d-4b56-828a-fce47f3b46c6", None),
    ] {
        headers.insert(ATTEMPT_HEADER, HeaderValue::from_static(input));
        assert_eq!(
            from_headers(&headers).map(|attempt| attempt.as_u128()),
            expected
        );
    }
    let valid = HeaderValue::from_static("d637a4be-005d-4b56-828a-fce47f3b46c6");
    headers.insert(ATTEMPT_HEADER, valid.clone());
    headers.append(ATTEMPT_HEADER, valid);
    assert_eq!(from_headers(&headers), None);
    headers.insert(ATTEMPT_HEADER, HeaderValue::from_bytes(&[0xff]).unwrap());
    assert_eq!(from_headers(&headers), None);
}

const STATE: &str = "x-cma-desktop-state";

fn assert_desktop_headers(
    fields: &[(&str, &[u8])],
    expected_state: Option<&str>,
    expected_failed: bool,
) {
    let mut headers = HeaderMap::new();
    for (name, value) in fields {
        headers.append(
            HeaderName::from_bytes(name.as_bytes()).unwrap(),
            HeaderValue::from_bytes(value).unwrap(),
        );
    }
    let refusal: fn(&HeaderMap) -> Option<&'static str> = desktop_refusal_state;
    let failed: fn(&HeaderMap) -> bool = is_failed_desktop_header;
    assert_eq!(refusal(&headers), expected_state, "headers: {fields:?}");
    assert_eq!(failed(&headers), expected_failed, "headers: {fields:?}");
}

#[test]
fn desktop_header_constants_keep_exact_wire_values() {
    assert_eq!(DESKTOP_OWNER_HEADER, "x-cma-desktop-owner");
    assert_eq!(DESKTOP_STATE_HEADER, "x-cma-desktop-state");
    assert_eq!(DESKTOP_STATE_FAILED, "failed");
    assert_eq!(DESKTOP_STATE_STARTING, "starting");
    const LEASE_MS: u64 = DESKTOP_RECEIVER_LEASE_MS;
    assert_eq!(LEASE_MS, 10_000);
}

#[test]
fn desktop_header_requires_one_state_field() {
    assert_desktop_headers(&[], None, false);
    assert_desktop_headers(
        &[
            ("x-cma-desktop-owner", b"failed"),
            ("x-cma-desktop-state-extra", b"starting"),
        ],
        None,
        false,
    );
    assert_desktop_headers(
        &[
            ("x-test-extra", b"one"),
            ("X-CmA-Desktop-State", b"failed"),
            ("x-test-extra", b"two"),
        ],
        Some("failed"),
        true,
    );
    assert_desktop_headers(&[(STATE, b"starting")], Some("starting"), false);

    let duplicates: [(&[u8], &[u8]); 10] = [
        (b"failed", b"failed"),
        (b"starting", b"starting"),
        (b"failed", b"starting"),
        (b"starting", b"failed"),
        (b"failed", b"unknown"),
        (b"unknown", b"failed"),
        (b"failed", b""),
        (b"starting", b""),
        (b"failed", b"\xff"),
        (b"\xff", b"starting"),
    ];
    for (first, second) in duplicates {
        assert_desktop_headers(
            &[(STATE, first), ("X-CmA-Desktop-State", second)],
            None,
            false,
        );
    }
    assert_desktop_headers(
        &[(STATE, b"failed"), (STATE, b"starting"), (STATE, b"failed")],
        None,
        false,
    );
}

#[test]
fn desktop_header_classifies_exact_bytes_only() {
    assert_desktop_headers(&[(STATE, b"failed")], Some("failed"), true);
    assert_desktop_headers(&[(STATE, b"starting")], Some("starting"), false);

    let refused: &[&[u8]] = &[
        b"",
        b"unknown",
        b"Failed",
        b"FAILED",
        b"Starting",
        b"STARTING",
        b"faile",
        b"startin",
        b"failedx",
        b"startingx",
        b"xfailed",
        b"xstarting",
        b" failed",
        b"failed ",
        b" starting",
        b"starting ",
        b"failed, starting",
        b"starting, failed",
        b"failed,failed",
        b"\xff",
        b"\xc3\xa9",
    ];
    for &value in refused {
        assert_desktop_headers(&[(STATE, value)], None, false);
    }
    let tokens: [&[u8]; 2] = [b"failed", b"starting"];
    for token in tokens {
        for index in 0..token.len() {
            let replacements = [token[index].to_ascii_uppercase(), b'x', b'X', b' ', 0xff];
            for replacement in replacements {
                let mut changed = token.to_vec();
                changed[index] = replacement;
                assert_desktop_headers(&[(STATE, &changed)], None, false);
            }
        }
    }
}
