use cma_sandbox_ops::funding_rules::*;

#[test]
fn funding_generation_rule() {
    let result = funding_generation(Some(7), Some(6), 9);
    assert!(result == 7);
    let result = funding_generation(None, Some(6), 9);
    assert!(result == 6);
    let result = funding_generation(None, None, 0);
    assert!(result == 1);
}

#[test]
fn funding_subject_rule() {
    let result = funding_subject("owner", "sandbox", "owner", "sandbox");
    assert!(result);
    let result = funding_subject("owner", "sandbox", "foreign", "sandbox");
    assert!(!result);
}

#[test]
fn funding_runtime_rule() {
    let result = funding_runtime(4, 4, Some(Some(4)), true);
    assert!(result);
    let result = funding_runtime(4, 4, Some(None), true);
    assert!(!result);
    let result = funding_runtime(4, 5, None, false);
    assert!(!result);
}

#[test]
fn funding_completion_rule() {
    let result = funding_completion(4, Some(Some(4)), true, 5);
    assert!(result == Completion::Current);
    let result = funding_completion(4, Some(None), true, 4);
    assert!(result == Completion::Conflict);
    let result = funding_completion(4, Some(Some(3)), true, 5);
    assert!(result == Completion::Stale);
    let result = funding_completion(4, Some(Some(5)), false, 4);
    assert!(result == Completion::Conflict);
}

#[test]
fn funding_receipt_rule() {
    let result = funding_receipt(
        FundingTerms {
            request: "r",
            quote: "q",
            owner: "o",
            sandbox: "s",
            generation: 1,
        },
        300,
        ReceiptTerms {
            identity: FundingTerms {
                request: "r",
                quote: "q",
                owner: "o",
                sandbox: "s",
                generation: 1,
            },
            window: "w",
            from: 400,
            until: 700,
        },
        (true, 1, 2, 3),
        (true, 1, 2, 3),
        Some((1, 400)),
    );
    assert!(result);
    let result = funding_receipt(
        FundingTerms {
            request: "r",
            quote: "q",
            owner: "o",
            sandbox: "s",
            generation: 1,
        },
        300,
        ReceiptTerms {
            identity: FundingTerms {
                request: "r",
                quote: "q",
                owner: "o",
                sandbox: "s",
                generation: 1,
            },
            window: "w",
            from: 401,
            until: 701,
        },
        (true, 1, 2, 3),
        (true, 1, 2, 3),
        Some((1, 400)),
    );
    assert!(!result);
    for substituted in [
        (false, 1, 2, 3),
        (true, 2, 2, 3),
        (true, 1, 3, 3),
        (true, 1, 2, 4),
    ] {
        assert!(!funding_receipt(
            FundingTerms {
                request: "r",
                quote: "q",
                owner: "o",
                sandbox: "s",
                generation: 1
            },
            300,
            ReceiptTerms {
                identity: FundingTerms {
                    request: "r",
                    quote: "q",
                    owner: "o",
                    sandbox: "s",
                    generation: 1
                },
                window: "w",
                from: 400,
                until: 700,
            },
            (true, 1, 2, 3),
            substituted,
            Some((1, 400)),
        ));
    }
}

#[test]
fn funding_advance_rule() {
    let result = funding_advance(1, 2, false, false);
    assert!(result == GenerationAdvance::Advance);
    let result = funding_advance(1, 2, false, true);
    assert!(result == GenerationAdvance::Retained);
    let result = funding_advance(u64::MAX, 1, false, false);
    assert!(result == GenerationAdvance::Overflow);
    let result = funding_advance(1, 3, true, false);
    assert!(result == GenerationAdvance::NonConsecutive);
}

#[test]
fn funding_current_rule() {
    let result = funding_current(true, 400, 369);
    assert!(result == CurrentCoverage::Sufficient);
    let result = funding_current(true, 400, 370);
    assert!(result == CurrentCoverage::Renew);
    let result = funding_current(false, 400, 401);
    assert!(result == CurrentCoverage::AllocationExceeded);
    let result = funding_current(true, 400, 400);
    assert!(result == CurrentCoverage::Expired);
}

#[test]
fn funding_capacity_rule() {
    let result = funding_capacity((10, 20, 2), (10, 20, 2));
    assert!(result);
    let result = funding_capacity((10, 20, 3), (10, 20, 2));
    assert!(!result);
}

#[test]
fn funding_live_rule() {
    let result = funding_live(100, 103, 100);
    assert!(result);
    let result = funding_live(100, 102, 100);
    assert!(!result);
    let result = funding_live(101, 400, 100);
    assert!(!result);
}

