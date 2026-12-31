//! Publish one confirmed placement and dispatch work only inside it.

use std::sync::{Arc, Mutex};

use crate::{
    agent_ownership::{
        remaining_ns, ConfirmedMembership, MembershipUpdate, OwnershipCoordinator, OwnershipError,
        ParentPlacement,
    },
    ownership::lease_span_is_live,
    routing::{self, eligible_members, Publication, TopologyPlan},
    shard_lifecycle::{
        shard_bucket_owner, shard_gained_bucket, shard_lane_plan, shard_member_offset,
        shard_member_rank, shard_revision_advance, shard_revision_notice, shard_sample_window,
        standalone_membership, PlacementChange, ShardLanePlan,
    },
};
use cma_sandbox_domain::{
    ownership::{Member, Membership},
    placement::WorkScope,
};
use cma_types::{sandbox_shard_id, SandboxId};
use tokio::{sync::watch, time::Instant};

pub mod assignment;
mod lifecycle_port;

use assignment::{shard_assignments, shard_slot, BUCKETS};

#[derive(Default)]
struct Published {
    sequence: Option<u64>,
    generation: u64,
    revision: u64,
    view: Option<Arc<ShardView>>,
    draining: bool,
}

/// The placement that this process has published for its own dispatch.
pub struct ShardRouter {
    local_instance_id: String,
    standalone: bool,
    published: Mutex<Published>,
    revisions: watch::Sender<u64>,
}

/// Dispatch through the published placement, behind the live membership.
#[derive(Clone)]
pub struct DispatchRouting {
    source: DispatchMembership,
    router: Arc<ShardRouter>,
}

#[derive(Clone)]
enum DispatchMembership {
    Coordinator {
        coordinator: Arc<OwnershipCoordinator>,
        updates: watch::Receiver<MembershipUpdate>,
    },
    Standalone,
}

/// One published placement with its own deadline.
pub struct ShardView {
    sample_sequence: u64,
    routing_generation: u64,
    placement_revision: u64,
    valid_until: Instant,
    members: Vec<Member>,
    assignments: Option<Arc<[usize; BUCKETS]>>,
    assigned_buckets: Arc<[u16]>,
    local_rank: Option<usize>,
}

impl ShardRouter {
    // formal: no decision — Start without a published view.
    pub fn new(local_instance_id: String) -> Self {
        Self {
            local_instance_id,
            standalone: false,
            published: Mutex::new(Published::default()),
            revisions: watch::channel(0).0,
        }
    }

    // formal: core — Admit the sample under the router lock, withdraw the view unless a confirmed sample replaces it, then notify a changed revision. | routing::membership_publication
    pub fn replace_membership(
        &self,
        update: &MembershipUpdate,
        now: Instant,
    ) -> Result<PlacementChange, OwnershipError> {
        let (sequence, generation, sample) = match update {
            MembershipUpdate::Confirmed(sample) => {
                (sample.sequence, sample.routing_generation, Some(sample))
            }
            MembershipUpdate::Unavailable {
                sequence,
                routing_generation,
            } => (*sequence, *routing_generation, None),
        };
        let (result, notify_revision) = {
            let mut published = self.published.lock().expect("shard publication lock");
            let before = published.revision;
            let prior = published.sequence.map(|seen| (seen, published.generation));
            let result = match routing::membership_publication(
                published.draining,
                prior,
                sequence,
                generation,
            ) {
                Publication::Refuse => Err(OwnershipError::Stale),
                Publication::Keep => Ok(PlacementChange::default()),
                Publication::Apply => {
                    let previous_generation = published.generation;
                    published.sequence = Some(sequence);
                    published.generation = generation;
                    match sample {
                        Some(sample) => self
                            .confirm(&mut published, sample, previous_generation, now)
                            .inspect_err(|_| {
                                published.withdraw();
                            }),
                        None => Ok(published.withdraw()),
                    }
                }
            };
            let after = published.revision;
            (result, shard_revision_notice(before, after))
        };
        if let Some(revision) = notify_revision {
            self.revisions.send_replace(revision);
        }
        result
    }

