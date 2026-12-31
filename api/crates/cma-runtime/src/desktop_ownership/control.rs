use super::*;
use cma_runtime::desktop_admission::{
    desktop_can_revoke, desktop_challenge_available, desktop_challenge_target,
    desktop_deadline_current, desktop_renewal_window, desktop_revocation_retained,
};
use cma_runtime::desktop_admission_plan::{
    desktop_challenge_request, desktop_confirmation_mode, desktop_takeover, DesktopConfirmationMode,
};
use cma_runtime::desktop_confirmation_effects::{
    confirmation_challenge, confirmation_challenge_receipt, confirmation_expiry,
    confirmation_install, confirmation_prior_clock, confirmation_record,
    confirmation_removed_nonce, confirmation_renewal_prior, confirmation_takeover_effects,
    confirmation_tombstone, ConfirmationFenceEffect, ConfirmationFencePlan, ConfirmationRecord,
};
use cma_runtime::desktop_custody::desktop_retire_floor;
use cma_runtime::desktop_floor_observation::{
    confirm_deadline_step, confirm_drain_prior, ConfirmDeadlineStep, ConfirmMode,
};
use cma_runtime_wire::desktop_ownership::wire::{
    DesktopAcknowledgement, DesktopConfirmation, DESKTOP_RECEIVER_LEASE_MS,
};
use cma_runtime_wire::desktop_ownership::DesktopOwnershipChallenge;
use std::time::Duration;

impl DesktopReceiver {
    // formal: core — Apply the checked target and capacity, then retain the exact issued challenge. | desktop_confirmation_effects::confirmation_challenge_receipt
    pub(crate) fn challenge(
        &self,
        request: DesktopChallengeRequest,
    ) -> Result<DesktopOwnershipChallenge> {
        if !desktop_challenge_request(
            &request.sandbox_id,
            &self.identity.sandbox,
            &request.runtime_id,
        ) {
            return Err(refused());
        }
        let mut state = self.state.lock().unwrap();
        self.verify(&mut state)?;
        if let Some(previous) = &request.previous {
            self.check_owner(previous)?;
            if !desktop_challenge_target(
                &request.sandbox_id,
                &request.runtime_id,
                desktop_session(previous),
            ) || !self.live(&state, previous)
            {
                return Err(refused());
            }
        }
        state
            .challenges
            .retain(|_, challenge| desktop_deadline_current(remaining_ns(challenge.deadline)));
        if !desktop_challenge_available(state.challenges.len()) {
            return Err(refused());
        }
        let (nonce, valid_for_ms) = confirmation_challenge_receipt(
            uuid::Uuid::new_v4().to_string(),
            DESKTOP_RECEIVER_LEASE_MS,
        );
        state.challenges.insert(
            nonce.clone(),
            Challenge {
                request,
                deadline: Instant::now() + Duration::from_millis(valid_for_ms),
            },
        );
        Ok(DesktopOwnershipChallenge {
            nonce,
            valid_for_ms,
        })
    }

    // formal: core — Apply the exact confirmation, takeover, publication and post-write lease rules. | desktop_confirmation_effects::confirmation_takeover_effects
    pub(crate) async fn confirm(
        &self,
        confirmation: DesktopConfirmation,
    ) -> Result<DesktopAcknowledgement> {
        let owner = confirmation.ownership;
        self.check_owner(&owner)?;
        let mut tasks = self.tasks.lock().await;
        // Completed handles no longer own I/O. Reap them while holding the
        // admission lock before deciding whether a persisted drain is needed.
        while tasks.try_join_next().is_some() {}
        let (deadline, mode) = {
            let mut state = self.state.lock().unwrap();
            self.verify(&mut state)?;
            let challenge =
                confirmation_removed_nonce(state.challenges.remove(&confirmation.nonce))
                    .map_err(|_| refused())?;
            if !confirmation_challenge(
                remaining_ns(challenge.deadline),
                &challenge.request.sandbox_id,
                &challenge.request.runtime_id,
                desktop_session(&owner),
            ) {
                return Err(refused());
            }
            let mode = match desktop_confirmation_mode(challenge.request.previous) {
                DesktopConfirmationMode::Renewal(previous) => {
                    if !confirmation_renewal_prior(
                        desktop_session(&previous),
                        desktop_session(&owner),
                    ) || !self.live(&state, &owner)
                        || !desktop_renewal_window(
                            state.record.as_ref().map(|record| {
                                (record.owner.issued_at_ms, record.owner.expires_at_ms)
                            }),
                            (owner.issued_at_ms, owner.expires_at_ms),
                        )
                    {
                        return Err(refused());
                    }
                    ConfirmMode::Renewal
                }
                DesktopConfirmationMode::Fresh => {
                    // A pending drain needs a tombstone before its first await:
                    // cancellation cannot reopen legacy or retry this epoch.
                    let observed = desktop_takeover(
                        state.record.as_ref().map(|record| record.owner.epoch),
                        desktop_session(&owner),
                        state.revision,
                    );
                    match confirmation_takeover_effects(observed) {
                        ConfirmationFencePlan::Refuse => return Err(refused()),
                        ConfirmationFencePlan::ClearAndRefuse(effect) => {
                            self.apply_fence_effect(&mut state, effect);
                            return Err(refused());
                        }
                        ConfirmationFencePlan::Advance(effects) => {
                            for effect in effects {
                                self.apply_fence_effect(&mut state, effect);
                            }
                        }
                    }
                    if let Some(record) =
                        confirmation_tombstone(!tasks.is_empty(), &self.identity, &owner)
                    {
                        self.persist(&mut state, durable_record(record))?;
                    }
                    ConfirmMode::Fresh
                }
            };
            (challenge.deadline, mode)
        };
        if confirm_drain_prior(mode) {
            // Retained JoinSet + lock ensures a cancelled waiter cannot lose
            // custody. A failed task joined here has also stopped all its I/O.
            while tasks.join_next().await.is_some() {}
        }
        let mut state = self.state.lock().unwrap();
        let admit = match confirm_deadline_step(remaining_ns(deadline), mode) {
            ConfirmDeadlineStep::Refuse => false,
            ConfirmDeadlineStep::Continue => true,
            ConfirmDeadlineStep::CheckPriorLease => self.live(&state, &owner),
        };
        if !admit {
            // Refusal must still detect and poison lost durable custody.
            self.verify(&mut state)?;
            return Err(refused());
        }
        let old_deadline = state.deadline;
        // persist verifies custody before publication under this same guard.
        self.persist(
            &mut state,
            durable_record(confirmation_record(&self.identity, &owner)),
        )?;
        if confirm_lease_ended(deadline, old_deadline, mode) {
            self.retire(&mut state)?;
            return Err(refused());
        }
        (state.deadline, state.reserved) = confirmation_install(mode, deadline, state.reserved);
        self.verify(&mut state)?;
        if confirm_lease_ended(deadline, old_deadline, mode) {
            self.retire(&mut state)?;
            return Err(refused());
        }
        self.changed.send_replace(());
        Ok(DesktopAcknowledgement { ownership: owner })
    }

