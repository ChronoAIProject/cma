use super::*;
use cma_runtime::desktop_admission::{
    desktop_can_revoke, desktop_challenge_available, desktop_challenge_target, desktop_new_epoch,
    desktop_renewal_window, desktop_revocation_retained,
};
use cma_runtime_wire::desktop_ownership::wire::{
    DesktopAcknowledgement, DesktopConfirmation, DESKTOP_RECEIVER_LEASE_MS,
};
use cma_runtime_wire::desktop_ownership::DesktopOwnershipChallenge;
use std::time::Duration;

impl DesktopReceiver {
    pub(crate) fn challenge(
        &self,
        request: DesktopChallengeRequest,
    ) -> Result<DesktopOwnershipChallenge> {
        if request.sandbox_id != self.identity.sandbox
            || request.runtime_id.trim().is_empty()
            || request.runtime_id.len() > 512
        {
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
        let nonce = uuid::Uuid::new_v4().to_string();
        state.challenges.insert(
            nonce.clone(),
            Challenge {
                request,
                deadline: Instant::now() + Duration::from_millis(DESKTOP_RECEIVER_LEASE_MS),
            },
        );
        Ok(DesktopOwnershipChallenge {
            nonce,
            valid_for_ms: DESKTOP_RECEIVER_LEASE_MS,
        })
    }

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
        let (deadline, renewal) = {
            let mut state = self.state.lock().unwrap();
            self.verify(&mut state)?;
            let challenge = state
                .challenges
                .remove(&confirmation.nonce)
                .ok_or_else(refused)?;
            if !desktop_deadline_current(remaining_ns(challenge.deadline))
                || !desktop_challenge_target(
                    &challenge.request.sandbox_id,
                    &challenge.request.runtime_id,
                    desktop_session(&owner),
                )
            {
                return Err(refused());
            }
            let renewal = challenge.request.previous.is_some();
            if let Some(previous) = challenge.request.previous {
                if !same_session(&previous, &owner)
                    || !self.live(&state, &owner)
                    || !desktop_renewal_window(
                        state
                            .record
                            .as_ref()
                            .map(|record| (record.owner.issued_at_ms, record.owner.expires_at_ms)),
                        (owner.issued_at_ms, owner.expires_at_ms),
                    )
                {
                    return Err(refused());
                }
            } else {
                if !desktop_new_epoch(
                    state.record.as_ref().map(|record| record.owner.epoch),
                    owner.epoch,
                ) {
                    return Err(refused());
                }
                // A pending drain needs a tombstone before its first await:
                // cancellation cannot reopen legacy or retry this epoch. With
                // no prior tasks, the final durable write can install directly
                // while this same admission lock excludes new registrations.
                state.deadline = None;
                state.revision = state.revision.checked_add(1).ok_or_else(refused)?;
                state.challenges.clear();
                self.changed.send_replace(());
                if !tasks.is_empty() {
                    self.persist(
                        &mut state,
                        Record {
                            version: 1,
                            receiver: self.identity.clone(),
                            owner: owner.clone(),
                            retired: true,
                        },
                    )?;
                }
            }
            (challenge.deadline, renewal)
        };
        if !renewal {
            // Retained JoinSet + lock ensures a cancelled waiter cannot lose
            // custody. A failed task joined here has also stopped all its I/O.
            while tasks.join_next().await.is_some() {}
        }
        let mut state = self.state.lock().unwrap();
        if !desktop_deadline_current(remaining_ns(deadline))
            || (renewal && !self.live(&state, &owner))
        {
            // Refusal must still detect and poison lost durable custody.
            self.verify(&mut state)?;
            return Err(refused());
        }
        let old_deadline = state.deadline;
        // persist verifies custody before publication under this same guard.
        self.persist(
            &mut state,
            Record {
                version: 1,
                receiver: self.identity.clone(),
                owner: owner.clone(),
                retired: false,
            },
        )?;
        if !desktop_deadline_current(remaining_ns(deadline))
            || (renewal && !desktop_deadline_current(old_deadline.and_then(remaining_ns)))
        {
            self.retire(&mut state)?;
            return Err(refused());
        }
        state.deadline = Some(deadline);
        if !renewal {
            state.reserved = false;
        }
        self.verify(&mut state)?;
        if !desktop_deadline_current(remaining_ns(deadline))
            || (renewal && !desktop_deadline_current(old_deadline.and_then(remaining_ns)))
        {
            self.retire(&mut state)?;
            return Err(refused());
        }
        self.changed.send_replace(());
        Ok(DesktopAcknowledgement { ownership: owner })
    }

    // formal: blocked — Revoke the exact receiver and session, drain its tasks and acknowledge only a retained retirement. | Task and filesystem effects | Apply desktop_can_revoke before retiring, then check the floor with desktop_revocation_retained after the JoinSet drains. | desktop_admission::desktop_revoke_contract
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

    pub(super) fn retire(&self, state: &mut State) -> Result<()> {
        state.deadline = None;
        state.challenges.clear();
        self.changed.send_replace(());
        if let Some(mut record) = state.record.clone() {
            record.retired = true;
            self.persist(state, record)?;
        }
        Ok(())
    }
}
