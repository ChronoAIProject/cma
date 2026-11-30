use super::{Registry, MAX_LIFETIME};
use layer2_core::{
    agent_ownership::CapturedOwner,
    qualification::{ReceiverRevokeQualification, RevokeQualificationFault},
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

const MAX_ATTEMPTS: u8 = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevokeCase {
    Stale,
    Invalid,
}

impl RevokeCase {
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Stale => 0,
            Self::Invalid => 1,
        }
    }
}

pub(super) struct Entry {
    case: RevokeCase,
    expires_at: Instant,
    progress: Mutex<Progress>,
}

#[derive(Default)]
struct Progress {
    disarmed: bool,
    attempts: u8,
}

impl Entry {
    fn can_inject(&self, progress: &Progress) -> bool {
        !progress.disarmed && progress.attempts < MAX_ATTEMPTS && Instant::now() < self.expires_at
    }
}

impl ReceiverRevokeQualification for Entry {
    fn consume(&self) -> Option<RevokeQualificationFault> {
        let mut progress = self.progress.lock().unwrap();
        if !self.can_inject(&progress) {
            return None;
        }
        progress.attempts += 1;
        Some(match self.case {
            RevokeCase::Stale => RevokeQualificationFault::Stale,
            RevokeCase::Invalid => RevokeQualificationFault::Invalid,
        })
    }
}

pub struct RevokeArm(Arc<Entry>);

impl RevokeArm {
    pub fn attempts(&self) -> u8 {
        self.0.progress.lock().unwrap().attempts
    }
}

impl Drop for RevokeArm {
    fn drop(&mut self) {
        self.0.progress.lock().unwrap().disarmed = true;
    }
}

impl Registry {
    pub fn arm_revoke(
        &self,
        owner: &CapturedOwner,
        receiver: [u8; 32],
        case: RevokeCase,
        lifetime: Duration,
    ) -> Option<RevokeArm> {
        if lifetime.is_zero() || lifetime > MAX_LIFETIME {
            return None;
        }
        let mut selected = self.revoke.lock().unwrap();
        if selected
            .upgrade()
            .is_some_and(|entry| entry.can_inject(&entry.progress.lock().unwrap()))
        {
            return None;
        }
        let entry = Arc::new(Entry {
            case,
            expires_at: Instant::now() + lifetime,
            progress: Mutex::default(),
        });
        if !owner.arm_receiver_revoke(receiver, entry.clone()) {
            return None;
        }
        *selected = Arc::downgrade(&entry);
        Some(RevokeArm(entry))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(case: RevokeCase) -> Arc<Entry> {
        Arc::new(Entry {
            case,
            expires_at: Instant::now() + MAX_LIFETIME,
            progress: Mutex::default(),
        })
    }

    #[tokio::test(start_paused = true)]
    async fn expired_arm_and_delayed_cleanup_cannot_affect_second_case() {
        let old = entry(RevokeCase::Stale);
        let first = RevokeArm(old.clone());
        assert_eq!(old.consume(), Some(RevokeQualificationFault::Stale));
        tokio::time::advance(MAX_LIFETIME).await;
        let new = entry(RevokeCase::Invalid);
        let second = RevokeArm(new.clone());
        drop(first);
        assert_eq!(old.consume(), None);
        assert_eq!(second.attempts(), 0);
        assert_eq!(new.consume(), Some(RevokeQualificationFault::Invalid));
        drop(second);
        assert_eq!(new.consume(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn receiver_attempts_are_bounded_and_expiry_is_checked_on_use() {
        let live = entry(RevokeCase::Stale);
        let arm = RevokeArm(live.clone());
        for _ in 0..MAX_ATTEMPTS {
            assert_eq!(live.consume(), Some(RevokeQualificationFault::Stale));
        }
        assert_eq!(arm.attempts(), MAX_ATTEMPTS);
        assert_eq!(live.consume(), None);
        let expired = entry(RevokeCase::Invalid);
        tokio::time::advance(MAX_LIFETIME).await;
        assert_eq!(expired.consume(), None);
    }
}