    // formal: core — Check the sample window, the members and the earliest deadline, then install the planned topology. | routing::topology_plan
    fn confirm(
        &self,
        published: &mut Published,
        sample: &ConfirmedMembership,
        previous_generation: u64,
        now: Instant,
    ) -> Result<PlacementChange, OwnershipError> {
        if !shard_sample_window(
            remaining_ns(sample.sample_started_at, now),
            remaining_ns(sample.valid_until, now),
        ) {
            return Err(OwnershipError::Stale);
        }
        let eligible = eligible_members(&sample.membership)?;
        if !standalone_membership(self.standalone, &self.local_instance_id, &eligible) {
            return Err(OwnershipError::Invalid(
                "standalone requires a confirmed local singleton".into(),
            ));
        }
        let valid_until = local_deadline(sample, &eligible)?;
        if !lease_span_is_live(remaining_ns(valid_until, now)) {
            return Err(OwnershipError::Stale);
        }

        let members: Vec<_> = eligible.into_iter().cloned().collect();
        let old = published.view.as_deref().filter(|view| {
            !self.standalone || lease_span_is_live(remaining_ns(view.valid_until, now))
        });
        let plan = routing::topology_plan(
            old.map(|view| view.members.as_slice()),
            &members,
            previous_generation,
            sample.routing_generation,
        );
        let (revised, local_rank, (assignments, assigned_buckets)) = match plan {
            TopologyPlan::Refuse => {
                return Err(OwnershipError::Invalid(
                    "routing topology changed without a new generation".into(),
                ));
            }
            TopologyPlan::Reuse { revised } => {
                let view = old.expect("assignment reuse requires an existing view");
                (
                    revised,
                    view.local_rank,
                    (view.assignments.clone(), view.assigned_buckets.clone()),
                )
            }
            TopologyPlan::Rebuild => {
                let rank = shard_member_rank(&self.local_instance_id, &members);
                let (table, assigned) = shard_assignments(members.len(), rank);
                (true, rank, (table.map(Arc::new), assigned.into()))
            }
        };
        let previous_buckets = old.map(ShardView::my_assigned_buckets).unwrap_or_default();
        let wake_local_lanes = match shard_lane_plan(
            revised,
            assigned_buckets.len(),
            previous_generation,
            sample.routing_generation,
        ) {
            ShardLanePlan::Quiet => false,
            ShardLanePlan::CompareAssignments => {
                shard_gained_bucket(previous_buckets, &assigned_buckets)
            }
            ShardLanePlan::Wake => true,
        };
        published.revision = shard_revision_advance(published.revision, revised)
            .unwrap_or_else(|| published.revision + 1);
        metrics::gauge!("cma_shard_owned_buckets").set(assigned_buckets.len() as f64);
        published.view = Some(Arc::new(ShardView {
            sample_sequence: sample.sequence,
            routing_generation: sample.routing_generation,
            placement_revision: published.revision,
            valid_until,
            members,
            assignments,
            assigned_buckets,
            local_rank,
        }));
        Ok(PlacementChange {
            revised,
            wake_local_lanes,
        })
    }

    // formal: core — Read the published view without a newer sample. | routing::snapshot_publication
    pub fn snapshot(&self, requested_at: Instant) -> Option<Arc<ShardView>> {
        self.snapshot_for(requested_at, None)
    }

    // formal: core — Under the router lock, refresh the view only within its generation, then require it to be live now and at the request. | routing::snapshot_publication
    fn snapshot_for(
        &self,
        requested_at: Instant,
        latest: Option<&ConfirmedMembership>,
    ) -> Option<Arc<ShardView>> {
        let mut published = self.published.lock().expect("shard publication lock");
        if let Some(sample) = latest {
            let view = published.view.as_ref()?;
            // A heartbeat can reach the coordinator before the router task runs.
            // Only the current topology may reuse the published assignments.
            match routing::snapshot_publication(
                !view.assigned_buckets.is_empty(),
                view.sample_sequence,
                view.routing_generation,
                sample.sequence,
                sample.routing_generation,
            ) {
                Publication::Refuse => return None,
                Publication::Keep => {}
                Publication::Apply => {
                    self.confirm(
                        &mut published,
                        sample,
                        sample.routing_generation,
                        Instant::now(),
                    )
                    .ok()?;
                    published.sequence = Some(sample.sequence);
                }
            }
        }
        let now = Instant::now();
        let view = published.view.as_ref()?;
        if !lease_span_is_live(remaining_ns(view.valid_until, now)) {
            metrics::gauge!("cma_shard_owned_buckets").set(0);
            return None;
        }
        lease_span_is_live(remaining_ns(view.valid_until, requested_at)).then(|| view.clone())
    }

