//! Route one read to the member that holds its custody, and renew or acquire the custody when needed.
use super::{route_seen, rules::*, token_facts};
use crate::agent_observation_lease::{
    acquisition::{acquire, AcquisitionSource, ObservationClaim},
    custody::{
        self, extend_retained, needs_renewal, serving_member, ObservationDestination,
        ObservationDestinationError,
    },
    read, unavailable,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{Member, Membership, OwnershipError, STORE_DEADLINE_MS},
    ids::AgentId,
    sandbox::{agent_observation::AgentObservationToken, store::SandboxStoreError, Agent},
    SandboxId,
};
use mongodb::bson::doc;
use std::time::Duration;
use tokio::time::Instant;

/// Name the member that owns the native effects of this Agent.
pub type ReadNativeOwner<S> =
    for<'a> fn(&'a S, &'a AgentId) -> BoxFuture<'a, Result<Option<String>, OwnershipError>>;

/// Read the Agent that the request names.
pub type ReadRoutedAgent<S> =
    for<'a> fn(&'a S, &'a AgentId) -> BoxFuture<'a, Result<Option<Agent>, SandboxStoreError>>;

/// Choose the member that the placement prefers for the Agents of this Sandbox.
pub type PreferMember =
    for<'a> fn(&SandboxId, &'a Membership) -> Result<Option<&'a Member>, OwnershipError>;

/// The rows of the store, and what the application still owns of the route of a read.
pub struct RoutingSource<'a, S> {
    pub acquisition: AcquisitionSource<'a, S>,
    /// Whether this process still is a confirmed member.
    pub confirmed_member: fn(&S) -> bool,
    pub native_owner: ReadNativeOwner<S>,
    pub agent: ReadRoutedAgent<S>,
    pub preferred_member: PreferMember,
}

/// What the stored custody answers, and the membership that this answer was read with.
struct RetainedRoute {
    routed: Option<Result<ObservationDestination, ObservationDestinationError>>,
    token: Option<AgentObservationToken>,
    membership: Membership,
}

// formal: core — Refuse a read while this process is no confirmed member. | Layer 2 ownership coordinator | One read counts as a cohort of one. | agent_observation_lease::observer::rules::cohort_admitted
fn require_member<S>(source: &RoutingSource<'_, S>) -> Result<(), ObservationDestinationError> {
    let confirmed = (source.confirmed_member)(source.acquisition.store);
    if cohort_admitted(confirmed, 1, 1, 1) {
        Ok(())
    } else {
        Err(ObservationDestinationError::MemberUnavailable)
    }
}

// formal: core — Route the read by the stored custody while it lives. | MongoDB driver, BSON getters and Layer 2 membership | Renew a custody near its end first, then read the membership again. Also decided by agent_observation_lease::observer::rules::renews_first. | agent_observation_lease::observer::rules::retained_custody
async fn retained_route<S: Sync>(
    source: &RoutingSource<'_, S>,
    id: &AgentId,
    created_at: &str,
    acquires: bool,
    started: Instant,
) -> Result<RetainedRoute, ObservationDestinationError> {
    let AcquisitionSource {
        store,
        core,
        membership,
        ..
    } = source.acquisition;
    let mut route = RetainedRoute {
        routed: None,
        token: None,
        membership: membership(store).await?,
    };
    let observers = core.observation_rows();
    let stored = observers.find_one(doc! {"_id": id.as_str()}).await;
    let Some(row) = stored.map_err(unavailable)? else {
        return Ok(route);
    };
    let mut lease = read(&row)?;
    match retained_custody(
        &lease.token.created_at,
        created_at,
        lease.expires,
        route.membership.now_ms,
    ) {
        RetainedCustody::Other => {
            return Err(unavailable("read custody incarnation changed").into());
        }
        RetainedCustody::Ended => return Ok(route),
        RetainedCustody::Live => {}
    }
    let token = lease.token.clone();
    if renews_first(acquires, needs_renewal(&lease, &route.membership)) {
        let Some(extended) = extend_retained(&observers, &token).await? else {
            return Ok(route);
        };
        route.membership = membership(store).await?;
        require_member(source)?;
        lease = read(&extended)?;
    }
    route.routed = Some(custody::destination(
        lease,
        created_at,
        &route.membership,
        started,
    ));
    route.token = Some(token);
    Ok(route)
}

/// Route one read. A forwarded request does not acquire: it verifies the custody that the first
/// member chose. Replacing an owner there could turn one public attempt into two acquisitions.
// formal: core — Answer from the stored custody, or acquire one on the member of the native owner or of the placement. | MongoDB driver, clock and Layer 2 membership | Reading a stopped Agent's log never acquires or renews a native effect lease. Also decided by agent_observation_lease::observer::rules::same_incarnation, agent_observation_lease::observer::rules::reading_member, agent_observation_lease::observer::rules::custody_reselected. | agent_observation_lease::observer::rules::route_step
pub async fn resolve_destination<S: Sync>(
    source: &RoutingSource<'_, S>,
    id: &AgentId,
    created_at: &str,
    acquires: bool,
) -> Result<ObservationDestination, ObservationDestinationError> {
    let started = Instant::now();
    require_member(source)?;
    let RetainedRoute {
        routed,
        token,
        membership,
    } = retained_route(source, id, created_at, acquires, started).await?;
    let replace = match route_step(acquires, route_seen(routed.as_ref())) {
        RouteStep::Answer => {
            return routed.unwrap_or(Err(ObservationDestinationError::MemberUnavailable));
        }
        RouteStep::Acquire => None,
        RouteStep::Replace => token,
    };
    let store = source.acquisition.store;
    let native = (source.native_owner)(store, id).await;
    let native = native.map_err(unavailable)?;
    let parent = match (source.agent)(store, id).await.map_err(unavailable)? {
        Some(agent) if same_incarnation(Some(&agent.created_at), created_at) => agent.sandbox_id,
        _ => return Err(unavailable("read custody incarnation changed").into()),
    };
    let preferred = (source.preferred_member)(&parent, &membership).map_err(unavailable)?;
    let native = native
        .as_deref()
        .and_then(|instance| serving_member(instance, &membership));
    let selected =
        reading_member(native, preferred).ok_or(ObservationDestinationError::MemberUnavailable)?;
    let claim = ObservationClaim {
        id,
        created_at,
        instance: &selected.instance_id,
        replace: replace.as_ref(),
    };
    let until = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
    let row = acquire(&source.acquisition, claim, until).await?;
    let current = (source.acquisition.membership)(store).await?;
    require_member(source)?;
    let mut destination = custody::destination(read(&row)?, created_at, &current, started)?;
    destination.reselected = custody_reselected(
        replace.as_ref().map(token_facts),
        token_facts(&destination.authority.token),
    );
    Ok(destination)
}
