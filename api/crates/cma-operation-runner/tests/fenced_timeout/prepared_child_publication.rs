use cma_operation_runner::fenced_timeout::prepared_child_publication_rules::{
    prepared_attachment, PreparedAttachmentInput,
};

#[test]
fn prepared_attachment_keeps_original_receiver_fields_and_signed_widths() {
    let max = i64::MAX as u64;
    let stream = 19u128;
    let input = |bound_generation, boot, authority| PreparedAttachmentInput {
        runtime: "runtime",
        bound_generation,
        boot,
        operation: "original",
        authority,
        conversation: "conversation",
        stream: &stream,
    };

    let plan = prepared_attachment(Some(input(Some(max), Some("boot"), max)), Some(max)).unwrap();
    assert_eq!(plan.runtime, "runtime");
    assert_eq!(plan.generation, i64::MAX);
    assert_eq!(plan.boot, "boot");
    assert_eq!(plan.operation, "original");
    assert_eq!(plan.authority, i64::MAX);
    assert_eq!(plan.conversation, "conversation");
    assert!(std::ptr::eq(plan.stream, &stream));

    assert!(prepared_attachment::<u128>(None, Some(7)).is_none());
    for (bound, boot, authority, generation) in [
        (Some(7), Some("boot"), 1, None),
        (Some(0), Some("boot"), 1, Some(0)),
        (Some(6), Some("boot"), 1, Some(7)),
        (None, Some("boot"), 1, Some(7)),
        (Some(7), None, 1, Some(7)),
        (Some(max + 1), Some("boot"), 1, Some(max + 1)),
        (Some(7), Some("boot"), max + 1, Some(7)),
    ] {
        assert!(prepared_attachment(Some(input(bound, boot, authority)), generation).is_none());
    }
}
