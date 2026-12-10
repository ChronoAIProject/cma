use std::sync::{Arc, Mutex};

use layer2_core::{
    agent_ownership::{
        ConfirmedMembership, Member, Membership, MembershipUpdate, OwnershipCoordinator,
        OwnershipError, ParentPlacement, WorkScope,
    },
    sandbox_shard_id, SandboxId, SHARD_BUCKET_COUNT,
};
use tokio::{sync::watch, time::Instant};

mod lifecycle;

const BUCKETS: usize = SHARD_BUCKET_COUNT as usize;

#[derive(Debug, Default, Eq, PartialEq)]
pub(crate) struct PlacementChange {
    pub(crate) revised: bool,
    pub(crate) wake_local_lanes: bool,
}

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
            let result = if published.draining {
                Err(OwnershipError::Stale)
            } else if let Some(previous) = published.sequence {
                if sequence == previous && generation == published.generation {
                    Ok(PlacementChange::default())
                } else if sequence <= previous || generation < published.generation {
                    Err(OwnershipError::Stale)
                } else {
                    self.apply_membership(&mut published, sequence, generation, sample, now)
                }
            } else {
                self.apply_membership(&mut published, sequence, generation, sample, now)
            };
            let after = published.revision;
            (result, (after != before).then_some(after))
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

    fn confirm(
        &self,
        published: &mut Published,
        sample: &ConfirmedMembership,
        previous_generation: u64,
        now: Instant,
    ) -> Result<PlacementChange, OwnershipError> {
        if sample.sample_started_at > now || sample.valid_until <= now {
            return Err(OwnershipError::Stale);
        }
        let eligible = eligible_members(&sample.membership)?;
        if self.standalone
            && !matches!(eligible.as_slice(), [member] if member.instance_id == self.local_instance_id)
        {
            return Err(OwnershipError::Invalid(
                "standalone requires a confirmed local singleton".into(),
            ));
        }
        let valid_until = local_deadline(sample, &eligible)?;
        if valid_until <= now {
            return Err(OwnershipError::Stale);
        }

        let members: Vec<_> = eligible.into_iter().cloned().collect();
        let old = published
            .view
            .as_deref()
            .filter(|view| !self.standalone || now < view.valid_until);
        let same_members = old.is_some_and(|view| {
            view.members
                .iter()
                .map(|member| &member.instance_id)
                .eq(members.iter().map(|member| &member.instance_id))
        });
        let same_generation = sample.routing_generation == previous_generation;
        if old.is_some() && !same_members && same_generation {
            return Err(OwnershipError::Invalid(
                "routing topology changed without a new generation".into(),
            ));
        }

        let revised = !same_generation || !same_members;
        let local_rank = members
            .iter()
            .position(|member| member.instance_id == self.local_instance_id);
        let (assignments, assigned_buckets) = match old.filter(|_| same_members) {
            Some(view) => (view.assignments.clone(), view.assigned_buckets.clone()),
            None => assignments(members.len(), local_rank),
        };
        let previous_buckets = old.map(ShardView::my_assigned_buckets).unwrap_or_default();
        // The last value of a watch can hide a loss and regain of the same buckets.
        let missed_generation = sample
            .routing_generation
            .saturating_sub(previous_generation)
            > 1;
        let wake_local_lanes = revised
            && !assigned_buckets.is_empty()
            && (missed_generation
                || assigned_buckets
                    .iter()
                    .any(|bucket| previous_buckets.binary_search(bucket).is_err()));
        if revised {
            published.revision += 1;
        }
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
        let published = self.published.lock().expect("shard publication lock");
        let now = Instant::now();
        let view = published.view.as_ref()?;
        if now >= view.valid_until {
            metrics::gauge!("cma_shard_owned_buckets").set(0);
            return None;
        }
        (requested_at < view.valid_until).then(|| view.clone())
    }

    /// Synchronously and permanently withdraw this generation's dispatch scope.
    pub(crate) fn drain(&self) {
        let notify_revision = {
            let mut published = self.published.lock().expect("shard publication lock");
            let before = published.revision;
            published.draining = true;
            published.withdraw();
            (published.revision != before).then_some(published.revision)
        };
        if let Some(revision) = notify_revision {
            self.revisions.send_replace(revision);
        }
    }
}

impl DispatchRouting {
    #[cfg(test)]
    pub(crate) async fn register_test_member(
        store: Arc<crate::store::agent_ownership::MongoAgentOwnership>,
        member_id: &str,
    ) -> (Arc<OwnershipCoordinator>, Self) {
        let member = Member {
            instance_id: member_id.into(),
            protocol: layer2_core::agent_ownership::PROTOCOL_VERSION,
            relay_address: "https://example.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        };
        let coordinator = OwnershipCoordinator::register(store, member).await.unwrap();
        let router = Arc::new(ShardRouter::new(member_id.into()));
        router
            .replace_membership(&coordinator.subscribe_membership().borrow(), Instant::now())
            .unwrap();
        let routing = Self::new(coordinator.clone(), router);
        (coordinator, routing)
    }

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
        let select = |generation, now| {
            self.router.snapshot(now).filter(|view| {
                view.routing_generation == generation
                    && !view.assigned_buckets.is_empty()
                    && Instant::now() < view.valid_until
            })
        };
        dispatch_current(updates, now, || coordinator.is_ready(), select)
    }

