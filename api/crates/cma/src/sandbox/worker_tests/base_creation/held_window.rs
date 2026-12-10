//! Every command an eligible scoped sweep sent, including the sweeps that
//! found no claim of the original operation, and the facts the held-abort
//! test asserts over all of them and over the whole held window.
use super::super::phase_c_log::{Attempt, Operation, Sent, WRITE_CONFLICT};
use super::{FencedNativeFixture, PhaseCProbe, PinnedCreate};
use mongodb::bson::{doc, Document};

/// One eligible scoped sweep: its outcome, its distinct discovery read and
/// claim write, the Phase C transactions it ran itself, and its window.
#[derive(Debug)]
pub(in super::super) struct Sweep {
    pub(in super::super) outcome: String,
    pub(in super::super) discovery: (i32, String),
    /// The claim's request id, command name and disposition.
    pub(in super::super) claim: (i32, String, String),
    /// Every session kill the sweep sent, and whether the server ended it.
    pub(in super::super) kills: Vec<(Document, bool)>,
    /// Transactions the sweep started other than its own claim's.
    pub(in super::super) transactions: Vec<(Document, i64)>,
    /// Commands addressed to roster bindings, Agents or Worktrees.
    pub(in super::super) roster: usize,
    pub(in super::super) commands: usize,
    pub(in super::super) attempts: Vec<Attempt>,
    /// Every command from the first sweep run for this result.
    pub(in super::super) window: Window,
}

impl Sweep {
    /// Counts and identities first, before any command detail.
    pub(in super::super) fn brief(&self) -> String {
        let (kills, started) = (self.kills.len(), self.transactions.len());
        let (commands, claim, roster) = (self.commands, &self.claim, self.roster);
        let (phase_c, outcome) = (self.attempts.len(), &self.outcome);
        let window = &self.window;
        format!(
            "commands {commands} claim {claim:?} kills {kills} transactions {started} roster {roster} phase_c {phase_c} outcome {outcome}; window sweeps {} commands {} fresh {} roster {} commits {} phase_c {}",
            window.sweeps, window.commands, window.fresh.len(), window.roster, window.commits, window.phase_c
        )
    }
}

/// What the sweeps run for one result sent, from the first sweep's start
/// to the last command, whether or not each found a claim.
#[derive(Debug)]
pub(in super::super) struct Window {
    /// Sweeps run, including those that found no claim of the operation.
    pub(in super::super) sweeps: usize,
    pub(in super::super) commands: usize,
    /// Transactions started other than claims of the original operation.
    pub(in super::super) fresh: Vec<(Document, i64)>,
    /// Commands addressed to roster bindings, Agents or Worktrees.
    pub(in super::super) roster: usize,
    /// Commits of transactions other than claims of the original operation.
    pub(in super::super) commits: usize,
    /// Phase C transactions that staged the Active publication.
    pub(in super::super) phase_c: usize,
}

impl Window {
    pub(in super::super) fn of(
        sent: &[Sent],
        op: &Operation,
        sweeps: usize,
        phase_c: usize,
    ) -> Self {
        let claims: Vec<_> = sent
            .iter()
            .filter(|sent| op.claims_expired(sent))
            .filter_map(Sent::transaction)
            .collect();
        let claim = |sent: &Sent| sent.transaction().is_some_and(|own| claims.contains(&own));
        let mut fresh: Vec<_> = sent
            .iter()
            .filter(|sent| sent.starts_transaction() && !claim(sent))
            .filter_map(Sent::transaction)
            .collect();
        fresh.dedup();
        let commits = sent
            .iter()
            .filter(|sent| sent.name == "commitTransaction" && !claim(sent));
        Self {
            sweeps,
            commands: sent.len(),
            fresh,
            roster: sent.iter().filter(|sent| sent.touches_roster()).count(),
            commits: commits.count(),
            phase_c,
        }
    }

