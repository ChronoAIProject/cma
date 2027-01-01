//! What follows the end of a launch grant, what ends a grant nobody asked
//! to end, and what a stop recorded against a use leads to. Every replica
//! runs these rounds. Each step is a conditional write decided from the
//! records as they stand, so a round may stop after any step and any replica
//! may take it up, and two replicas working on the same record leave what
//! one would have left.
use super::{
    GuildArchiveTodo, GuildLaunchEndReason, GuildLaunchGrant, GuildLaunchGrantId,
    GuildLaunchService, GuildLaunchUse, GuildLaunchUseState, GuildShareError, Instant,
};
use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
use layer2_core::sandbox::agent_io::{CommandFailureCode, CommandLedgerError};
use std::{
    future::Future,
    num::NonZeroU32,
    sync::{Arc, Mutex},
    time::Duration,
};

#[path = "ending_marks.rs"]
mod heed;

/// Records of each kind one round takes up. The rest wait for later rounds.
pub const ROUND_ROWS: usize = 32;

/// One page of a scan. A record that cannot be read is counted and passed
/// over, so it holds up nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildLaunchScan<T> {
    pub rows: Vec<T>,
    pub unreadable: usize,
    /// Where the next page begins. `None` once the scan has reached the end.
    pub next: Option<String>,
}

