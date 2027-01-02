use cma_sandbox_domain::lease::startup_open_receipt::{
    startup_open_receipt_step, StartupOpenReceipt, StartupOpenReceiptStep::*,
};

#[test]
fn startup_open_receipt_keeps_the_original_fence_and_order() {
    let exact = StartupOpenReceipt {
        authority_fence: 9,
        originating_fence: 7,
        runtime_generation: 11,
        operation: "admitted",
        conversation: "ready",
        effect_key: "open",
        digest: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    };
    assert_eq!(
        startup_open_receipt_step(exact, None, Some("open")),
        ReadTime
    );
    assert_eq!(
        startup_open_receipt_step(exact, Some(None), Some("open")),
        Refused
    );
    assert_eq!(
        startup_open_receipt_step(exact, Some(Some(0)), None),
        ReadKey
    );
    assert_eq!(
        startup_open_receipt_step(exact, Some(Some(0)), Some("open")),
        Accepted
    );
    assert_eq!(
        startup_open_receipt_step(exact, Some(Some(0)), Some("foreign")),
        Refused
    );
    for invalid in [
        StartupOpenReceipt {
            authority_fence: 6,
            ..exact
        },
        StartupOpenReceipt {
            originating_fence: 0,
            ..exact
        },
        StartupOpenReceipt {
            runtime_generation: 0,
            ..exact
        },
        StartupOpenReceipt {
            digest: "A123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            ..exact
        },
        StartupOpenReceipt {
            digest: "0123",
            ..exact
        },
        StartupOpenReceipt {
            operation: "\u{2003}",
            ..exact
        },
        StartupOpenReceipt {
            conversation: "\t",
            ..exact
        },
    ] {
        assert_eq!(
            startup_open_receipt_step(invalid, Some(Some(0)), Some("open")),
            Refused
        );
    }
}