    /// No sweep in the window started a transaction other than a claim of
    /// the original operation, touched the roster, committed or staged a
    /// Phase C publication.
    pub(in super::super) fn assert_quiet(&self, swept: &Sweep) {
        assert!(self.fresh.is_empty(), "fresh transaction: {swept:?}");
        assert_eq!(self.roster, 0, "roster command: {swept:?}");
        assert_eq!(self.commits, 0, "commit: {swept:?}");
        assert_eq!(self.phase_c, 0, "fresh Phase C: {swept:?}");
    }
}

impl PhaseCProbe {
    /// Every command since `from`, the sweeps and the test's own
    /// observations alike: no Phase C transaction staged the publication,
    /// no roster row was written, and every session kill named exactly the
    /// held session.
    pub(in super::super) fn assert_held_window(&self, from: usize, original: &Attempt) {
        let sent = self.sent().split_off(from);
        let staged = self.attempts_since(from);
        assert!(
            staged.is_empty(),
            "fresh Phase C in the held window: {staged:?}"
        );
        let written: Vec<_> = sent
            .iter()
            .filter(|sent| sent.is_write() && sent.touches_roster())
            .collect();
        assert!(
            written.is_empty(),
            "roster write in the held window: {written:?}"
        );
        let kills: Vec<_> = sent
            .iter()
            .filter(|sent| sent.name == "killSessions")
            .collect();
        for kill in &kills {
            let named = kill.body.get_array("killSessions").ok();
            let held = mongodb::bson::Bson::Document(original.lsid.clone());
            assert_eq!(named.map(Vec::as_slice), Some(&[held][..]), "{kill:?}");
        }
        eprintln!(
            "held window: commands {} Phase C 0 roster writes 0 kills of the held session {}",
            sent.len(),
            kills.len()
        );
    }
}

impl PhaseCProbe {
    /// A counted sweep that found the original lease lapsed: its claims of
    /// the original operation conflicted with the held transaction and none
    /// committed. It ended no session, started no other transaction,
    /// touched no roster row and staged no Phase C, nor did any earlier
    /// sweep of this result. The original operation, fence and deadline
    /// remain, with the original transaction and its session record.
    pub(in super::super) async fn assert_lapsed_sweep(
        &self,
        fixture: &FencedNativeFixture,
        create: &PinnedCreate,
        original: &Attempt,
        swept: &Sweep,
    ) {
        assert_ne!(swept.discovery.0, swept.claim.0, "{swept:?}");
        assert!(swept.claim.2.starts_with("failed "), "{swept:?}");
        let conflict = format!("Error code {WRITE_CONFLICT} (WriteConflict)");
        assert!(swept.outcome.contains(&conflict), "{swept:?}");
        assert!(swept.kills.is_empty(), "kill without a claim: {swept:?}");
        assert!(swept.attempts.is_empty(), "fresh Phase C: {swept:?}");
        assert_eq!(swept.roster, 0, "{swept:?}");
        // Its other transactions retried the same claim: the window counts
        // no other transaction and no other commit, and the unchanged fence
        // below shows that no claim committed.
        swept.window.assert_quiet(swept);
        let id = create.sandbox.id.as_str();
        let rows = fixture.database().collection::<Document>("sandboxes");
        let row = rows.find_one(doc! {"_id": id}).await.unwrap().unwrap();
        let lease = row.get_document("op_lease").unwrap();
        let op = &create.operation;
        assert_eq!(lease.get_str("op_id").ok(), Some(op.op_id.as_str()));
        let fence = i64::try_from(op.op_fence).unwrap();
        assert_eq!(lease.get_i64("op_fence").ok(), Some(fence), "{row:?}");
        let deadline = Some(op.deadline_at_ms);
        assert_eq!(lease.get_i64("deadline_at_ms").ok(), deadline, "{row:?}");
        let phases = fixture.store.sandbox_phases("provisioning");
        let server = phases.server_time_ms().await.unwrap();
        let until = lease.get_i64("lease_until_ms").unwrap();
        assert!(until <= server, "the lease is live: {row:?}");
        self.assert_transaction_outstanding(original).await;
        self.assert_session_recorded(fixture, create, original)
            .await;
    }
}
