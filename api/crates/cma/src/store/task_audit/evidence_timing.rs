use std::{cell::RefCell, future::IntoFuture, time::Duration};
use tokio::time::Instant;

tokio::task_local! {
    static CURRENT: RefCell<EvidenceTiming>;
}

#[derive(Clone, Copy)]
pub(in crate::store) enum EvidenceRead {
    Agent,
    SegmentedPoint,
    LegacyIntegrityPoint,
    LegacyScan,
}

impl EvidenceRead {
    fn name(self) -> &'static str {
        match self {
            Self::Agent => "agent_lookup",
            Self::SegmentedPoint => "segmented_point_lookup",
            Self::LegacyIntegrityPoint => "legacy_integrity_point_lookup",
            Self::LegacyScan => "legacy_scan",
        }
    }
}

#[derive(Default)]
pub(super) struct EvidenceTiming {
    totals: [ReadTotal; EvidenceRead::LegacyScan as usize + 1],
    active: Option<(EvidenceRead, Instant)>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct ReadTotal {
    elapsed: Duration,
    pub(super) completed: u64,
}

impl ReadTotal {
    pub(super) fn elapsed_ms(self) -> u64 {
        self.elapsed.as_millis() as u64
    }
}

impl EvidenceTiming {
    pub(super) async fn scope<F: IntoFuture>(operation: F) -> F::Output {
        CURRENT
            .scope(RefCell::default(), operation.into_future())
            .await
    }

    pub(super) fn take() -> Self {
        CURRENT.with(|timing| timing.take())
    }

    pub(super) fn total(&self, kind: EvidenceRead) -> ReadTotal {
        self.totals[kind as usize]
    }

    pub(super) fn partial(&self, now: Instant) -> (Option<&'static str>, Option<u64>) {
        let Some((kind, started)) = self.active else {
            return (None, None);
        };
        (Some(kind.name()), Some((now - started).as_millis() as u64))
    }
}

pub(in crate::store) async fn measure<F: IntoFuture>(kind: EvidenceRead, read: F) -> F::Output {
    // The sampled database reads run serially. Keep the in-flight start in
    // the invocation's scope so the deadline can drop this future safely.
    let observed = CURRENT
        .try_with(|timing| {
            let mut timing = timing.borrow_mut();
            debug_assert!(timing.active.is_none());
            timing.active = Some((kind, Instant::now()));
        })
        .is_ok();
    let result = read.await;
    if observed {
        CURRENT.with(|timing| {
            let mut timing = timing.borrow_mut();
            let (kind, started) = timing.active.take().expect("observed read started");
            let total = &mut timing.totals[kind as usize];
            total.elapsed += started.elapsed();
            total.completed += 1;
        });
    }
    result
}
