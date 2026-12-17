//! Distinguish dispatch evidence from a platform's terminal receipt.
use std::{
    future::Future,
    sync::atomic::{AtomicU8, Ordering},
};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnswerDispatch {
    NotDispatched,
    Attempted,
    Indeterminate,
}

const STARTED: u8 = 1 << 0;
const CLOSED: u8 = 1 << 1;
const ARMED: u8 = 1 << 2;
const PERMIT_GRANTED: u8 = 1 << 3;

#[derive(Default)]
pub(super) struct DispatchBoundary(AtomicU8);

impl DispatchBoundary {
    pub(super) fn is_closed(&self) -> bool {
        self.0.load(Ordering::SeqCst) & CLOSED != 0
    }

    pub(super) fn mark_armed(&self) {
        self.0.fetch_or(ARMED, Ordering::SeqCst);
    }

    /// Cancellation and the first platform attempt share the same atomic
    /// boundary. A timed-out waiter can prove no dispatch only if it wins.
    pub(super) fn commit(&self) -> bool {
        self.0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |state| {
                (state & CLOSED == 0).then_some(state | STARTED)
            })
            .is_ok()
    }

    pub(super) fn grant_permit(&self) -> bool {
        self.0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |state| {
                (state & CLOSED == 0 && state & ARMED != 0).then_some(state | PERMIT_GRANTED)
            })
            .is_ok()
    }

    pub(super) fn close(&self) -> AnswerDispatch {
        if self.0.fetch_or(CLOSED, Ordering::SeqCst) & STARTED == 0 {
            AnswerDispatch::NotDispatched
        } else {
            AnswerDispatch::Attempted
        }
    }

    pub(super) fn close_deferred(&self) -> AnswerDispatch {
        if self.0.fetch_or(CLOSED, Ordering::SeqCst) & (STARTED | PERMIT_GRANTED)
            == (STARTED | PERMIT_GRANTED)
        {
            AnswerDispatch::Attempted
        } else {
            AnswerDispatch::NotDispatched
        }
    }
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum ArmState {
    #[default]
    Unprepared,
    Armed,
    Poisoned,
}

#[derive(Default)]
pub(super) struct ArmGuard(Mutex<ArmState>);

impl ArmGuard {
    pub(super) fn is_armed(&self) -> bool {
        self.0
            .try_lock()
            .is_ok_and(|state| *state == ArmState::Armed)
    }

    pub(super) async fn arm_once<F, Fut, E>(
        &self,
        refused: impl Fn() -> E,
        write: F,
    ) -> Result<(), E>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<(), E>>,
    {
        let mut state = self.0.lock().await;
        match *state {
            ArmState::Armed => Ok(()),
            ArmState::Poisoned => Err(refused()),
            ArmState::Unprepared => {
                *state = ArmState::Poisoned;
                write().await?;
                *state = ArmState::Armed;
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_boundary_refuses_new_dispatch_and_preserves_prior_evidence() {
        let before = DispatchBoundary::default();
        assert_eq!(before.close(), AnswerDispatch::NotDispatched);
        assert!(!before.commit());
        assert_eq!(before.close(), AnswerDispatch::NotDispatched);

        let after = DispatchBoundary::default();
        assert!(after.commit());
        assert!(after.commit());
        assert_eq!(after.close(), AnswerDispatch::Attempted);
        assert!(!after.commit());
        assert_eq!(after.close(), AnswerDispatch::Attempted);
    }

    #[tokio::test]
    async fn dispatch_boundary_and_arm_guard_enforce_sticky_four_bit_and_poison_semantics() {
        use std::{
            sync::{
                atomic::{AtomicUsize, Ordering},
                Arc,
            },
            time::Duration,
        };
        use tokio::sync::Notify;

        let b = DispatchBoundary::default();
        assert!(!b.grant_permit());
        assert_eq!(b.close_deferred(), AnswerDispatch::NotDispatched);
        assert!(b.is_closed() && !b.commit());
        b.mark_armed();
        assert!(!b.grant_permit());

        let b = DispatchBoundary::default();
        assert!(b.commit());
        assert_eq!(b.close_deferred(), AnswerDispatch::NotDispatched);
        b.mark_armed();
        assert!(!b.grant_permit());

        let b = DispatchBoundary::default();
        b.mark_armed();
        assert!(b.grant_permit());
        assert_eq!(b.close_deferred(), AnswerDispatch::NotDispatched);
        assert!(!b.commit());

        let a = DispatchBoundary::default();
        a.mark_armed();
        assert!(a.grant_permit() && a.commit());
        assert_eq!(a.close_deferred(), AnswerDispatch::Attempted);
        assert_eq!(a.close_deferred(), AnswerDispatch::Attempted);

        let cat_b = DispatchBoundary::default();
        assert!(cat_b.commit());
        cat_b.mark_armed();
        assert!(cat_b.grant_permit());
        assert_eq!(cat_b.close_deferred(), AnswerDispatch::Attempted);

        let ok_guard = ArmGuard::default();
        let calls = AtomicUsize::new(0);
        assert!(!ok_guard.is_armed());
        for _ in 0..2 {
            ok_guard
                .arm_once(
                    || "refused",
                    || async {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    },
                )
                .await
                .unwrap();
        }
        assert!(ok_guard.is_armed() && calls.load(Ordering::SeqCst) == 1);

        let err_guard = ArmGuard::default();
        assert_eq!(
            err_guard
                .arm_once(|| "refused", || async { Err("boom") })
                .await,
            Err("boom")
        );
        assert!(!err_guard.is_armed());
        assert_eq!(
            err_guard.arm_once(|| "refused", || async { Ok(()) }).await,
            Err("refused")
        );

        let cancel_guard = Arc::new(ArmGuard::default());
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let worker = tokio::spawn({
            let (guard, entered, release) =
                (cancel_guard.clone(), entered.clone(), release.clone());
            async move {
                let _ = guard
                    .arm_once(
                        || "refused",
                        || async {
                            entered.notify_one();
                            release.notified().await;
                            Ok(())
                        },
                    )
                    .await;
            }
        });
        tokio::time::timeout(Duration::from_secs(2), entered.notified())
            .await
            .expect("entered arm_once");
        assert!(
            !cancel_guard.is_armed(),
            "contended is_armed must not block"
        );
        worker.abort();
        let _ = worker.await;
        assert_eq!(
            cancel_guard
                .arm_once(|| "refused", || async { Ok(()) })
                .await,
            Err("refused")
        );
    }
}