#[test]
fn funding_quote_rule() {
    let result = funding_quote(true, true, 101, 100);
    assert!(result);
    let result = funding_quote(true, true, 100, 100);
    assert!(!result);
    let result = funding_quote(true, false, 101, 100);
    assert!(!result);
}

#[test]
fn funding_admission_rule() {
    let result = funding_admission(AdmissionFacts {
        subject_matches: false,
        unbilled_generation: Some(1),
        stopped: true,
        current_generation: 1,
        target_generation: 1,
        retry_at: 500,
        now: 100,
        has_error: true,
    });
    assert!(result == AdmissionDecision::Foreign);
    let result = funding_admission(AdmissionFacts {
        subject_matches: true,
        unbilled_generation: Some(1),
        stopped: true,
        current_generation: 1,
        target_generation: 1,
        retry_at: 500,
        now: 100,
        has_error: true,
    });
    assert!(result == AdmissionDecision::Unbilled);
    let result = funding_admission(AdmissionFacts {
        subject_matches: true,
        unbilled_generation: None,
        stopped: true,
        current_generation: 1,
        target_generation: 2,
        retry_at: 100,
        now: 100,
        has_error: true,
    });
    assert!(result == AdmissionDecision::Fund);
}

#[test]
fn evidence_step_rule() {
    let result = evidence_step(EvidenceFacts {
        started_at: 100,
        ended_at: 400,
        covered_from: 100,
        covered_until: 400,
        observed_until: 100,
        previous_end: None,
        now: 400,
        allocation_fits: true,
        selected: 1023,
    });
    assert_eq!(
        result,
        EvidenceStep::Include {
            end: 400,
            complete: true
        }
    );
    let result = evidence_step(EvidenceFacts {
        started_at: 100,
        ended_at: 400,
        covered_from: 100,
        covered_until: 400,
        observed_until: 100,
        previous_end: None,
        now: 400,
        allocation_fits: true,
        selected: 1024,
    });
    assert!(result == EvidenceStep::TooMany);
    let result = evidence_step(EvidenceFacts {
        started_at: 101,
        ended_at: 401,
        covered_from: 100,
        covered_until: 400,
        observed_until: 100,
        previous_end: None,
        now: 400,
        allocation_fits: false,
        selected: 1024,
    });
    assert!(result == EvidenceStep::Future);
}

#[test]
fn missing_retry_rule() {
    let result = missing_retry(500, 30);
    assert!(result == 560);
    let result = missing_retry(500, 120);
    assert!(result == 620);
    let result = missing_retry(u64::MAX, 120);
    assert!(result == i64::MAX as u64);
}

#[test]
fn pending_authority_rule() {
    let result = pending_authority(
        PendingIdentity {
            owner: "o",
            sandbox: "s",
            generation: 2,
            operation: "op",
            request: "r",
            quote: "q",
            previous: Some("w"),
        },
        PendingAuthority {
            owner: "o",
            sandbox: "s",
            generation: 2,
            operation: "op",
            predecessor: Some(PredecessorIdentity {
                owner: "o",
                sandbox: "s",
                generation: 1,
                request: "r",
                window: "w",
            }),
            quote: Some(QuoteIdentity {
                owner: "o",
                sandbox: "s",
                quote: "q",
            }),
        },
    );
    assert!(!result);
    let result = pending_authority(
        PendingIdentity {
            owner: "o",
            sandbox: "s",
            generation: 2,
            operation: "op",
            request: "r",
            quote: "q",
            previous: Some("w"),
        },
        PendingAuthority {
            owner: "o",
            sandbox: "s",
            generation: 2,
            operation: "op",
            predecessor: Some(PredecessorIdentity {
                owner: "o",
                sandbox: "s",
                generation: 1,
                request: "previous",
                window: "w",
            }),
            quote: Some(QuoteIdentity {
                owner: "o",
                sandbox: "s",
                quote: "q",
            }),
        },
    );
    assert!(result);
}

#[test]
fn new_receipt_rule() {
    let request = FundingRequestState {
        terms: FundingTerms {
            request: "req",
            quote: "quote",
            owner: "owner",
            sandbox: "sandbox",
            generation: 7,
        },
        operation: "op",
        previous: Some("old"),
        seconds: 60,
        allocation: (true, 100, 200, 20),
    };
    let receipt = FundingReceiptKey {
        request: "req",
        window: "new",
    };
    let prior = FundingReceiptKey {
        request: "prior",
        window: "old",
    };
    let retained = [prior];
    assert!(new_receipt(
        Some(request),
        request,
        Some("old"),
        &retained,
        receipt
    ));
    assert!(!new_receipt(None, request, Some("old"), &retained, receipt));
    assert!(!new_receipt(
        Some(request),
        request,
        Some("new"),
        &retained,
        receipt
    ));
    assert!(!new_receipt(
        Some(request),
        request,
        Some("old"),
        &[FundingReceiptKey {
            request: "req",
            window: "different"
        }],
        receipt
    ));
    assert!(!new_receipt(
        Some(request),
        request,
        Some("old"),
        &[FundingReceiptKey {
            request: "prior",
            window: "new"
        }],
        receipt
    ));
    assert!(!new_receipt(
        Some(request),
        FundingRequestState {
            previous: None,
            ..request
        },
        Some("old"),
        &retained,
        receipt
    ));
    assert!(!new_receipt(
        Some(request),
        FundingRequestState {
            allocation: (false, 100, 200, 20),
            ..request
        },
        Some("old"),
        &retained,
        receipt
    ));
}

