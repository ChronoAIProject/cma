use std::{cell::RefCell, future::IntoFuture, time::Duration};
use tokio::time::Instant;

use super::{
    report::update_count,
    rules::{partial_evidence_read, EvidenceRead},
};
use crate::child_writer_claim_diagnostics::rules::claim_elapsed_millis;

tokio::task_local! {
    static CURRENT: RefCell<EvidenceTiming>;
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
    // formal: core — Report the accumulated duration in the existing unsigned milliseconds. | child_writer_claim_diagnostics::rules::claim_elapsed_millis
    pub(super) fn elapsed_ms(self) -> u64 {
        claim_elapsed_millis(self.elapsed.as_millis())
    }
}

impl EvidenceTiming {
    // formal: no decision — Run the operation with its own empty timing.
    pub(super) async fn scope<F: IntoFuture>(operation: F) -> F::Output {
        CURRENT
            .scope(RefCell::default(), operation.into_future())
            .await
    }

    // formal: no decision — Take the timing of the current scope.
    pub(super) fn take() -> Self {
        CURRENT.with(|timing| timing.take())
    }

    // formal: no decision — Copy the total retained for the read kind.
    pub(super) fn total(&self, kind: EvidenceRead) -> ReadTotal {
        self.totals[kind as usize]
    }

    // formal: blocked — Keep the start of the one active read. | Tokio clock | No choice here. The assertion states that the sampled reads are serial. | task_audit::a_sample_measures_one_read_after_the_other
    fn start(&mut self, kind: EvidenceRead) {
        debug_assert!(self.active.is_none());
        self.active = Some((kind, Instant::now()));
    }

    // formal: core — Report the read still active at the deadline with its elapsed time. | task_audit::rules::partial_evidence_read
    pub(super) fn partial(&self, now: Instant) -> (Option<&'static str>, Option<u64>) {
        partial_evidence_read(
            self.active
                .map(|(kind, started)| (kind, claim_elapsed_millis((now - started).as_millis()))),
        )
    }
}

// formal: core — Time one serial read inside an active scope and count its completion. | task_audit::rules::audit_counter_next
pub async fn measure<F: IntoFuture>(kind: EvidenceRead, read: F) -> F::Output {
    // The sampled database reads run serially. Keep the in-flight start in
    // the invocation's scope so the deadline can drop this future safely.
    let observed = CURRENT
        .try_with(|timing| {
            let mut timing = timing.borrow_mut();
            timing.start(kind);
        })
        .is_ok();
    let result = read.await;
    if observed {
        let (kind, started) = CURRENT
            .with(|timing| {
                let mut timing = timing.borrow_mut();
                timing.active.take()
            })
            .expect("observed read started");
        let mut total = CURRENT.with(|timing| {
            let timing = timing.borrow();
            timing.total(kind)
        });
        total.elapsed += started.elapsed();
        update_count(&mut total.completed, true);
        CURRENT.with(|timing| {
            let mut timing = timing.borrow_mut();
            timing.totals[kind as usize] = total;
        });
    }
    result
}
