use cma_auth::access_offer::{refusal_answer, IssuanceFields};
use cma_auth::person_access::FetchAnswer;

#[test]
fn only_an_uncontradicted_application_refusal_disables_the_exchange() {
    for mask in 0u8..128 {
        let fields = IssuanceFields {
            binding_id: mask & 1 != 0,
            access_token: mask & 2 != 0,
            readable: mask & 64 == 0,
            refresh_token: mask & 4 != 0,
            token_type: mask & 8 != 0,
            issued_token_type: mask & 16 != 0,
            expires_in: mask & 32 != 0,
        };
        for link in [false, true] {
            let answer = refusal_answer(403, "exchange_not_allowed", fields, link);
            let expected = if mask == 0 {
                FetchAnswer::NotOffered
            } else {
                FetchAnswer::Unclear
            };
            assert_eq!(answer, Some(expected), "mask {mask}");
            assert_eq!(
                refusal_answer(409, "consent_required", fields, link),
                if mask & 3 != 0 {
                    Some(FetchAnswer::Unclear)
                } else {
                    link.then_some(FetchAnswer::ConsentNeeded)
                }
            );
        }
    }
}

#[test]
fn mode_and_age_bound_admission_and_only_definite_answers_replace_it() {
    use cma_auth::{
        access_gap::BindingOffer,
        access_offer::{offer_step, OfferEvent::*, OfferStep::*},
        person_access::OfferState,
    };
    for state in [OfferState::Unknown, OfferState::Off, OfferState::Offered] {
        for provider in [false, true] {
            for age_ns in [0, 600_000_000_000, 600_000_000_001, u128::MAX] {
                let recent = age_ns <= 600_000_000_000;
                assert_eq!(
                    offer_step(Ordinary {
                        provider,
                        state,
                        age_ns
                    }) == Permit,
                    provider && recent && state == OfferState::Offered
                );
                assert_eq!(
                    offer_step(Off { state, age_ns }) == Permit,
                    recent && state == OfferState::Off
                );
            }
        }
        assert_eq!(
            offer_step(Write {
                locked: false,
                state
            }),
            Skip
        );
    }
    for sample in 0..=u8::MAX {
        assert_eq!(
            offer_step(Interval(sample)),
            SleepMillis(300_000 - 19 * u64::from(sample))
        );
    }
    assert_eq!(
        offer_step(Probed(Some(401), None)),
        ProbeResult(BindingOffer::Off, None)
    );
    assert_eq!(
        offer_step(Probed(Some(405), None)),
        ProbeResult(BindingOffer::Off, Some(OfferState::Off))
    );
    assert_eq!(
        offer_step(Finished {
            answer: Some(FetchAnswer::Fetched),
            unused: true
        }),
        ReturnUnused
    );
    assert_eq!(
        offer_step(RenewalBody {
            timed_out: true,
            provider_error: true,
            first: Some(b'{')
        }),
        Timeout
    );
    assert_eq!(
        offer_step(RenewalBody {
            timed_out: false,
            provider_error: true,
            first: Some(b'{')
        }),
        ProviderError
    );
    for (incoming, expected) in [(1, Permit), (2, Skip)] {
        assert_eq!(
            offer_step(Buffer {
                renewal: true,
                length: None,
                range: false,
                link: false,
                multipart: false,
                buffered: 65_535,
                incoming
            }),
            expected
        );
    }
    for (length, range, link, multipart, buffered, incoming, expected) in [
        (None, false, false, false, 16_383, 1, Permit),
        (Some(16_384), false, false, false, 0, 0, Permit),
        (Some(16_385), false, false, false, 0, 0, Skip),
        (None, true, false, false, 0, 0, Skip),
        (None, false, true, false, 0, 0, Skip),
        (None, false, false, true, 0, 0, Skip),
        (None, false, false, false, 16_384, 1, Skip),
        (None, false, false, false, 1, usize::MAX, Skip),
    ] {
        assert_eq!(
            offer_step(Buffer {
                renewal: false,
                length,
                range,
                link,
                multipart,
                buffered,
                incoming
            }),
            expected
        );
    }
}
