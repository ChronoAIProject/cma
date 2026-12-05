//! Warm Pool v2 qualification failpoints.
//!
//! A local qualification client arms one named boundary for one selector. The
//! first operation that reaches the boundary offering that selector reports its
//! arrival and holds there until the arm is released or dropped, its hold ends,
//! or the arm's bounded life expires. Each arm holds at most one operation.

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};

use layer2_core::warm_pool::WarmPoolPoint;
use tokio::{
    sync::oneshot,
    time::{timeout_at, Instant},
};

use crate::{MAX_ARMS, MAX_LIFETIME};

#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum WarmPoolArmError {
    #[error("failpoint lifetime or hold is out of bounds")]
    InvalidLifetime,
    #[error("failpoint selector is empty")]
    EmptySelector,
    #[error("this failpoint is already armed for the selector")]
    AlreadyArmed,
    #[error("qualification checkpoint capacity reached")]
    AtCapacity,
}

/// What the held operation reported at the boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WarmPoolArrival {
    pub point: WarmPoolPoint,
    /// The operation fence the holder carries, when it holds one.
    pub op_fence: Option<u64>,
}

#[derive(Clone, Default)]
pub struct WarmPoolRegistry {
    entries: Arc<Mutex<Vec<Entry>>>,
    next_id: Arc<AtomicU64>,
}

struct Entry {
    id: u64,
    point: WarmPoolPoint,
    selector: String,
    expires_at: Instant,
    hold: Option<Duration>,
    checkpoint: Option<Checkpoint>,
}

struct Checkpoint {
    reached: oneshot::Sender<WarmPoolArrival>,
    release: oneshot::Receiver<()>,
}

/// The registry this process's Warm Pool v2 controllers consult.
pub fn global() -> &'static WarmPoolRegistry {
    static GLOBAL: OnceLock<WarmPoolRegistry> = OnceLock::new();
    GLOBAL.get_or_init(WarmPoolRegistry::default)
}

impl WarmPoolRegistry {
    /// Arm `point` for the operation offering `selector`. Without `hold` the
    /// operation waits for release; with it, at most `hold`. Both end at `lifetime`.
    pub fn arm(
        &self,
        point: WarmPoolPoint,
        selector: &str,
        lifetime: Duration,
        hold: Option<Duration>,
    ) -> Result<ArmedWarmPool, WarmPoolArmError> {
        if lifetime.is_zero()
            || lifetime > MAX_LIFETIME
            || hold.is_some_and(|hold| hold.is_zero() || hold > lifetime)
        {
            return Err(WarmPoolArmError::InvalidLifetime);
        }
        if selector.is_empty() {
            return Err(WarmPoolArmError::EmptySelector);
        }
        let now = Instant::now();
        let mut entries = self.entries.lock().expect("warm pool failpoint lock");
        entries.retain(|entry| entry.expires_at > now);
        if entries
            .iter()
            .any(|entry| entry.point == point && entry.selector == selector)
        {
            return Err(WarmPoolArmError::AlreadyArmed);
        }
        if entries.len() >= MAX_ARMS {
            return Err(WarmPoolArmError::AtCapacity);
        }
        let (on_reach, reached) = oneshot::channel();
        let (release, on_release) = oneshot::channel();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let expires_at = now + lifetime;
        entries.push(Entry {
            id,
            point,
            selector: selector.to_owned(),
            expires_at,
            hold,
            checkpoint: Some(Checkpoint {
                reached: on_reach,
                release: on_release,
            }),
        });
        Ok(ArmedWarmPool {
            registry: self.clone(),
            id,
            reached: Some(reached),
            release: Some(release),
            expires_at,
        })
    }

    /// Called by an operation at `point`; it returns at once unless an arm
    /// for this point names one of `selectors`.
    pub async fn reach(&self, point: WarmPoolPoint, selectors: &[&str], op_fence: Option<u64>) {
        let Some((checkpoint, resume_at)) = self.take(point, selectors) else {
            return;
        };
        if checkpoint
            .reached
            .send(WarmPoolArrival { point, op_fence })
            .is_ok()
        {
            let _ = timeout_at(resume_at, checkpoint.release).await;
        }
    }

    fn take(&self, point: WarmPoolPoint, selectors: &[&str]) -> Option<(Checkpoint, Instant)> {
        let now = Instant::now();
        let mut entries = self.entries.lock().expect("warm pool failpoint lock");
        entries.retain(|entry| entry.expires_at > now);
        let entry = entries.iter_mut().find(|entry| {
            entry.point == point
                && entry.checkpoint.is_some()
                && selectors.contains(&entry.selector.as_str())
        })?;
        let resume_at = match entry.hold {
            Some(hold) => entry.expires_at.min(now + hold),
            None => entry.expires_at,
        };
        Some((entry.checkpoint.take()?, resume_at))
    }
}

/// One arm. Dropping it disarms an unreached boundary or resumes its holder.
pub struct ArmedWarmPool {
    registry: WarmPoolRegistry,
    id: u64,
    reached: Option<oneshot::Receiver<WarmPoolArrival>>,
    release: Option<oneshot::Sender<()>>,
    expires_at: Instant,
}

