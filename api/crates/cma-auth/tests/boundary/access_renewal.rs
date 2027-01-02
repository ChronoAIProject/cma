use cma_auth::access_renewal::*;

#[test]
fn renewal_respects_the_source_and_the_latest_owner() {
    assert_eq!(
        renewal_step(RenewalPoint::Clock {
            present: true,
            expired: false,
            near: true,
            renewable: true
        }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Clock {
            present: true,
            expired: false,
            near: true,
            renewable: false
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: false,
            renewable: false,
            provider: true,
            due: true
        }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: false,
            renewable: true,
            provider: false,
            due: true
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: true,
            renewable: false,
            provider: true,
            due: true
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: true,
            renewable: true,
            provider: false,
            due: false
        }),
        RenewalStep::Force
    );
    assert_eq!(
        renewal_step(RenewalPoint::First { handle: false }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::First { handle: true }),
        RenewalStep::Force
    );
    assert_eq!(
        renewal_step(RenewalPoint::Refused {
            owner: false,
            same: false,
            renewable: true
        }),
        RenewalStep::WrongOwner
    );
    assert_eq!(
        renewal_step(RenewalPoint::Refused {
            owner: true,
            same: true,
            renewable: false
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Refused {
            owner: true,
            same: true,
            renewable: true
        }),
        RenewalStep::Force
    );
    assert_eq!(
        renewal_step(RenewalPoint::Refused {
            owner: true,
            same: false,
            renewable: false
        }),
        RenewalStep::Adopt
    );
    assert_eq!(
        renewal_step(RenewalPoint::Acquire {
            handle: true,
            off: true,
            forced: false,
            token: true
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Acquire {
            handle: false,
            off: true,
            forced: false,
            token: true
        }),
        RenewalStep::Invalidate
    );
    assert_eq!(
        renewal_step(RenewalPoint::Resolve {
            ended: true,
            token: true
        }),
        RenewalStep::Invalidate
    );
    assert_eq!(
        renewal_step(RenewalPoint::Resolve {
            ended: false,
            token: true
        }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Reread {
            replaced: false,
            advanced: false,
            failed: false,
            handle: true,
            off: true
        }),
        RenewalStep::Propagate
    );
    assert_eq!(
        renewal_step(RenewalPoint::Reread {
            replaced: false,
            advanced: false,
            failed: true,
            handle: true,
            off: true
        }),
        RenewalStep::Adopt
    );
}

#[test]
fn only_the_live_holder_can_replace_the_generation() {
    assert_eq!(
        lease_update(true, true, true, true, true, true, true),
        LeaseUpdate::Install
    );
    assert_eq!(
        lease_update(true, true, true, true, false, true, true),
        LeaseUpdate::Handover
    );
    assert_eq!(
        lease_update(true, true, true, true, false, true, false),
        LeaseUpdate::MissingToken
    );
    assert_eq!(
        lease_update(true, true, true, true, false, false, true),
        LeaseUpdate::Clear
    );
    assert_eq!(
        lease_update(false, true, true, true, true, false, true),
        LeaseUpdate::Lost
    );
    assert_eq!(
        lease_update(true, false, true, true, true, false, true),
        LeaseUpdate::Lost
    );
    assert_eq!(
        lease_update(true, true, false, true, true, false, true),
        LeaseUpdate::Lost
    );
    assert_eq!(
        lease_update(true, true, true, false, true, false, true),
        LeaseUpdate::Lost
    );
}

#[test]
fn only_a_live_successor_survives_the_submission_recheck() {
    assert_eq!(
        verification_step(VerificationPoint::Capture {
            valid: true,
            handle: true,
            usable: false
        }),
        VerificationStep::Binding
    );
    assert_eq!(
        verification_step(VerificationPoint::Capture {
            valid: true,
            handle: false,
            usable: false
        }),
        VerificationStep::Refuse
    );
    assert_eq!(
        verification_step(VerificationPoint::Capture {
            valid: true,
            handle: false,
            usable: true
        }),
        VerificationStep::Token
    );
    assert_eq!(
        verification_step(VerificationPoint::Submission {
            changed: true,
            handle: false
        }),
        VerificationStep::Return
    );
    assert_eq!(
        verification_step(VerificationPoint::Submission {
            changed: true,
            handle: true
        }),
        VerificationStep::Reread
    );
    assert_eq!(
        verification_step(VerificationPoint::Successor {
            owner: true,
            handle: true,
            successor: true,
            live: true,
            usable: true,
            budget: true
        }),
        VerificationStep::Verify
    );
    assert_eq!(
        verification_step(VerificationPoint::Successor {
            owner: true,
            handle: true,
            successor: true,
            live: true,
            usable: true,
            budget: false
        }),
        VerificationStep::Refuse
    );
    assert_eq!(
        verification_step(VerificationPoint::Open {
            owner: false,
            usable: false
        }),
        VerificationStep::Refuse
    );
    assert_eq!(
        verification_step(VerificationPoint::Open {
            owner: true,
            usable: false
        }),
        VerificationStep::Retained
    );
    assert_eq!(
        verification_step(VerificationPoint::Lookup {
            read: false,
            poll: true,
            ordinary: false
        }),
        VerificationStep::Profile
    );
    assert_eq!(
        verification_step(VerificationPoint::Lookup {
            read: false,
            poll: true,
            ordinary: true
        }),
        VerificationStep::Poll
    );
    assert_eq!(
        verification_step(VerificationPoint::Failure {
            publication: true,
            rejected: true,
            retryable: false
        }),
        VerificationStep::PublicationChanged
    );
    assert_eq!(
        verification_step(VerificationPoint::Failure {
            publication: false,
            rejected: true,
            retryable: false
        }),
        VerificationStep::Rejected
    );
    assert_eq!(
        verification_step(VerificationPoint::Evidence {
            owner: false,
            active: true,
            ordinary: true,
            led: true
        }),
        VerificationStep::Invalidate
    );
    assert_eq!(
        verification_step(VerificationPoint::Evidence {
            owner: true,
            active: true,
            ordinary: false,
            led: true
        }),
        VerificationStep::Delegate { remember: false }
    );
    assert_eq!(
        verification_step(VerificationPoint::Evidence {
            owner: true,
            active: false,
            ordinary: true,
            led: true
        }),
        VerificationStep::Inactive { remember: true }
    );
    assert_eq!(
        verification_step(VerificationPoint::Custody {
            delegated: true,
            request: true,
            receipt: true
        }),
        VerificationStep::Check
    );
    assert_eq!(
        verification_step(VerificationPoint::Custody {
            delegated: false,
            request: true,
            receipt: true
        }),
        VerificationStep::Require
    );
    assert_eq!(
        verification_step(VerificationPoint::Custody {
            delegated: false,
            request: true,
            receipt: false
        }),
        VerificationStep::Return
    );
    assert_eq!(
        verification_step(VerificationPoint::Verified { live: false }),
        VerificationStep::Refuse
    );
}

#[test]
fn provider_errors_precede_the_grant_and_token_defaults() {
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 429,
            handle: true,
            multipart: false
        }),
        ExchangeStep::Limited
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 502,
            handle: true,
            multipart: true
        }),
        ExchangeStep::Transient
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 503,
            handle: false,
            multipart: false
        }),
        ExchangeStep::Transient
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 400,
            handle: true,
            multipart: false
        }),
        ExchangeStep::Handle
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 400,
            handle: false,
            multipart: false
        }),
        ExchangeStep::ReadError
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 200,
            handle: false,
            multipart: true
        }),
        ExchangeStep::Invalid
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 299,
            handle: false,
            multipart: false
        }),
        ExchangeStep::ReadToken
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 300,
            handle: false,
            multipart: false
        }),
        ExchangeStep::Unavailable
    );
    assert_eq!(
        exchange_step(ExchangePoint::Refusal {
            invalid_grant: true
        }),
        ExchangeStep::End
    );
    assert_eq!(
        exchange_step(ExchangePoint::Refusal {
            invalid_grant: false
        }),
        ExchangeStep::Unavailable
    );
    assert_eq!(
        exchange_step(ExchangePoint::Token {
            access_blank: true,
            refresh_blank: true,
            zero_lifetime: true,
            refresh: true
        }),
        ExchangeStep::EmptyAccess
    );
    assert_eq!(
        exchange_step(ExchangePoint::Token {
            access_blank: false,
            refresh_blank: false,
            zero_lifetime: true,
            refresh: false
        }),
        ExchangeStep::Unusable
    );
    assert_eq!(
        exchange_step(ExchangePoint::Token {
            access_blank: false,
            refresh_blank: false,
            zero_lifetime: false,
            refresh: true
        }),
        ExchangeStep::Replace
    );
    assert_eq!(
        exchange_step(ExchangePoint::Token {
            access_blank: false,
            refresh_blank: false,
            zero_lifetime: false,
            refresh: false
        }),
        ExchangeStep::Retain
    );
}
