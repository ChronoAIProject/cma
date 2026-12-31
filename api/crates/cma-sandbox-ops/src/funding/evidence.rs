use super::*;

impl ProviderFundingAdapter {
    // formal: blocked — Ordered durable history scan, freeze, provider acknowledgement and cursor save across async effects | funding_ports::evidence_is_frozen_before_send_and_cursor_survives_restart
    pub(super) async fn emit_evidence(
        &self,
        state: &mut SandboxBillingState,
        now: u64,
    ) -> Result<(), FundingError> {
        while let Some(first) = state.windows.first() {
            if first.window.covered_until > now {
                break;
            }
            if first.evidence.is_none() {
                let after = state.evidence_cursor.max(state.evidence_scan_cursor);
                let events = self
                    .state
                    .events(&SandboxId(state.sandbox_id.clone()), after)
                    .await?;
                let window = first.window.clone();
                // Skip only pre-enrollment history, never an acknowledged consumer range.
                // Bounded pages advance durably so an older Sandbox cannot starve here.
                let mut cursor = after;
                for event in events.iter().take_while(|e| {
                    funding_rules::pre_enrollment_scan(
                        state.evidence_cursor,
                        e.ended_at,
                        window.covered_from,
                    )
                }) {
                    if !funding_rules::evidence_header(
                        cursor.checked_add(1),
                        event.revision,
                        &window.sandbox_id,
                        &window.owner_id,
                        event.sandbox_id.as_str(),
                        event.owner.as_str(),
                    ) {
                        return Err(FundingError::Invalid(
                            "pre-enrollment ledger identity or revision gap".into(),
                        ));
                    }
                    cursor = event.revision;
                }
                if cursor != after {
                    state.evidence_scan_cursor = cursor;
                    self.state.save(state).await?;
                }
                let after = state.evidence_cursor.max(state.evidence_scan_cursor);
                let events: Vec<_> = events.into_iter().filter(|e| e.revision > after).collect();
                let Some(intervals) = intervals(&events, after, &window, now)? else {
                    break;
                };

                let payload = EvidenceRequest {
                    window_id: window.window_id.clone(),
                    owner_id: window.owner_id.clone(),
                    sandbox_id: window.sandbox_id.clone(),
                    runtime_generation: window.runtime_generation,
                    intervals,
                };
                state.windows[0].evidence = Some(payload);
                // Freeze before send: even additional same-second ledger events cannot
                // change a payload after NyxID may have accepted it.
                self.state.save(state).await?;
            }
            let first = &state.windows[0];
            let payload = first.evidence.as_ref().expect("frozen evidence");
            // Retain an observation straddling the next window for exact replay there.
            let cursor = payload
                .intervals
                .iter()
                .rev()
                .find(|i| {
                    funding_rules::acknowledged_interval(i.ended_at, first.window.covered_until)
                })
                .map_or(state.evidence_cursor, |i| i.revision);
            self.provider.settle(payload.clone()).await?;

            // A failed acknowledgement must leave the frozen window available for replay,
            // including when reconciliation saves error metadata on the original state.
            let mut acknowledged = state.clone();
            acknowledged.evidence_cursor = cursor;
            acknowledged.windows.remove(0);
            self.state.save(&mut acknowledged).await?;
            *state = acknowledged;
        }
        Ok(())
    }
}

// formal: blocked — Legacy UsageEvent arithmetic and identity validation plus Vec and revision traversal; per-interval admission and exact cutoff are proved | funding_ports::malformed_evidence_and_receipts_are_rejected_without_send
pub(super) fn intervals(
    events: &[UsageEvent],
    after: u64,
    window: &FundingWindow,
    now: u64,
) -> Result<Option<Vec<EvidenceInterval>>, FundingError> {
    let mut expected = after
        .checked_add(1)
        .ok_or_else(|| FundingError::Invalid("usage revision overflow".into()))?;
    let mut until = window.covered_from;
    let mut previous_end = None;
    let mut selected = Vec::new();
    for event in events {
        if !funding_rules::evidence_header(
            Some(expected),
            event.revision,
            &window.sandbox_id,
            &window.owner_id,
            event.sandbox_id.as_str(),
            event.owner.as_str(),
        ) {
            return Err(FundingError::Invalid(
                "retained usage revision or owner differs".into(),
            ));
        }
        expected = expected
            .checked_add(1)
            .ok_or_else(|| FundingError::Invalid("usage revision overflow".into()))?;
        let elapsed = funding_rules::elapsed_usage(event.started_at, event.ended_at)
            .ok_or_else(|| FundingError::Invalid("negative retained interval".into()))?;
        if event.allocation.usage(elapsed).ok().as_ref() != Some(&event.quantity) {
            return Err(FundingError::Invalid(
                "retained usage arithmetic differs".into(),
            ));
        }
        let (end, complete) = match funding_rules::evidence_step(funding_rules::EvidenceFacts {
            started_at: event.started_at,
            ended_at: event.ended_at,
            covered_from: window.covered_from,
            covered_until: window.covered_until,
            observed_until: until,
            previous_end,
            now,
            allocation_fits: allocation_within(&event.allocation, &window.allocation),
            selected: selected.len(),
        }) {
            funding_rules::EvidenceStep::Earlier => continue,
            funding_rules::EvidenceStep::Later => break,
            funding_rules::EvidenceStep::Future => {
                return Err(FundingError::Invalid(
                    "retained usage cannot attest the future".into(),
                ));
            }
            funding_rules::EvidenceStep::GapOrOverlap => {
                return Err(FundingError::Invalid(
                    "retained usage leaves a gap or overlap".into(),
                ));
            }
            funding_rules::EvidenceStep::OverAllocation => {
                return Err(FundingError::Invalid(
                    "observed allocation exceeds confirmed funding".into(),
                ));
            }
            funding_rules::EvidenceStep::TooMany => {
                return Err(FundingError::Invalid(
                    "funded window exceeds evidence interval limit".into(),
                ));
            }
            funding_rules::EvidenceStep::Include { end, complete } => (end, complete),
        };
        selected.push(EvidenceInterval {
            revision: event.revision,
            started_at: event.started_at,
            ended_at: event.ended_at,
            allocation: event.allocation.clone(),
            quantity: event.quantity.clone(),
        });
        previous_end = Some(event.ended_at);
        until = end;
        if complete {
            return Ok(Some(selected));
        }
    }
    Ok(None)
}
