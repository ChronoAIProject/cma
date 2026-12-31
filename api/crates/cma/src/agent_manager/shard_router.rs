use std::sync::{Arc, Mutex};

use cma_operation_runner::{
    agent_ownership::remaining_ns,
    ownership::lease_span_is_live,
    routing::{self, eligible_members, Publication, TopologyPlan},
    shard_lifecycle::{
        shard_bucket_owner, shard_gained_bucket, shard_jump_step, shard_lane_plan,
        shard_member_offset, shard_member_rank, shard_revision_advance, shard_revision_notice,
        shard_sample_window, standalone_membership, PlacementChange, ShardLanePlan,
    },
};
use layer2_core::{
    agent_ownership::{
        ConfirmedMembership, Member, Membership, MembershipUpdate, OwnershipCoordinator,
        OwnershipError, ParentPlacement, WorkScope,
    },
    sandbox_shard_id, SandboxId, SHARD_BUCKET_COUNT,
};
use tokio::{sync::watch, time::Instant};

#[path = "shard_router/lifecycle_port.rs"]
mod lifecycle;

const BUCKETS: usize = SHARD_BUCKET_COUNT as usize;

#[derive(Default)]
struct Published {
    sequence: Option<u64>,
    generation: u64,
    revision: u64,
    view: Option<Arc<ShardView>>,
    draining: bool,
}

pub(crate) struct ShardRouter {
    local_instance_id: String,
    standalone: bool,
    published: Mutex<Published>,
    revisions: watch::Sender<u64>,
}

#[derive(Clone)]
pub(crate) struct DispatchRouting {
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

pub(crate) struct ShardView {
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
    pub(crate) fn new(local_instance_id: String) -> Self {
        Self {
            local_instance_id,
            standalone: false,
            published: Mutex::new(Published::default()),
            revisions: watch::channel(0).0,
        }
    }

    // formal: blocked — The router lock and Tokio watch carry the publication effects. The runner decides sample admission. | duplicate_publication_preserves_view_and_drain_refuses_even_that_duplicate
    pub(crate) fn replace_membership(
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
                    self.apply_membership(&mut published, sequence, generation, sample, now)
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

    fn apply_membership(
        &self,
        published: &mut Published,
        sequence: u64,
        generation: u64,
        sample: Option<&ConfirmedMembership>,
        now: Instant,
    ) -> Result<PlacementChange, OwnershipError> {
        let previous_generation = published.generation;
        published.sequence = Some(sequence);
        published.generation = generation;
        let Some(sample) = sample else {
            return Ok(published.withdraw());
        };
        self.confirm(published, sample, previous_generation, now)
            .inspect_err(|_| {
                published.withdraw();
            })
    }

    // formal: blocked — Project membership and times under the router lock, then install the proved topology plan. | unchanged_identities_reuse_assignments_and_a_same_generation_change_withdraws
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
        let old = published
            .view
            .as_deref()
            .filter(|view| !self.standalone || lease_span_is_live(remaining_ns(view.valid_until, now)));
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
                (true, rank, assignments(members.len(), rank))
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

    pub(crate) fn snapshot(&self, requested_at: Instant) -> Option<Arc<ShardView>> {
        self.snapshot_for(requested_at, None)
    }

    // formal: blocked — The router holds the lock and observes Tokio deadlines while applying the snapshot publication decision. | snapshot_refresh_requires_the_same_generation_and_a_nonempty_local_assignment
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
    pub(crate) fn drain(&self) {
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
    pub(crate) fn subscribe_placement_revision(&self) -> watch::Receiver<u64> {
        self.router.revisions.subscribe()
    }
    pub(crate) fn new(coordinator: Arc<OwnershipCoordinator>, router: Arc<ShardRouter>) -> Self {
        Self {
            source: DispatchMembership::Coordinator {
                updates: coordinator.subscribe_membership(),
                coordinator,
            },
            router,
        }
    }

    /// The generation owner publishes confirmations and drains through the shared router.
    pub(crate) fn standalone(local_instance_id: String) -> (Arc<ShardRouter>, Self) {
        let router = Arc::new(ShardRouter {
            standalone: true,
            ..ShardRouter::new(local_instance_id)
        });
        let dispatch = Self {
            source: DispatchMembership::Standalone,
            router: router.clone(),
        };
        (router, dispatch)
    }

    pub(crate) fn snapshot(&self, now: Instant) -> Option<Arc<ShardView>> {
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

    pub(crate) async fn refresh_placement_view(&self, min_remaining: std::time::Duration) -> bool {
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
        self.revision = shard_revision_advance(self.revision, revised)
            .unwrap_or_else(|| self.revision + 1);
        metrics::gauge!("cma_shard_owned_buckets").set(0);
        PlacementChange {
            revised,
            wake_local_lanes: false,
        }
    }
}

impl ShardView {
    pub(crate) fn sample_sequence(&self) -> u64 {
        self.sample_sequence
    }

    pub(crate) fn placement_revision(&self) -> u64 {
        self.placement_revision
    }

    pub(crate) fn valid_until(&self) -> Instant {
        self.valid_until
    }

    // formal: core — Borrow the published table and member rows for the exact owner lookup. | shard_lifecycle::shard_bucket_owner
    pub(crate) fn owner_of(&self, bucket: u16) -> Option<&Member> {
        shard_bucket_owner(
            self.assignments.as_deref().map(|table| table.as_slice()),
            &self.members,
            bucket,
        )
    }

    /// Only live, compatible, non-draining members enter a view. Its deadline
    /// is capped at the earliest of their expirations.
    pub(crate) fn contains_member(&self, instance: &str) -> bool {
        self.members
            .binary_search_by(|member| member.instance_id.as_str().cmp(instance))
            .is_ok()
    }

    pub(crate) fn my_assigned_buckets(&self) -> &[u16] {
        &self.assigned_buckets
    }

    // formal: blocked — ShardView contains Tokio Instant and Arc assignment state. The runner proves the rank decision. | all_1024_buckets_partition_identically_under_member_permutation
    pub(crate) fn is_rank_zero(&self) -> bool {
        routing::is_rank_zero(self.local_rank)
    }

    // formal: blocked — Arc-backed view data comes from the locked router snapshot. The imported runner proves projection of the observed member, buckets and revision. | publication_refuses_live_protocol_mismatch_before_invalid_identity
    pub(crate) fn work_scope(&self) -> Option<WorkScope<'_>> {
        routing::work_scope(
            &self.members,
            self.local_rank,
            self.my_assigned_buckets(),
            self.placement_revision(),
        )
    }
}

impl ParentPlacement for ShardRouter {
    fn preferred_member<'a>(
        &self,
        parent: &SandboxId,
        membership: &'a Membership,
    ) -> Result<Option<&'a Member>, OwnershipError> {
        preferred_member(parent, membership)
    }
}

pub(crate) fn preferred_member<'a>(
    parent: &SandboxId,
    membership: &'a Membership,
) -> Result<Option<&'a Member>, OwnershipError> {
    let members = eligible_members(membership)?;
    Ok((!members.is_empty()).then(|| {
        let bucket = sandbox_shard_id(parent.as_str());
        members[jump_bucket(bucket, members.len())]
    }))
}