#[test]
fn coverage_start_rule() {
    let result = coverage_start(Some(2), 2, 100, 400);
    assert!(result == 100);
    let result = coverage_start(Some(1), 2, 100, 400);
    assert!(result == 400);
}

#[test]
fn receipt_runtime_rule() {
    let result = receipt_runtime(true, 2, 1);
    assert!(!result);
    let result = receipt_runtime(true, 2, 2);
    assert!(result);
}

#[test]
fn reservation_slot_rule() {
    let result = reservation_slot(u64::MAX);
    assert!(result.is_none());
    let result = reservation_slot(0);
    assert!(result == Some(1));
}

#[test]
fn reservation_authority_rule() {
    let result = reservation_authority("source", None, "persisted-operation");
    assert!(result.0 == "persisted-operation" && result.1 == 1);
    let result = reservation_authority("source", Some(12), "persisted-operation");
    assert!(result.0 == "source" && result.1 == 12);
}

#[test]
fn funding_reset_rule() {
    assert_eq!(funding_reset(None, true, true, 5), None);
    assert_eq!(funding_reset(Some(4), false, false, 0), Some(true));
    assert_eq!(funding_reset(Some(4), true, false, 0), Some(false));
    assert_eq!(funding_reset(Some(4), false, true, 0), Some(false));
    assert_eq!(funding_reset(Some(4), false, false, 1), Some(false));
}

#[test]
fn funding_observed_advance_rule() {
    assert_eq!(
        funding_observed_advance(4, 5, Some(100), 100, 0),
        GenerationAdvance::Advance
    );
    assert_eq!(
        funding_observed_advance(4, 5, Some(101), 100, 0),
        GenerationAdvance::Retained
    );
    assert_eq!(
        funding_observed_advance(4, 5, Some(100), 100, 1),
        GenerationAdvance::Retained
    );
    assert_eq!(
        funding_observed_advance(4, 6, None, 100, 0),
        GenerationAdvance::NonConsecutive
    );
    assert_eq!(
        funding_observed_advance(u64::MAX, 5, None, 100, 0),
        GenerationAdvance::Overflow
    );
}

#[test]
fn funding_observed_current_rule() {
    let current = Some(CurrentFundingWindow {
        generation: 4,
        until: 130,
        capacity: (10, 20, 3),
    });
    assert_eq!(
        funding_observed_current(4, (10, 20, 3), current, 100),
        Some(CurrentCoverage::Renew)
    );
    assert_eq!(funding_observed_current(5, (10, 20, 3), current, 100), None);
    assert_eq!(
        funding_observed_current(4, (10, 20, 4), current, 130),
        Some(CurrentCoverage::AllocationExceeded)
    );
    assert_eq!(
        funding_observed_current(4, (10, 20, 3), current, 130),
        Some(CurrentCoverage::Expired)
    );
    assert_eq!(
        funding_observed_current(4, (10, 20, 3), current, 99),
        Some(CurrentCoverage::Sufficient)
    );
}

#[test]
fn funding_observed_quote_rule() {
    let requested = || QuoteSubject {
        owner: "owner",
        sandbox: "sandbox",
        allocation: (true, 10, 20, 3),
    };
    assert!(funding_observed_quote(requested(), requested(), 101, 100));
    assert!(!funding_observed_quote(requested(), requested(), 100, 100));
    for foreign in [
        QuoteSubject {
            owner: "other",
            ..requested()
        },
        QuoteSubject {
            sandbox: "other",
            ..requested()
        },
        QuoteSubject {
            allocation: (false, 10, 20, 3),
            ..requested()
        },
        QuoteSubject {
            allocation: (true, 11, 20, 3),
            ..requested()
        },
        QuoteSubject {
            allocation: (true, 10, 21, 3),
            ..requested()
        },
        QuoteSubject {
            allocation: (true, 10, 20, 4),
            ..requested()
        },
    ] {
        assert!(!funding_observed_quote(requested(), foreign, 101, 100));
    }
}
