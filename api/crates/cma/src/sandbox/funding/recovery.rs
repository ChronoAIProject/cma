use super::*;
use cma_operation_runner::fenced_timeout::provision_missing_funding_rules::{
    provision_missing_funding, provision_missing_funding_pending, provision_missing_funding_retry,
    provision_missing_funding_unresolved, MissingFundingAction, MissingFundingAuthority,
    MissingFundingIdentity, MissingFundingObservation, MissingFundingPending,
    MissingFundingPredecessor, MissingFundingQuote, MissingFundingRetry, MissingFundingRetryAction,
};

impl ProviderFundingAdapter {
    pub(super) async fn adopt_pending(
        &self,
        state: &mut SandboxBillingState,
        request: &ReserveRequest,
        receipt: FundingWindow,
    ) -> Result<(), FundingError> {
        if state.pending.as_ref() != Some(request)
            || state
                .current
                .as_ref()
                .is_some_and(|current| current.window_id == receipt.window_id)
            || state.windows.iter().any(|retained| {
                retained.window.request_id == receipt.request_id
                    || retained.window.window_id == receipt.window_id
            })
        {
            return Err(FundingError::Invalid(
                "pending receipt is not a new retained window".into(),
            ));
        }
        validate_receipt(request, &receipt, state.current.as_ref())?;
        let mut next = state.clone();
        if next
            .current
            .as_ref()
            .is_none_or(|previous| previous.runtime_generation != receipt.runtime_generation)
        {
            next.coverage_start = receipt.covered_from;
        }
        next.current = Some(receipt.clone());
        next.windows.push(RetainedWindow {
            window: receipt,
            evidence: None,
        });
        next.pending = None;
        next.attempts = 0;
        next.last_error = None;
        self.state.save(&mut next).await?;
        *state = next;
        Ok(())
    }

    // formal: blocked — Recover durable funding after the original parent is gone. | Ledger, evidence and Store effects | provision_missing_funding orders evidence, checked pending, exact receipt adoption or preserved failure. provision_missing_funding_retry keeps lookup retries and evidence-only extension separate. | sandbox::funding::tests::missing_http_tests::missing_sandbox_http_404_outage_and_rate_limit_never_replay_reservation, sandbox::funding::tests::missing_http_tests::missing_sandbox_evidence_rate_limit_preserves_frozen_payload_and_retry_after, sandbox::funding::tests::missing_tests::old_frozen_evidence_progresses_during_lookup_outage_and_successor_recovers_later
    pub(super) async fn reconcile_missing(
        &self,
        mut state: SandboxBillingState,
        now: SystemTime,
    ) -> Result<(), FundingError> {
        state.stopped = true;
        state.retained_disk_gib = 0;
        let MissingFundingRetryAction::MarkStopped(retry_at) =
            provision_missing_funding_retry::<(), ()>(MissingFundingRetry::Start(seconds(now)))
        else {
            unreachable!("the initial missing-parent retry starts a stopped record");
        };
        state.retry_at = retry_at;
        state.last_error = unresolved(&state);
        self.state.save(&mut state).await?;

        use MissingFundingAction as Action;
        use MissingFundingObservation as Observation;
        // Previously frozen windows can progress even when pending lookup is unavailable.
        let evidence = self
            .emit_evidence(&mut state, seconds(now))
            .await
            .map_err(|error| {
                let delay = match &error {
                    FundingError::RateLimited(delay) => Some(*delay),
                    _ => None,
                };
                (error, delay)
            });
        let mut observed = Observation::Evidence(evidence);
        loop {
            observed = match provision_missing_funding(observed) {
                Action::CheckPending => Observation::CheckedPending(
                    checked_pending(&state).map(|pending| pending.cloned()),
                ),
                Action::LookUp(request) => {
                    let reply = self.provider.recover(&request.request_id).await;
                    Observation::Lookup {
                        request,
                        reply,
                        not_found: FundingError::NotFound,
                    }
                }
                Action::Adopt(request, receipt) => {
                    self.adopt_pending(&mut state, &request, receipt).await?;
                    break;
                }
                Action::SaveRemaining => break,
                Action::RecordFailure(error) => {
                    let retry_after = match &error {
                        FundingError::RateLimited(delay) => Some(*delay),
                        _ => None,
                    };
                    let MissingFundingRetryAction::RecordLookup(retry_at, attempts) =
                        provision_missing_funding_retry::<(), ()>(MissingFundingRetry::Lookup {
                            now: seconds(now),
                            retry_after,
                            attempts: state.attempts,
                        })
                    else {
                        unreachable!("a lookup refusal records a new attempt");
                    };
                    if let Some(retry_at) = retry_at {
                        state.retry_at = retry_at;
                    }
                    state.attempts = attempts;
                    state.last_error = Some(error.to_string());
                    self.state.save(&mut state).await?;
                    return Err(error);
                }
                Action::ExtendEvidenceRetry(error, delay) => {
                    self.extend_missing_retry(&state, now, delay).await?;
                    return Err(error);
                }
                Action::Refuse(error) => return Err(error),
            };
        }
        state.last_error = unresolved(&state);
        self.state.save(&mut state).await
    }