// formal: core — Project the proved member offset through checked Tokio addition and retain the earliest deadline. | shard_lifecycle::shard_member_offset
fn local_deadline(
    sample: &ConfirmedMembership,
    eligible: &[&Member],
) -> Result<Instant, OwnershipError> {
    eligible
        .iter()
        .try_fold(sample.valid_until, |deadline, member| {
            let remaining = shard_member_offset(sample.membership.now_ms, member.expires_at_ms);
            let projected = sample
                .sample_started_at
                .checked_add(std::time::Duration::from_millis(remaining))
                .ok_or_else(|| OwnershipError::Invalid("member expiry out of range".into()))?;
            Ok(if lease_span_is_live(remaining_ns(deadline, projected)) {
                projected
            } else {
                deadline
            })
        })
}

fn assignments(
    member_count: usize,
    local_rank: Option<usize>,
) -> (Option<Arc<[usize; BUCKETS]>>, Arc<[u16]>) {
    if member_count == 0 {
        return (None, Arc::from([]));
    }
    let mut assigned = Vec::new();
    let mut table = [0; BUCKETS];
    for bucket in 0..SHARD_BUCKET_COUNT {
        let slot = jump_bucket(bucket, member_count);
        table[usize::from(bucket)] = slot;
        if Some(slot) == local_rank {
            assigned.push(bucket);
        }
    }
    (Some(Arc::new(table)), assigned.into())
}

// Lamping and Veach's Jump Consistent Hash recurrence with integer floors.
fn jump_bucket(bucket: u16, member_count: usize) -> usize {
    let mut key = u64::from(bucket);
    let mut previous = 0;
    let mut next = 0;
    while next < member_count {
        previous = next;
        let (updated_key, jump) = shard_jump_step(key, previous as u64);
        key = updated_key;
        next = jump as usize;
    }
    previous
}

#[cfg(test)]
mod tests;
