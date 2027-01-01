use cma_operation_runner::agent_ownership::{
    lease_operation::LeaseWriteOutcome,
    renewal_settlement::{
        renewal_abort, renewal_join, renewal_readback, renewal_reply, RenewalJoin, RenewalReply,
    },
    OwnershipError,
};

type Outcome = LeaseWriteOutcome<u8, u8, u8>;

#[test]
fn renewal_reply_and_custody_join_keep_distinct_outcomes() {
    let lost = OwnershipError::Unavailable("write reply lost".into());
    let withdrawn = OwnershipError::Unavailable("authority withdrawn".into());
    let invalid = OwnershipError::Invalid("bad reply".into());

    for (outcome, ordinary, custody) in [
        (
            Outcome::Renewed(17),
            RenewalReply::Validate(17),
            RenewalJoin::Reply(RenewalReply::Validate(17)),
        ),
        (
            Outcome::RenewalRefused(OwnershipError::Stale),
            RenewalReply::Failed(OwnershipError::Stale),
            RenewalJoin::Settled,
        ),
        (
            Outcome::RenewalRefused(lost.clone()),
            RenewalReply::Failed(lost.clone()),
            RenewalJoin::Reply(RenewalReply::Failed(lost.clone())),
        ),
        (
            Outcome::NotIssued(withdrawn.clone()),
            RenewalReply::Failed(withdrawn),
            RenewalJoin::Settled,
        ),
        (
            Outcome::Uncertain(lost.clone()),
            RenewalReply::Failed(lost.clone()),
            RenewalJoin::ReadOwner(lost),
        ),
        (
            Outcome::Uncertain(invalid.clone()),
            RenewalReply::Failed(invalid.clone()),
            RenewalJoin::Reply(RenewalReply::Failed(invalid)),
        ),
        (
            Outcome::Acquired {
                started: 4,
                now_ms: 9,
                lease: Some(17),
            },
            RenewalReply::WrongOperation,
            RenewalJoin::Reply(RenewalReply::WrongOperation),
        ),
        (
            Outcome::ReconciledAcquisition(Some(3)),
            RenewalReply::WrongOperation,
            RenewalJoin::Reply(RenewalReply::WrongOperation),
        ),
    ] {
        assert_eq!(renewal_reply(outcome.clone()), ordinary);
        assert_eq!(renewal_join(outcome), custody);
    }
}

#[test]
fn aborted_renewal_keeps_only_the_applicable_receipt_or_error() {
    let lost = OwnershipError::Unavailable("write reply lost".into());
    let invalid = OwnershipError::Invalid("bad reply".into());
    for (outcome, expected) in [
        (None, Ok(None)),
        (Some(Outcome::Renewed(17)), Ok(Some(17))),
        (
            Some(Outcome::RenewalRefused(OwnershipError::Stale)),
            Ok(None),
        ),
        (Some(Outcome::Uncertain(lost.clone())), Ok(None)),
        (Some(Outcome::RenewalRefused(lost)), Ok(None)),
        (Some(Outcome::NotIssued(invalid.clone())), Ok(None)),
        (Some(Outcome::ReconciledAcquisition(Some(3))), Ok(None)),
        (
            Some(Outcome::RenewalRefused(invalid.clone())),
            Err(invalid.clone()),
        ),
        (Some(Outcome::Uncertain(invalid.clone())), Err(invalid)),
    ] {
        assert_eq!(renewal_abort(outcome), expected);
    }
}

#[test]
fn renewal_readback_requires_a_conclusive_absence() {
    let lost = OwnershipError::Unavailable("write reply lost".into());
    let read = OwnershipError::Invalid("owner read failed".into());
    for (readback, expected) in [
        (None, Err(lost.clone())),
        (Some(Ok(Some(17u8))), Err(lost.clone())),
        (Some(Ok(None)), Ok(())),
        (Some(Err(read.clone())), Err(read)),
    ] {
        assert_eq!(renewal_readback(lost.clone(), readback), expected);
    }
}
