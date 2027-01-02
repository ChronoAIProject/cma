use cma_auth::access_renewal::*;

#[test]
fn only_a_live_successor_survives_the_submission_recheck() {
    assert_eq!(
        verification_step(VerificationPoint::Record {
            handle: true,
            token: false,
            fenced: false
        }),
        VerificationStep::MissingToken
    );
    assert_eq!(
        verification_step(VerificationPoint::Record {
            handle: false,
            token: false,
            fenced: false
        }),
        VerificationStep::Refuse
    );
    assert_eq!(
        verification_step(VerificationPoint::Record {
            handle: true,
            token: true,
            fenced: true
        }),
        VerificationStep::Return
    );
    assert_eq!(
        verification_step(VerificationPoint::Usable {
            live: false,
            blank: false
        }),
        VerificationStep::Refuse
    );
    assert_eq!(
        verification_step(VerificationPoint::Usable {
            live: true,
            blank: true
        }),
        VerificationStep::Refuse
    );
    assert_eq!(
        verification_step(VerificationPoint::Usable {
            live: true,
            blank: false
        }),
        VerificationStep::Token
    );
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
            usable: None
        }),
        VerificationStep::Refuse
    );
    assert_eq!(
        verification_step(VerificationPoint::Open {
            owner: false,
            usable: Some(false)
        }),
        VerificationStep::Refuse
    );
    assert_eq!(
        verification_step(VerificationPoint::Open {
            owner: true,
            usable: None
        }),
        VerificationStep::CheckToken
    );
    assert_eq!(
        verification_step(VerificationPoint::Open {
            owner: true,
            usable: Some(true)
        }),
        VerificationStep::Verify
    );
    assert_eq!(
        verification_step(VerificationPoint::Open {
            owner: true,
            usable: Some(false)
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
            transient: false,
            limited: false,
            incomplete: false
        }),
        VerificationStep::PublicationChanged
    );
    assert_eq!(
        verification_step(VerificationPoint::Failure {
            publication: false,
            rejected: true,
            transient: false,
            limited: false,
            incomplete: false
        }),
        VerificationStep::Rejected
    );
    assert_eq!(
        verification_step(VerificationPoint::Failure {
            publication: false,
            rejected: false,
            transient: true,
            limited: false,
            incomplete: false
        }),
        VerificationStep::Retry
    );
    assert_eq!(
        verification_step(VerificationPoint::Failure {
            publication: false,
            rejected: false,
            transient: false,
            limited: true,
            incomplete: false
        }),
        VerificationStep::Retry
    );
    assert_eq!(
        verification_step(VerificationPoint::Failure {
            publication: false,
            rejected: false,
            transient: false,
            limited: false,
            incomplete: true
        }),
        VerificationStep::Retry
    );
    assert_eq!(
        verification_step(VerificationPoint::Failure {
            publication: false,
            rejected: false,
            transient: false,
            limited: false,
            incomplete: false
        }),
        VerificationStep::Refuse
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
            handle: true
        }),
        ExchangeStep::Limited
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 502,
            handle: true
        }),
        ExchangeStep::Transient
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 503,
            handle: false
        }),
        ExchangeStep::Transient
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 400,
            handle: true
        }),
        ExchangeStep::Handle
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 400,
            handle: false
        }),
        ExchangeStep::ReadError
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 200,
            handle: false
        }),
        ExchangeStep::CheckHeader
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 299,
            handle: false
        }),
        ExchangeStep::CheckHeader
    );
    assert_eq!(
        exchange_step(ExchangePoint::Response {
            status: 300,
            handle: false
        }),
        ExchangeStep::Unavailable
    );
    assert_eq!(
        exchange_step(ExchangePoint::ContentType { multipart: None }),
        ExchangeStep::ReadToken
    );
    assert_eq!(
        exchange_step(ExchangePoint::ContentType {
            multipart: Some(None)
        }),
        ExchangeStep::Invalid
    );
    assert_eq!(
        exchange_step(ExchangePoint::ContentType {
            multipart: Some(Some(false))
        }),
        ExchangeStep::ReadToken
    );
    assert_eq!(
        exchange_step(ExchangePoint::ContentType {
            multipart: Some(Some(true))
        }),
        ExchangeStep::Invalid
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
