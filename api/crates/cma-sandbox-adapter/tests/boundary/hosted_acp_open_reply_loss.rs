use cma_sandbox_adapter::hosted_acp_open_reply_loss::{
    completed_open_allows_claim, open_reply_loss_digest, open_reply_loss_from_claim, OpenReplyLoss,
};

#[test]
fn open_reply_loss_keeps_the_original_digest_proof_and_claim() {
    let digest = String::from("original binding");
    let original = digest.as_ptr();
    let returned = open_reply_loss_digest(Ok::<_, ()>(digest)).unwrap();
    assert_eq!(returned, "original binding");
    assert_eq!(returned.as_ptr(), original);
    assert_eq!(
        open_reply_loss_digest(Err::<String, _>("unavailable")),
        None
    );
    assert!(completed_open_allows_claim(Ok::<u32, ()>(7)));
    assert!(!completed_open_allows_claim(Err::<u32, _>("unconfirmed")));
    assert_eq!(open_reply_loss_from_claim(false), OpenReplyLoss::Keep);
    assert_eq!(open_reply_loss_from_claim(true), OpenReplyLoss::Drop);
}
