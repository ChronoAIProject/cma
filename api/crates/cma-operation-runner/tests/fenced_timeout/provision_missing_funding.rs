use cma_operation_runner::fenced_timeout::provision_missing_funding_rules::{
    provision_missing_funding, MissingFundingAction as Action,
    MissingFundingObservation as Observation,
};

#[test]
fn missing_parent_adopts_the_exact_window_or_records_without_reserve() {
    let not_found = "not found";
    let request = String::from("original pending");
    let receipt = (String::from("original window"), vec![4, 9]);
    let lookup = |reply| {
        provision_missing_funding(Observation::Lookup {
            request: request.clone(),
            reply,
            not_found,
        })
    };
    assert_eq!(
        lookup(Ok(Some(receipt.clone()))),
        Action::Adopt(request.clone(), receipt)
    );
    assert_eq!(lookup(Ok(None)), Action::RecordFailure(not_found));
    assert_eq!(
        lookup(Err("original provider error")),
        Action::RecordFailure("original provider error")
    );
    assert_eq!(
        provision_missing_funding::<_, (), &str>(Observation::CheckedPending(Ok(Some(
            request.clone()
        )))),
        Action::LookUp(request)
    );
    assert_eq!(
        provision_missing_funding::<(), (), &str>(Observation::Evidence(Err((
            "evidence failure",
            None
        )))),
        Action::Refuse("evidence failure")
    );
    assert_eq!(
        provision_missing_funding::<(), (), &str>(Observation::Evidence(Err((
            "rate limited",
            Some(120)
        )))),
        Action::ExtendEvidenceRetry("rate limited", 120)
    );
}

#[test]
fn missing_parent_checks_exact_pending_before_ledger_lookup() {
    use cma_operation_runner::fenced_timeout::provision_missing_funding_rules::{
        provision_missing_funding_pending, MissingFundingAuthority, MissingFundingIdentity,
        MissingFundingPending, MissingFundingPredecessor, MissingFundingQuote,
    };
    let identity = MissingFundingIdentity {
        owner: "owner",
        sandbox: "sandbox",
    };
    let quote = MissingFundingQuote {
        quote: "quote",
        identity,
    };
    let prior = MissingFundingPredecessor {
        window: "old-window",
        request: "old-request",
        identity,
        generation: 1,
    };
    let authority = |current, quote| MissingFundingAuthority {
        identity,
        generation: 2,
        operation: "original-operation",
        current,
        quote,
    };
    let pending = |request, previous| {
        Some(MissingFundingPending {
            request,
            operation: "original-operation",
            generation: 2,
            quote,
            previous,
            payload: "exact pending payload",
        })
    };
    assert_eq!(
        provision_missing_funding_pending(
            authority(Some(prior), Some(quote)),
            pending("new-request", Some("old-window"))
        ),
        Ok(Some("exact pending payload"))
    );
    assert_eq!(
        provision_missing_funding_pending(
            authority(Some(prior), Some(quote)),
            pending("old-request", Some("old-window"))
        ),
        Err(())
    );
    assert_eq!(
        provision_missing_funding_pending(
            authority(Some(prior), Some(quote)),
            pending("new-request", None)
        ),
        Err(())
    );
    assert_eq!(
        provision_missing_funding_pending(authority(None, None), pending("new-request", None)),
        Err(())
    );
    assert_eq!(
        provision_missing_funding_pending::<()>(authority(None, None), None),
        Ok(None)
    );
}

#[test]
fn missing_parent_lookup_attempt_and_evidence_cas_have_distinct_retry_updates() {
    use cma_operation_runner::fenced_timeout::provision_missing_funding_rules::{
        provision_missing_funding_retry, MissingFundingRetry as Observation,
        MissingFundingRetryAction as Action,
    };
    let lookup = |now, retry_after, attempts| {
        provision_missing_funding_retry::<&str, String>(Observation::Lookup {
            now,
            retry_after,
            attempts,
        })
    };
    assert_eq!(lookup(500, None, 1), Action::RecordLookup(None, 2));
    assert_eq!(lookup(500, Some(30), 1), Action::RecordLookup(Some(560), 2));
    assert_eq!(
        lookup(500, Some(120), 1),
        Action::RecordLookup(Some(620), 2)
    );
    assert_eq!(
        lookup(u64::MAX, Some(120), u32::MAX),
        Action::RecordLookup(Some(i64::MAX as u64), u32::MAX)
    );

    let evidence = |durable| {
        provision_missing_funding_retry::<_, String>(Observation::Evidence {
            now: 500,
            retry_after: 120,
            observed_revision: 9,
            durable,
        })
    };
    assert_eq!(
        evidence(Ok(Some(("original", 9, 800)))),
        Action::ExtendEvidence("original", 800)
    );
    assert_eq!(
        evidence(Ok(Some(("original", 9, 600)))),
        Action::ExtendEvidence("original", 620)
    );
    assert_eq!(evidence(Ok(Some(("successor", 10, 800)))), Action::Conflict);
    assert_eq!(evidence(Ok(None)), Action::Conflict);
    assert_eq!(
        evidence(Err("read failed".into())),
        Action::Refuse("read failed".into())
    );
}

#[test]
fn unresolved_marker_stays_while_windows_or_pending_remain() {
    use cma_operation_runner::fenced_timeout::provision_missing_funding_rules::provision_missing_funding_unresolved;

    let marker = 7u8;
    assert_eq!(
        provision_missing_funding_unresolved(1, false, marker),
        Some(marker)
    );
    assert_ne!(
        provision_missing_funding_unresolved(1, false, marker),
        Some(4u8)
    );
    assert_eq!(
        provision_missing_funding_unresolved(0, true, marker),
        Some(marker)
    );
    assert_eq!(
        provision_missing_funding_unresolved(2, true, marker),
        Some(marker)
    );
    assert_eq!(
        provision_missing_funding_unresolved::<u8>(0, false, marker),
        None
    );
}