/// What the rounds need from storage beyond the grant and use stores.
/// Failures are `GuildShareError::Unavailable`: nothing may be assumed.
#[async_trait::async_trait]
pub trait GuildLaunchEndingStore: Send + Sync {
    /// Ended grants whose work may not have stopped yet, in a fixed order.
    async fn stopping(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<GuildLaunchScan<GuildLaunchGrant>, GuildShareError>;
    /// Active grants, in a fixed order.
    async fn active(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<GuildLaunchScan<GuildLaunchGrant>, GuildShareError>;
    /// Uses that have not settled, in a fixed order.
    async fn open_uses(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<GuildLaunchScan<GuildLaunchUse>, GuildShareError>;
    /// Ends the grant, as it was read, if it is still active, has taken
    /// `total` starts and has admitted nothing since.
    async fn exhaust(&self, grant: &GuildLaunchGrant, total: u32) -> Result<(), GuildShareError>;
    /// Records the notice unless the grant already has one.
    async fn owe(&self, todo: &GuildArchiveTodo) -> Result<(), GuildShareError>;
    /// Marks an ended grant's work as stopped, if it was still stopping.
    async fn finish(&self, id: &GuildLaunchGrantId) -> Result<(), GuildShareError>;
}

/// What one round met. A round that met nothing made three reads and
/// nothing else.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuildLaunchEndingRound {
    pub uses: usize,
    pub active: usize,
    pub stopping: usize,
    /// Records passed over because they could not be read.
    pub unreadable: usize,
    /// Records left as they were because a step failed. A later round
    /// takes them up again.
    pub deferred: usize,
}

pub struct GuildLaunchEnding {
    launches: Arc<GuildLaunchService>,
    store: Arc<dyn GuildLaunchEndingStore>,
    queue: Arc<dyn AgentCommandWorkerStore>,
    /// How long a turn begun under a grant may wait for one approval.
    /// Unset, no wait is timed.
    approval_wait: Option<Duration>,
    /// Where each scan goes on. Kept by this replica alone: a lost position
    /// only means starting over from the first record.
    uses_from: Mutex<Option<String>>,
    active_from: Mutex<Option<String>>,
    stopping_from: Mutex<Option<String>>,
}

fn held(position: &Mutex<Option<String>>) -> Option<String> {
    position.lock().ok().and_then(|position| position.clone())
}

/// The page's records, with the scan moved on past them. A scan that
/// failed stays where it was.
fn taken<T>(
    position: &Mutex<Option<String>>,
    page: Result<GuildLaunchScan<T>, GuildShareError>,
    round: &mut GuildLaunchEndingRound,
) -> Vec<T> {
    let Ok(page) = page else {
        round.deferred += 1;
        return Vec::new();
    };
    if let Ok(mut position) = position.lock() {
        *position = page.next;
    }
    round.unreadable += page.unreadable;
    page.rows
}

impl GuildLaunchEnding {
    // formal: no decision — Store the supplied fields and service references.
    pub fn new(
        launches: Arc<GuildLaunchService>,
        store: Arc<dyn GuildLaunchEndingStore>,
        queue: Arc<dyn AgentCommandWorkerStore>,
        approval_wait: Option<Duration>,
    ) -> Self {
        Self {
            launches,
            store,
            queue,
            approval_wait,
            uses_from: Mutex::default(),
            active_from: Mutex::default(),
            stopping_from: Mutex::default(),
        }
    }

    /// Rounds until `shutdown` resolves, `pause` apart. Trouble is logged
    /// when it changes, not every round.
    pub async fn run(&self, pause: Duration, shutdown: impl Future<Output = ()>) {
        tokio::pin!(shutdown);
        let mut reported = (0, 0);
        loop {
            let round = tokio::select! {
                biased;
                () = &mut shutdown => return,
                round = self.round() => round,
            };
            let trouble = (round.unreadable, round.deferred);
            if trouble != reported && trouble != (0, 0) {
                tracing::warn!(
                    parent: None,
                    unreadable = round.unreadable,
                    deferred = round.deferred,
                    "guild launch ending left records for a later round"
                );
            }
            reported = trouble;
            tokio::select! {
                biased;
                () = &mut shutdown => return,
                () = tokio::time::sleep(pause) => {}
            }
        }
    }

    /// One pass over each kind of record, at most `ROUND_ROWS` of each.
    /// Uses are settled first, so that a grant whose last turn has just
    /// finished is seen without it. One that stays unsettled is then held
    /// to what is recorded against it.
    pub async fn round(&self) -> GuildLaunchEndingRound {
        let mut round = GuildLaunchEndingRound::default();
        let mut clock = None;
        let store = &self.store;

        let after = held(&self.uses_from);
        let page = store.open_uses(after.as_deref(), ROUND_ROWS).await;
        for record in taken(&self.uses_from, page, &mut round) {
            round.uses += 1;
            let settled = async {
                let now = self.now(&mut clock).await?;
                let record = self.launches.settle(record, &now).await.map_err(unknown)?;
                if record.state.open() {
                    self.heed(record, &now).await?;
                }
                Ok::<_, GuildShareError>(())
            };
            round.deferred += usize::from(settled.await.is_err());
        }

        let after = held(&self.active_from);
        let page = store.active(after.as_deref(), ROUND_ROWS).await;
        for grant in taken(&self.active_from, page, &mut round) {
            round.active += 1;
            let ended = async {
                let now = self.now(&mut clock).await?;
                self.end_if_over(&grant, &now).await
            };
            round.deferred += usize::from(ended.await.is_err());
        }

        let after = held(&self.stopping_from);
        let page = store.stopping(after.as_deref(), ROUND_ROWS).await;
        for grant in taken(&self.stopping_from, page, &mut round) {
            round.stopping += 1;
            let advanced = async {
                let now = self.now(&mut clock).await?;
                self.advance(&grant, &now).await
            };
            round.deferred += usize::from(advanced.await.is_err());
        }
        round
    }

    /// The store's clock, read once in a round and only when a record needs it.
    async fn now(&self, clock: &mut Option<String>) -> Result<String, GuildShareError> {
        if let Some(now) = clock {
            return Ok(now.clone());
        }
        let now = self.launches.grants.now().await?;
        *clock = Some(now.clone());
        Ok(now)
    }

    /// The grant's own use that has not settled. A share holds one at a
    /// time, and it may belong to another grant of the share.
    async fn open_use(
        &self,
        grant: &GuildLaunchGrant,
    ) -> Result<Option<GuildLaunchUse>, GuildShareError> {
        let open = self.launches.uses.open(&grant.share_id).await?;
        Ok(open.filter(|open| {
            crate::rules::guild_open_use_binding(
                grant.grant_id.as_str(),
                open.grant_id.as_ref().map(|id| id.as_str()),
            )
        }))
    }

    /// Ends an active grant that has run out, no longer speaks for its
    /// share, or has taken every start it was allowed. The last of these
    /// waits for the turn in progress: reaching the total stops nothing.
    async fn end_if_over(
        &self,
        grant: &GuildLaunchGrant,
        now: &str,
    ) -> Result<(), GuildShareError> {
        let launches = &self.launches;
        let instant = Instant::parse(now.to_owned()).ok_or(GuildShareError::Unavailable)?;
        if grant.expired(&instant) {
            let reason = GuildLaunchEndReason::Expired;
            return launches.grants.end(&grant.grant_id, reason).await.map(drop);
        }
        let share = launches.shares.resolve(&grant.share_id).await?;
        // A share read at an earlier version than the grant was bound to
        // says nothing about that grant, even if its older binding differs.
        let moved_on = crate::rules::guild_share_moved_on(
            grant.mapping_version,
            share.map(|resolved| {
                (
                    resolved.share.mapping_version,
                    grant.covers(&resolved.share),
                )
            }),
        );
        if moved_on {
            let reason = GuildLaunchEndReason::ShareChanged;
            return launches.grants.end(&grant.grant_id, reason).await.map(drop);
        }
        let Some(total) = crate::rules::guild_exhaustion_limit(
            grant.used_total,
            launches.policy.total_limit.map(NonZeroU32::get),
        ) else {
            return Ok(());
        };
        if let Some(total) =
            crate::rules::guild_exhaustion_settlement(total, self.open_use(grant).await?.is_some())
        {
            self.store.exhaust(grant, total).await?;
        }
        Ok(())
    }

    /// One step further for an ended grant: its waiting command refused,
    /// its running turn asked to stop, the notice recorded, and once none
    /// of its work is left, the ending marked complete. Asking a turn to
    /// stop is not the turn having stopped; until its command says so the
    /// grant stays as it is.
    async fn advance(&self, grant: &GuildLaunchGrant, now: &str) -> Result<(), GuildShareError> {
        let launches = &self.launches;
        if let Some(open) = self.open_use(grant).await? {
            let mut open = launches.settle(open, now).await.map_err(unknown)?;
            if open.state == GuildLaunchUseState::Admitted {
                self.refuse_waiting(&open).await?;
                open = launches.settle(open, now).await.map_err(unknown)?;
            }
            if open.state.open() {
                // A waiting command a worker has taken is refused where it
                // is judged. A grant that used up its total stops nothing
                // by having ended.
                let asked = open.state != GuildLaunchUseState::Started
                    || launches.stop(grant, &open, now).await?;
                if asked {
                    self.owe(grant, now).await?;
                }
                return Ok(());
            }
        }
        self.owe(grant, now).await?;
        self.store.finish(&grant.grant_id).await
    }

    /// Refuses the command a use still waits on, unless a worker took it.
    async fn refuse_waiting(&self, waiting: &GuildLaunchUse) -> Result<(), GuildShareError> {
        let Some(id) = &waiting.command_id else {
            return Ok(());
        };
        let command = self
            .launches
            .ledger
            .get_command(id)
            .await
            .map_err(unknown)?
            .ok_or(GuildShareError::Unavailable)?;
        let refused = self
            .queue
            .reject_unclaimed_command(
                id,
                command.revision,
                CommandFailureCode::AuthorityRevoked,
                layer2_core::now_rfc3339(),
            )
            .await;
        match refused {
            Err(CommandLedgerError::Unavailable) => Err(GuildShareError::Unavailable),
            // Taken or changed meanwhile: its holder judges it by the grant.
            _ => Ok(()),
        }
    }

    async fn owe(&self, grant: &GuildLaunchGrant, now: &str) -> Result<(), GuildShareError> {
        let todo = GuildArchiveTodo::owed(grant, now).ok_or(GuildShareError::Unavailable)?;
        self.store.owe(&todo).await
    }
}

// formal: no decision — Construct the fixed unavailable error.
fn unknown<E>(_: E) -> GuildShareError {
    GuildShareError::Unavailable
}

#[cfg(test)]
pub use memory::InMemoryGuildLaunchEndingStore;

#[cfg(test)]
mod memory {
    use super::*;
    use crate::guild_shares::launch::{
        GuildArchiveTodoStore, GuildLaunchEndPhase, GuildLaunchGrantState, GuildLaunchGrantStore,
        InMemoryGuildLaunchGrantStore, InMemoryGuildLaunchUseStore,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The rounds' reads and writes over the in-memory grant and use stores.
    pub struct InMemoryGuildLaunchEndingStore {
        grants: Arc<InMemoryGuildLaunchGrantStore>,
        uses: Arc<InMemoryGuildLaunchUseStore>,
        todos: Mutex<Vec<GuildArchiveTodo>>,
        scans: AtomicUsize,
    }

    impl InMemoryGuildLaunchEndingStore {
        pub fn over(
            grants: Arc<InMemoryGuildLaunchGrantStore>,
            uses: Arc<InMemoryGuildLaunchUseStore>,
        ) -> Self {
            Self {
                grants,
                uses,
                todos: Mutex::default(),
                scans: AtomicUsize::new(0),
            }
        }

        pub fn todos(&self) -> Vec<GuildArchiveTodo> {
            self.todos.lock().unwrap().clone()
        }

        /// Scans made so far.
        pub fn scans(&self) -> usize {
            self.scans.load(Ordering::SeqCst)
        }

        fn page<T>(
            &self,
            mut rows: Vec<(String, T)>,
            after: Option<&str>,
            limit: usize,
        ) -> GuildLaunchScan<T> {
            self.scans.fetch_add(1, Ordering::SeqCst);
            rows.retain(|(key, _)| after.is_none_or(|after| key.as_str() > after));
            rows.sort_by(|a, b| a.0.cmp(&b.0));
            rows.truncate(limit);
            let last = rows.last().map(|(key, _)| key.clone());
            GuildLaunchScan {
                next: last.filter(|_| rows.len() == limit),
                rows: rows.into_iter().map(|(_, row)| row).collect(),
                unreadable: 0,
            }
        }

        fn grants(&self, state: GuildLaunchGrantState) -> Vec<GuildLaunchGrant> {
            let mut rows = self.grants.rows();
            rows.retain(|row| row.state == state);
            rows
        }
    }

    #[async_trait::async_trait]
    impl GuildLaunchEndingStore for InMemoryGuildLaunchEndingStore {
        async fn stopping(
            &self,
            after: Option<&str>,
            limit: usize,
        ) -> Result<GuildLaunchScan<GuildLaunchGrant>, GuildShareError> {
            let stopping = |row: &GuildLaunchGrant| {
                row.end
                    .as_ref()
                    .is_some_and(|end| end.phase == GuildLaunchEndPhase::Stopping)
            };
            let rows = self.grants(GuildLaunchGrantState::Ended);
            let rows = rows.into_iter().filter(stopping);
            let keyed = rows.map(|row| (row.grant_id.as_str().to_owned(), row));
            Ok(self.page(keyed.collect(), after, limit))
        }

        async fn active(
            &self,
            after: Option<&str>,
            limit: usize,
        ) -> Result<GuildLaunchScan<GuildLaunchGrant>, GuildShareError> {
            let rows = self.grants(GuildLaunchGrantState::Active);
            let keyed = rows
                .into_iter()
                .map(|row| (row.share_id.as_str().to_owned(), row));
            Ok(self.page(keyed.collect(), after, limit))
        }

        async fn open_uses(
            &self,
            after: Option<&str>,
            limit: usize,
        ) -> Result<GuildLaunchScan<GuildLaunchUse>, GuildShareError> {
            let rows = self.uses.rows().into_iter().filter(|row| row.state.open());
            let keyed = rows.map(|row| (row.share_id.as_str().to_owned(), row));
            Ok(self.page(keyed.collect(), after, limit))
        }

        async fn exhaust(
            &self,
            grant: &GuildLaunchGrant,
            total: u32,
        ) -> Result<(), GuildShareError> {
            let now = self.grants.now().await?;
            self.grants.amend(&grant.grant_id, |row| {
                if row.admission_fence == grant.admission_fence
                    && row.used_total >= u64::from(total)
                {
                    *row = row.ended(GuildLaunchEndReason::Exhausted, now);
                }
            });
            Ok(())
        }

        async fn owe(&self, todo: &GuildArchiveTodo) -> Result<(), GuildShareError> {
            let mut todos = self.todos.lock().map_err(unknown)?;
            if !todos.iter().any(|owed| owed.grant_id == todo.grant_id) {
                todos.push(todo.clone());
            }
            Ok(())
        }

        async fn finish(&self, id: &GuildLaunchGrantId) -> Result<(), GuildShareError> {
            self.grants.amend(id, |row| {
                if let Some(end) = &mut row.end {
                    end.phase = GuildLaunchEndPhase::Done;
                }
            });
            Ok(())
        }
    }

    #[async_trait::async_trait]
    impl GuildArchiveTodoStore for InMemoryGuildLaunchEndingStore {
        async fn owed(
            &self,
            after: Option<&str>,
            limit: usize,
        ) -> Result<GuildLaunchScan<GuildArchiveTodo>, GuildShareError> {
            let todos = self.todos.lock().map_err(unknown)?.clone();
            let keyed = todos
                .into_iter()
                .map(|todo| (todo.grant_id.as_str().to_owned(), todo));
            Ok(self.page(keyed.collect(), after, limit))
        }

        async fn discharge(&self, id: &GuildLaunchGrantId) -> Result<(), GuildShareError> {
            let mut todos = self.todos.lock().map_err(unknown)?;
            todos.retain(|owed| &owed.grant_id != id);
            Ok(())
        }
    }
}
