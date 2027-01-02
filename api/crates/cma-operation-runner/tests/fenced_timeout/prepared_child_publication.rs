use cma_operation_runner::fenced_timeout::prepared_child_publication_rules::{
    prepared_agent_profile, prepared_attachment, PreparedAgentProfile, PreparedAgentProfileStep,
    PreparedAttachmentInput,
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

#[test]
fn prepared_agent_profile_checks_a_replacements_digest_before_refusal() {
    use PreparedAgentProfile::{Digest, Snapshot};
    use PreparedAgentProfileStep::{CheckDigest, Conflict, Corrupt, ReadAgent};

    let same = |admitted: &u64, retained: &u64| admitted == retained;
    assert_eq!(
        prepared_agent_profile(
            Snapshot {
                admitted: &17,
                retained: &17
            },
            same
        ),
        ReadAgent
    );
    assert_eq!(
        prepared_agent_profile(
            Snapshot {
                admitted: &17,
                retained: &18
            },
            same
        ),
        CheckDigest
    );

    let never_compare = |_: &u64, _: &u64| panic!("a digest observation has no profile pair");
    assert_eq!(
        prepared_agent_profile(
            Digest {
                recorded: "digest",
                computed: "digest"
            },
            never_compare
        ),
        Conflict
    );
    assert_eq!(
        prepared_agent_profile(
            Digest {
                recorded: "digest",
                computed: "other"
            },
            never_compare
        ),
        Corrupt
    );
}
