//! Own the original desktop renewal state below the caller's mutex.
use super::provider_desktop::session;
use super::provider_desktop_policy::{
    desktop_challenge_matches, desktop_challenge_room, desktop_live_observation,
    desktop_renewal_allowed,
};
use cma_runtime_wire::desktop_ownership::{DesktopOwnership, DesktopOwnershipChallenge};
use std::collections::BTreeMap;
use tokio::time::Instant;

pub struct Authority {
    pub owner: DesktopOwnership,
    pub until: Instant,
    challenges: BTreeMap<String, (DesktopOwnershipChallenge, Instant)>,
    retired: bool,
}

impl Authority {
    // formal: no decision — Store the original claim and monotonic deadline.
    pub fn new(owner: DesktopOwnership, until: Instant) -> Self {
        Self {
            owner,
            until,
            challenges: BTreeMap::new(),
            retired: false,
        }
    }

    // formal: blocked — Read the original retirement state and deadline. | Tokio monotonic clock | Preserve both original live conditions before requesting renewal. | provider_desktop::actual_pending_and_renewal_keep_original_authority
    pub fn is_live(&self) -> bool {
        let observed = if self.retired {
            None
        } else {
            Some(self.until > Instant::now())
        };
        desktop_live_observation(self.retired, observed)
    }

    // formal: blocked — Prune expired challenges and retain one original nonce. | Tokio clock and Rust BTreeMap | Apply desktop_challenge_room to the exact remaining count and nonce lookup. | provider_desktop::actual_pending_and_renewal_keep_original_authority
    pub fn remember_challenge(
        &mut self,
        challenge: &DesktopOwnershipChallenge,
        until: Instant,
    ) -> bool {
        self.challenges
            .retain(|_, (_, until)| *until > Instant::now());
        if !desktop_challenge_room(
            false,
            self.challenges.len(),
            self.challenges.contains_key(&challenge.nonce),
        ) {
            return false;
        }
        self.challenges
            .insert(challenge.nonce.clone(), (challenge.clone(), until));
        true
    }

    // formal: core — Apply the exact original session and monotonic claim-time comparison. | hosted_provider_desktop_policy::desktop_renewal_allowed
    pub fn allows_renewal(&self, owner: &DesktopOwnership) -> bool {
        desktop_renewal_allowed(
            self.retired,
            session(&self.owner),
            session(owner),
            (self.owner.issued_at_ms, self.owner.expires_at_ms),
            (owner.issued_at_ms, owner.expires_at_ms),
        )
    }

    // formal: blocked — Consume the original single-use challenge and check its complete fields. | Rust BTreeMap and Wire challenge equality | Require the exact original nonce and duration before returning its held deadline. | provider_desktop::actual_pending_and_renewal_keep_original_authority
    pub fn take_challenge(&mut self, challenge: &DesktopOwnershipChallenge) -> Option<Instant> {
        let (original, until) = self.challenges.remove(&challenge.nonce)?;
        if !desktop_challenge_matches(
            (&original.nonce, original.valid_for_ms),
            (&challenge.nonce, challenge.valid_for_ms),
        ) {
            return None;
        }
        Some(until)
    }

    // formal: no decision — Store the original acknowledged claim and deadline.
    pub fn renew(&mut self, owner: DesktopOwnership, until: Instant) {
        self.owner = owner;
        self.until = until;
    }

    // formal: no decision — Retire the original owner and discard its unconsumed challenges.
    pub fn retire(&mut self) {
        self.retired = true;
        self.challenges.clear();
    }
}
