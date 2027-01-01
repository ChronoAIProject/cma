use super::*;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::OwnershipCoordinator;

pub(super) struct ControlPickup {
    store: Arc<MongoSandboxStore>,
    ownership: Option<Arc<OwnershipCoordinator>>,
    pub(super) cursor: Option<(String, String)>,
}

impl CommandScheduler {
    pub(crate) fn with_control_pickup(
        mut self,
        store: Arc<MongoSandboxStore>,
        ownership: Option<Arc<OwnershipCoordinator>>,
    ) -> Self {
        self.pickup = Some(ControlPickup {
            store,
            ownership,
            cursor: None,
        });
        self
    }
}

impl ScheduledWork {
    pub(super) fn can_poll_controls(&self) -> bool {
        self.has_control_capacity()
            && !self.queued.iter().any(|item| item.interrupt)
            && !self
                .kinds
                .values()
                .any(|kind| matches!(kind, TaskKind::ControlPickup))
    }

    // A committed interrupt must still be discoverable while a stale ordinary page is pending
    // or after its post-commit wake was lost. Both reads feed the same bounded execution queue.
    pub(super) async fn poll_controls(&mut self) -> bool {
        let Some(pickup) = &self.pickup else {
            return false;
        };
        if !self.can_poll_controls() {
            return true;
        }
        let store = pickup.store.clone();
        let owners = match &pickup.ownership {
            Some(owner) if owner.is_ready() => {
                let ids: Vec<_> = owner
                    .owned()
                    .await
                    .into_iter()
                    .filter(|authority| authority.is_current())
                    .map(|authority| authority.token.agent_id.to_string())
                    .collect();
                if ids.is_empty() {
                    return false;
                }
                Some(ids)
            }
            Some(_) => return false,
            None => None,
        };
        let cursor = pickup.cursor.clone();
        let task = self.tasks.spawn(async move {
            let (items, next) = crate::worker_supervision::discover(
                None,
                store.pending_interrupts(owners, cursor, PAGE_SIZE),
                CommandLedgerError::Unavailable,
            )
            .await?;
            Ok(TaskOutput::Controls(items, next))
        });
        self.kinds.insert(task.id(), TaskKind::ControlPickup);
        true
    }

    pub(super) fn enqueue(&mut self, items: Vec<ScheduledAgentCommand>) {
        let queued: BTreeSet<_> = self.queued.iter().map(|item| item.id.clone()).collect();
        self.queued.extend(
            items
                .into_iter()
                .filter(|item| {
                    !queued.contains(&item.id)
                        && !self.in_flight.contains(&item.id)
                        && !self
                            .not_before
                            .get(&item.id)
                            .is_some_and(|(until, _)| *until > Instant::now())
                })
                .filter(|item| {
                    let skip = item.dispatched
                        && (item.reconcile_current || item.streaming_progress)
                        && self.reconciliation.current(
                            &item.id,
                            Instant::now(),
                            item.streaming_progress,
                        );
                    if skip {
                        cma_core_store::agent_commands::reconcile_telemetry::Outcome::SkippedCurrent.record();
                    }
                    !skip
                }),
        );
    }
}
