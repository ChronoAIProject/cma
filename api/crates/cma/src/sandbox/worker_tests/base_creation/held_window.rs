//! Every command an eligible scoped sweep sent, including the sweeps that
//! found no claim of the original operation, and the facts the held-abort
//! test asserts over all of them and over the whole held window.
use super::super::phase_c_log::{Attempt, Operation, Sent};
use super::PhaseCProbe;
use mongodb::bson::Document;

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