    /// Re-sample committed membership before replacing an Active Sandbox's owner.
    pub(crate) async fn confirm_receiver_placement(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &SandboxId,
    ) -> bool {
        if let DispatchMembership::Coordinator {
            coordinator,
            updates,
        } = &self.source
        {
            if coordinator.refresh_membership_view().await.is_err() {
                return false;
            }
            if self
                .router
                .replace_membership(&updates.borrow(), Instant::now())
                .is_err()
            {
                return false;
            }
        }
        self.snapshot(Instant::now()).is_some_and(|view| {
            view.work_scope().is_some_and(|current| {
                current.member_instance_id == scope.member_instance_id
                    && current.protocol == scope.protocol
                    && current.placement_revision == scope.placement_revision
                    && current
                        .buckets
                        .binary_search(&sandbox_shard_id(sandbox.as_str()))
                        .is_ok()
            })
        })
    }
}

fn dispatch_current<T>(
    updates: &watch::Receiver<MembershipUpdate>,
    now: Instant,
    is_ready: impl FnOnce() -> bool,
    select: impl FnOnce(u64, Instant) -> Option<T>,
) -> Option<T> {
    let generation = match &*updates.borrow() {
        MembershipUpdate::Confirmed(sample) => sample.routing_generation,
        MembershipUpdate::Unavailable { .. } => return None,
    };
    // Heartbeat holds the member deadline while publishing. Check readiness without the watch guard.
    if !is_ready() || updates.has_changed().is_err() {
        return None;
    }
    // Hold the last watch read through selection so membership cannot change before it.
    let latest = updates.borrow();
    let now = now.max(Instant::now());
    let MembershipUpdate::Confirmed(sample) = &*latest else {
        return None;
    };
    if sample.routing_generation != generation || now >= sample.valid_until {
        return None;
    }
    select(generation, now).filter(|_| Instant::now() < sample.valid_until)
}

impl Published {
    fn withdraw(&mut self) -> PlacementChange {
        let revised = self.view.take().is_some();
        if revised {
            self.revision += 1;
        }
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

    pub(crate) fn owner_of(&self, bucket: u16) -> Option<&Member> {
        let slot = *self.assignments.as_ref()?.get(usize::from(bucket))?;
        self.members.get(slot)
    }

    pub(crate) fn my_assigned_buckets(&self) -> &[u16] {
        &self.assigned_buckets
    }

    pub(crate) fn is_rank_zero(&self) -> bool {
        self.local_rank == Some(0)
    }

    pub(crate) fn work_scope(&self) -> Option<WorkScope<'_>> {
        let member = self.members.get(self.local_rank?)?;
        Some(WorkScope {
            member_instance_id: &member.instance_id,
            protocol: member.protocol,
            buckets: self.my_assigned_buckets(),
            placement_revision: self.placement_revision(),
        })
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

fn eligible_members(membership: &Membership) -> Result<Vec<&Member>, OwnershipError> {
    membership.require_compatible()?;
    let mut members: Vec<_> = membership.members.iter().collect();
    members.sort_unstable_by(|left, right| left.instance_id.cmp(&right.instance_id));
    if members.iter().any(|member| member.instance_id.is_empty())
        || members
            .windows(2)
            .any(|pair| pair[0].instance_id == pair[1].instance_id)
    {
        return Err(OwnershipError::Invalid(
            "invalid or duplicate membership identity".into(),
        ));
    }
    members.retain(|member| member.is_live(membership.now_ms) && !member.draining);
    Ok(members)
}

fn local_deadline(
    sample: &ConfirmedMembership,
    eligible: &[&Member],
) -> Result<Instant, OwnershipError> {
    eligible
        .iter()
        .try_fold(sample.valid_until, |deadline, member| {
            let remaining = member
                .expires_at_ms
                .saturating_sub(sample.membership.now_ms);
            let projected = sample
                .sample_started_at
                .checked_add(std::time::Duration::from_millis(remaining as u64))
                .ok_or_else(|| OwnershipError::Invalid("member expiry out of range".into()))?;
            Ok(deadline.min(projected))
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
        key = key.wrapping_mul(2_862_933_555_777_941_757).wrapping_add(1);
        next = (((previous as u64 + 1) << 31) / ((key >> 33) + 1)) as usize;
    }
    previous
}

#[cfg(test)]
mod tests;