    // formal: no decision — Apply the supplied deadline, revision, challenge or notification effect.
    fn apply_fence_effect(&self, state: &mut State, effect: ConfirmationFenceEffect) {
        match effect {
            ConfirmationFenceEffect::ClearDeadline => state.deadline = None,
            ConfirmationFenceEffect::SetRevision(next) => state.revision = next,
            ConfirmationFenceEffect::ClearChallenges => state.challenges.clear(),
            ConfirmationFenceEffect::Notify => {
                self.changed.send_replace(());
            }
        }
    }

    // formal: core — Apply checked revocation authority before draining and confirm the retained retirement afterwards. | desktop_admission::desktop_can_revoke
    pub(crate) async fn revoke(&self, owner: DesktopOwnership) -> Result<DesktopAcknowledgement> {
        self.check_owner(&owner)?;
        let mut tasks = self.tasks.lock().await;
        {
            let mut state = self.state.lock().unwrap();
            self.verify(&mut state)?;
            if !desktop_can_revoke(
                state.record.as_ref().map(|record| {
                    (
                        record.receiver.coordinates(),
                        desktop_session(&record.owner),
                    )
                }),
                self.identity.coordinates(),
                desktop_session(&owner),
            ) {
                return Err(refused());
            }
            self.retire(&mut state)?;
        }
        while tasks.join_next().await.is_some() {}
        let mut state = self.state.lock().unwrap();
        self.verify(&mut state)?;
        if !desktop_revocation_retained(
            state
                .record
                .as_ref()
                .map(|record| (desktop_session(&record.owner), record.retired)),
            desktop_session(&owner),
        ) {
            self.poison(&mut state);
            return Err(unavailable());
        }
        Ok(DesktopAcknowledgement { ownership: owner })
    }

    // formal: core — Clear the admission state and persist the selected retirement. | desktop_custody::desktop_retire_floor
    pub(super) fn retire(&self, state: &mut State) -> Result<()> {
        state.deadline = None;
        state.challenges.clear();
        self.changed.send_replace(());
        if let Some((mut record, retired)) = desktop_retire_floor(state.record.clone()) {
            record.retired = retired;
            self.persist(state, record)?;
        }
        Ok(())
    }
}

// formal: no decision — Copy the selected durable record fields into the wire form.
fn durable_record(plan: ConfirmationRecord<&Identity, &DesktopOwnership>) -> Record {
    Record {
        version: plan.version,
        receiver: plan.receiver.clone(),
        owner: plan.owner.clone(),
        retired: plan.retired,
    }
}

// formal: core — Observe the challenge and, when required, the prior lease in order. | desktop_confirmation_effects::confirmation_expiry
fn confirm_lease_ended(challenge: Instant, prior: Option<Instant>, mode: ConfirmMode) -> bool {
    let remaining = remaining_ns(challenge);
    let old_remaining = if confirmation_prior_clock(remaining, mode) {
        prior.and_then(remaining_ns)
    } else {
        None
    };
    confirmation_expiry(remaining, old_remaining, mode)
}