impl ArmedWarmPool {
    /// Stable arm identity for the control client.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Wait until the selected operation arrives, `deadline` passes or the arm
    /// expires. A deadline that passes first leaves the arm waiting.
    pub async fn reached(&mut self, deadline: Instant) -> Option<WarmPoolArrival> {
        let receiver = self.reached.as_mut()?;
        let arrival = timeout_at(deadline.min(self.expires_at), receiver)
            .await
            .ok()?;
        self.reached = None;
        arrival.ok()
    }

    /// Resume the held operation now.
    pub fn release(mut self) {
        if let Some(release) = self.release.take() {
            let _ = release.send(());
        }
    }
}

impl Drop for ArmedWarmPool {
    fn drop(&mut self) {
        // Dropping the sender resumes a held operation; an unreached arm is removed.
        self.release = None;
        let id = self.id;
        self.registry
            .entries
            .lock()
            .expect("warm pool failpoint lock")
            .retain(|entry| entry.id != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIFETIME: Duration = Duration::from_secs(5);
    const FP5: WarmPoolPoint = WarmPoolPoint::ReconcileBeforeProviderWrite;

    fn hold(registry: &WarmPoolRegistry, selector: &'static str) -> tokio::task::JoinHandle<()> {
        let registry = registry.clone();
        tokio::spawn(async move { registry.reach(FP5, &[selector], Some(7)).await })
    }

    #[tokio::test(start_paused = true)]
    async fn only_the_selected_operation_is_held_and_only_until_release() {
        let registry = WarmPoolRegistry::default();
        let mut arm = registry.arm(FP5, "pool-a", LIFETIME, None).unwrap();
        assert_eq!(
            registry.arm(FP5, "pool-a", LIFETIME, None).err(),
            Some(WarmPoolArmError::AlreadyArmed)
        );
        // Another boundary or another operation passes straight through.
        let before = Instant::now();
        registry
            .reach(WarmPoolPoint::LaneBeforePromote, &["pool-a"], None)
            .await;
        registry.reach(FP5, &["pool-b"], None).await;
        assert_eq!(Instant::now(), before);

        let held = hold(&registry, "pool-a");
        let arrival = arm.reached(before + LIFETIME).await.unwrap();
        assert_eq!(
            arrival,
            WarmPoolArrival {
                point: FP5,
                op_fence: Some(7),
            }
        );
        tokio::task::yield_now().await;
        assert!(!held.is_finished());
        // The arm holds one operation: the next one passes through.
        registry.reach(FP5, &["pool-a"], None).await;
        assert_eq!(Instant::now(), before);
        arm.release();
        held.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_hold_an_expiry_or_a_dropped_arm_resumes_the_operation() {
        let registry = WarmPoolRegistry::default();
        let started = Instant::now();
        let mut held = registry
            .arm(FP5, "pool-a", LIFETIME, Some(Duration::from_millis(100)))
            .unwrap();
        let work = hold(&registry, "pool-a");
        assert!(held.reached(started + LIFETIME).await.is_some());
        work.await.unwrap();
        assert!(Instant::now() >= started + Duration::from_millis(100));
        assert!(Instant::now() < started + LIFETIME);

        let mut bounded = registry.arm(FP5, "pool-b", LIFETIME, None).unwrap();
        let work = hold(&registry, "pool-b");
        assert!(bounded.reached(Instant::now() + LIFETIME).await.is_some());
        work.await.unwrap();

        let mut dropped = registry.arm(FP5, "pool-c", LIFETIME, None).unwrap();
        let work = hold(&registry, "pool-c");
        assert!(dropped.reached(Instant::now() + LIFETIME).await.is_some());
        let before = Instant::now();
        drop(dropped);
        work.await.unwrap();
        assert_eq!(Instant::now(), before);
    }

    #[tokio::test(start_paused = true)]
    async fn arms_are_bounded_and_unreached_arms_disarm_when_dropped_or_expired() {
        let registry = WarmPoolRegistry::default();
        for (lifetime, hold) in [
            (Duration::ZERO, None),
            (MAX_LIFETIME + Duration::from_millis(1), None),
            (LIFETIME, Some(Duration::ZERO)),
            (LIFETIME, Some(LIFETIME + Duration::from_millis(1))),
        ] {
            assert_eq!(
                registry.arm(FP5, "pool-a", lifetime, hold).err(),
                Some(WarmPoolArmError::InvalidLifetime)
            );
        }
        assert_eq!(
            registry.arm(FP5, "", LIFETIME, None).err(),
            Some(WarmPoolArmError::EmptySelector)
        );
        let arms: Vec<ArmedWarmPool> = (0..MAX_ARMS)
            .map(|index| {
                registry
                    .arm(FP5, &format!("pool-{index}"), LIFETIME, None)
                    .unwrap()
            })
            .collect();
        assert_eq!(
            registry.arm(FP5, "pool-extra", LIFETIME, None).err(),
            Some(WarmPoolArmError::AtCapacity)
        );
        drop(arms);
        let before = Instant::now();
        registry.reach(FP5, &["pool-0"], None).await;
        assert_eq!(Instant::now(), before);

        let mut expired = registry.arm(FP5, "pool-0", LIFETIME, None).unwrap();
        tokio::time::advance(LIFETIME).await;
        assert!(expired.reached(Instant::now() + LIFETIME).await.is_none());
        let before = Instant::now();
        registry.reach(FP5, &["pool-0"], None).await;
        assert_eq!(Instant::now(), before);
        assert!(std::ptr::eq(global(), global()));
    }
}