    /// Synchronously and permanently withdraw this generation's dispatch scope.
    // formal: core — Refuse every later sample, withdraw the view and notify a changed revision after the lock. | shard_lifecycle::shard_revision_notice
    pub fn drain(&self) {
        let notify_revision = {
            let mut published = self.published.lock().expect("shard publication lock");
            let before = published.revision;
            published.draining = true;
            published.withdraw();
            shard_revision_notice(before, published.revision)
        };
        if let Some(revision) = notify_revision {
            self.revisions.send_replace(revision);
        }
    }
}

impl DispatchRouting {
    // formal: no decision — Subscribe to the revisions of the shared router.
    pub fn subscribe_placement_revision(&self) -> watch::Receiver<u64> {
        self.router.revisions.subscribe()
    }

    // formal: no decision — Dispatch behind the coordinator's readiness and its live membership.
    pub fn new(coordinator: Arc<OwnershipCoordinator>, router: Arc<ShardRouter>) -> Self {
        Self {
            source: DispatchMembership::Coordinator {
                updates: coordinator.subscribe_membership(),
                coordinator,
            },
            router,
        }
    }

    /// The generation owner publishes confirmations and drains through the shared router.
    // formal: no decision — Build a router that accepts only its own confirmed member, and dispatch from it.
    pub fn standalone(local_instance_id: String) -> (Arc<ShardRouter>, Self) {
        let router = Arc::new(ShardRouter {
            standalone: true,
            ..ShardRouter::new(local_instance_id)
        });
        (router.clone(), Self::from_publisher(router))
    }

    /// Dispatch what the owner of this router publishes. There is no coordinator to
    /// ask: the owner publishes every confirmation and drains the router itself.
    // formal: no decision — Dispatch from the router's own published view.
    pub fn from_publisher(router: Arc<ShardRouter>) -> Self {
        Self {
            source: DispatchMembership::Standalone,
            router,
        }
    }

    // formal: core — Read through the live membership of the coordinator, or the view that the generation owner published. | ownership::lease_span_is_live
    pub fn snapshot(&self, now: Instant) -> Option<Arc<ShardView>> {
        let DispatchMembership::Coordinator {
            coordinator,
            updates,
        } = &self.source
        else {
            return self.router.snapshot(now);
        };
        dispatch_current(
            updates,
            now,
            || coordinator.is_ready(),
            |sample, now| self.router.snapshot_for(now, Some(sample)),
        )
    }

    // formal: core — Ask the coordinator for a placement that outlasts the grant and publish that same sample. | routing::membership_publication
    pub async fn refresh_placement_view(&self, min_remaining: std::time::Duration) -> bool {
        let DispatchMembership::Coordinator { coordinator, .. } = &self.source else {
            return false;
        };
        let Ok(fresh) = coordinator.refresh_placement_for_grant(min_remaining).await else {
            return false;
        };
        self.router
            .replace_membership(&MembershipUpdate::Confirmed(fresh), Instant::now())
            .is_ok()
    }
}

// formal: core — Sample readiness and the watch in their original order, keep the guard through selection, and apply strict live spans. | ownership::lease_span_is_live
fn dispatch_current<T>(
    updates: &watch::Receiver<MembershipUpdate>,
    now: Instant,
    is_ready: impl FnOnce() -> bool,
    select: impl FnOnce(&ConfirmedMembership, Instant) -> Option<T>,
) -> Option<T> {
    // Heartbeat holds the member deadline while publishing. Check readiness without the watch guard.
    if !is_ready() || updates.has_changed().is_err() {
        return None;
    }
    // Hold the last watch read through selection so membership cannot change before it.
    let latest = updates.borrow();
    let sampled_at = Instant::now();
    let now = if lease_span_is_live(remaining_ns(sampled_at, now)) {
        sampled_at
    } else {
        now
    };
    let MembershipUpdate::Confirmed(sample) = &*latest else {
        return None;
    };
    if !lease_span_is_live(remaining_ns(sample.valid_until, now)) {
        return None;
    }
    select(sample, now)
        .filter(|_| lease_span_is_live(remaining_ns(sample.valid_until, Instant::now())))
}

