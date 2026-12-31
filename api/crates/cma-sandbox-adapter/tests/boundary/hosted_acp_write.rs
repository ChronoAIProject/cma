use cma_sandbox_adapter::{
    hosted_acp_write::{encode_legacy_acp_frame, FrameEncodingRefusal},
    hosted_acp_write_policy::{
        acp_write_route, first_acp_retirement, legacy_acp_frame_capacity, retired_acp_prompt,
        AcpWriteRoute, RetiredAcpWrite,
    },
};
use serde_json::{json, Value};

#[test]
fn write_and_retirement_follow_the_original_observations() {
    use AcpWriteRoute::*;
    for (retired, admitted, expected) in [
        (true, Some(&"allowance"), Retired),
        (true, None, Retired),
        (false, Some(&"allowance"), Admitted),
        (false, None, Legacy),
    ] {
        assert_eq!(acp_write_route(retired, admitted), expected);
    }
    assert!(first_acp_retirement(false));
    assert!(!first_acp_retirement(true));
    assert_eq!(retired_acp_prompt(true), RetiredAcpWrite::PromptNotWritten);
    assert_eq!(retired_acp_prompt(false), RetiredAcpWrite::Unavailable);
}

#[test]
fn legacy_acp_write_keeps_exact_lane_payload_and_limit() {
    let encoded = encode_legacy_acp_frame(&json!({"method":"fixture/send"})).unwrap();
    assert_eq!(encoded, b"\x02{\"method\":\"fixture/send\"}");
    assert_eq!(legacy_acp_frame_capacity(0), Some(1));
    assert_eq!(legacy_acp_frame_capacity(4_194_304), Some(4_194_305));
    assert_eq!(legacy_acp_frame_capacity(4_194_305), None);
    assert_eq!(legacy_acp_frame_capacity(usize::MAX), None);
    let limit = Value::String("a".repeat(4_194_302));
    assert_eq!(encode_legacy_acp_frame(&limit).unwrap().len(), 4_194_305);
    let oversized = Value::String("a".repeat(4_194_303));
    assert_eq!(
        encode_legacy_acp_frame(&oversized),
        Err(FrameEncodingRefusal::TooLarge)
    );
}