    // formal: blocked — Extend the same durable evidence retry after the source is rate limited. | MongoDB state read and save | provision_missing_funding_retry qualifies the original revision and preserves any later deadline. | sandbox::funding::tests::missing_http_tests::missing_sandbox_evidence_rate_limit_preserves_frozen_payload_and_retry_after
    async fn extend_missing_retry(
        &self,
        observed: &SandboxBillingState,
        now: SystemTime,
        delay: u64,
    ) -> Result<(), FundingError> {
        let durable = self
            .state
            .load(&SandboxId(observed.sandbox_id.clone()))
            .await
            .map(|state| {
                state.map(|state| {
                    let (revision, retry_at) = (state.revision, state.retry_at);
                    (state, revision, retry_at)
                })
            });
        match provision_missing_funding_retry(MissingFundingRetry::Evidence {
            now: seconds(now),
            retry_after: delay,
            observed_revision: observed.revision,
            durable,
        }) {
            MissingFundingRetryAction::ExtendEvidence(mut state, retry_at) => {
                state.retry_at = retry_at;
                self.state.save(&mut state).await
            }
            MissingFundingRetryAction::Refuse(error) => Err(error),
            MissingFundingRetryAction::Conflict => Err(FundingError::Conflict),
            _ => unreachable!("an evidence read can only extend or refuse"),
        }
    }
}

// formal: blocked — Render the same outstanding funding marker from the actual retained records. | Concrete billing state and String construction | provision_missing_funding_unresolved preserves the marker exactly while windows or pending custody remain. | sandbox::funding::tests::missing_tests::old_frozen_evidence_progresses_during_lookup_outage_and_successor_recovers_later
fn unresolved(state: &SandboxBillingState) -> Option<String> {
    provision_missing_funding_unresolved(
        state.windows.len(),
        state.pending.is_some(),
        "purged Sandbox has unresolved funding or retained evidence",
    )
    .map(str::to_owned)
}

// formal: blocked — Borrow the original durable funding identity before a missing-parent lookup. | Concrete billing model | provision_missing_funding_pending matches the retained request, current window and quote before supplying the exact pending payload. | sandbox::funding::tests::missing_tests::missing_recovery_rejects_local_identity_and_predecessor_conflicts_before_lookup
fn checked_pending(state: &SandboxBillingState) -> Result<Option<&ReserveRequest>, FundingError> {
    let authority = MissingFundingAuthority {
        identity: MissingFundingIdentity {
            owner: &state.owner_id,
            sandbox: &state.sandbox_id,
        },
        generation: state.runtime_generation,
        operation: &state.operation_id,
        current: state
            .current
            .as_ref()
            .map(|window| MissingFundingPredecessor {
                window: &window.window_id,
                request: &window.request_id,
                identity: MissingFundingIdentity {
                    owner: &window.owner_id,
                    sandbox: &window.sandbox_id,
                },
                generation: window.runtime_generation,
            }),
        quote: state.quote.as_ref().map(|quote| MissingFundingQuote {
            quote: &quote.quote_id,
            identity: MissingFundingIdentity {
                owner: &quote.owner_id,
                sandbox: &quote.sandbox_id,
            },
        }),
    };
    let pending = state.pending.as_ref().map(|request| MissingFundingPending {
        request: &request.request_id,
        operation: &request.operation_id,
        generation: request.runtime_generation,
        quote: MissingFundingQuote {
            quote: &request.quote_id,
            identity: MissingFundingIdentity {
                owner: &request.owner_id,
                sandbox: &request.sandbox_id,
            },
        },
        previous: request.previous_window_id.as_deref(),
        payload: request,
    });
    provision_missing_funding_pending(authority, pending).map_err(|()| {
        FundingError::Invalid("pending funding identity differs from retained state".into())
    })
}