impl Published {
    // formal: core — Withdraw the retained view, apply its revision and publish the existing zero-bucket gauge. | shard_lifecycle::shard_revision_advance
    fn withdraw(&mut self) -> PlacementChange {
        let revised = self.view.take().is_some();
        self.revision =
            shard_revision_advance(self.revision, revised).unwrap_or_else(|| self.revision + 1);
        metrics::gauge!("cma_shard_owned_buckets").set(0);
        PlacementChange {
            revised,
            wake_local_lanes: false,
        }
    }
}

impl ShardView {
    // formal: no decision — Return the sequence of the published sample.
    pub fn sample_sequence(&self) -> u64 {
        self.sample_sequence
    }

    // formal: no decision — Return the published revision.
    pub fn placement_revision(&self) -> u64 {
        self.placement_revision
    }

    // formal: no decision — Return the earliest deadline of the view.
    pub fn valid_until(&self) -> Instant {
        self.valid_until
    }

    // formal: core — Borrow the published table and member rows for the exact owner lookup. | shard_lifecycle::shard_bucket_owner
    pub fn owner_of(&self, bucket: u16) -> Option<&Member> {
        shard_bucket_owner(
            self.assignments.as_deref().map(|table| table.as_slice()),
            &self.members,
            bucket,
        )
    }

    /// Only live, compatible, non-draining members enter a view. Its deadline
    /// is capped at the earliest of their expirations.
    // formal: core — Look for the exact identity among the members of the view. | shard_lifecycle::shard_member_rank
    pub fn contains_member(&self, instance: &str) -> bool {
        shard_member_rank(instance, &self.members).is_some()
    }

    // formal: no decision — Borrow the buckets of the local member.
    pub fn my_assigned_buckets(&self) -> &[u16] {
        &self.assigned_buckets
    }

    // formal: core — Pass the published local rank. | routing::is_rank_zero
    pub fn is_rank_zero(&self) -> bool {
        routing::is_rank_zero(self.local_rank)
    }

    // formal: core — Pass the published members, local rank, buckets and revision. | routing::work_scope
    pub fn work_scope(&self) -> Option<WorkScope<'_>> {
        routing::work_scope(
            &self.members,
            self.local_rank,
            self.my_assigned_buckets(),
            self.placement_revision(),
        )
    }
}

impl ParentPlacement for ShardRouter {
    // formal: core — Ask for the preferred member of the parent in this membership. | shard_router::assignment::shard_slot
    fn preferred_member<'a>(
        &self,
        parent: &SandboxId,
        membership: &'a Membership,
    ) -> Result<Option<&'a Member>, OwnershipError> {
        preferred_member(parent, membership)
    }
}

/// The eligible member that the parent's bucket selects.
// formal: core — Give the parent's durable bucket its slot among the eligible members. | shard_router::assignment::shard_slot
pub fn preferred_member<'a>(
    parent: &SandboxId,
    membership: &'a Membership,
) -> Result<Option<&'a Member>, OwnershipError> {
    let members = eligible_members(membership)?;
    let slot = shard_slot(sandbox_shard_id(parent.as_str()), members.len());
    Ok(slot.map(|slot| members[slot]))
}

// formal: core — Project the proved member offset through checked Tokio addition and retain the earliest deadline. | shard_lifecycle::shard_member_offset
fn local_deadline(
    sample: &ConfirmedMembership,
    eligible: &[&Member],
) -> Result<Instant, OwnershipError> {
    let mut deadline = sample.valid_until;
    for member in eligible {
        let remaining = shard_member_offset(sample.membership.now_ms, member.expires_at_ms);
        let projected = sample
            .sample_started_at
            .checked_add(std::time::Duration::from_millis(remaining))
            .ok_or_else(|| OwnershipError::Invalid("member expiry out of range".into()))?;
        if lease_span_is_live(remaining_ns(deadline, projected)) {
            deadline = projected;
        }
    }
    Ok(deadline)
}

#[cfg(test)]
mod tests;
