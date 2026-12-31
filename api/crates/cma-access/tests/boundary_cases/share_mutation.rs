use cma_access::share_mutation::{share_lookup_id, share_recipient_fence, ShareRecipientFence};
use cma_sandbox_domain::share_change::ShareChange;
use cma_types::SubjectId;

#[test]
fn share_changes_preserve_mutation_keys_and_recipient_fences() {
    let users = [SubjectId("second".into()), SubjectId("first".into())];
    let redeemer = SubjectId("recipient".into());
    for (wire, lookup, fence) in [
        (
            r#"{"kind":"create","target_org_id":"org","mode":"view"}"#,
            "proposed",
            ShareRecipientFence::None,
        ),
        (
            r#"{"kind":"create_link","audience":{"kind":"users","subjects":["second","first"]},"mode":"view_write","token_sha256":"token"}"#,
            "proposed",
            ShareRecipientFence::Users(&users),
        ),
        (
            r#"{"kind":"create_link","audience":{"kind":"public"},"mode":"view","token_sha256":"token"}"#,
            "proposed",
            ShareRecipientFence::None,
        ),
        (
            r#"{"kind":"create_link","audience":{"kind":"organization","organization_id":"org"},"mode":"view","token_sha256":"token"}"#,
            "proposed",
            ShareRecipientFence::None,
        ),
        (
            r#"{"kind":"redeem_link","share_id":"retained","token_sha256":"token","subject":"recipient"}"#,
            "retained",
            ShareRecipientFence::Redeemer(&redeemer),
        ),
        (
            r#"{"kind":"set_mode","share_id":"retained","mode":"view"}"#,
            "retained",
            ShareRecipientFence::None,
        ),
        (
            r#"{"kind":"revoke","share_id":"retained"}"#,
            "retained",
            ShareRecipientFence::None,
        ),
    ] {
        let change: ShareChange = serde_json::from_str(wire).unwrap();
        assert_eq!(serde_json::to_string(&change).unwrap(), wire);
        assert_eq!(share_lookup_id(&change, "proposed"), lookup);
        assert_eq!(share_recipient_fence(&change), fence);
    }
    assert!(serde_json::from_str::<ShareChange>(
        r#"{"kind":"revoke","share_id":"retained","extra":1}"#
    )
    .is_err());
}
