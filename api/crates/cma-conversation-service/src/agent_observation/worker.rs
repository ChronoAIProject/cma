use super::*;
use crate::observation_batch_rules::{observation_batch, ObservationBatchFailure};
use crate::observation_refresh_rules::{
    observation_refresh, observation_refresh_collect, observation_refresh_cycle,
    observation_refresh_lane, observation_refresh_member, observation_refresh_membership,
    observation_refresh_publication, observation_refresh_snapshot,
    ObservationRefresh, ObservationRefreshMembership, ObservationRefreshPublication,
    ObservationRefreshSnapshot, ObservationRefreshWake,
};
use crate::observation_release_rules::{
    observation_release_dispatch, observation_release_fact, observation_release_failure,
    observation_release_receive, observation_release_subscriber, observation_release_wait,
    observation_snapshot_incarnation, ObservationReleaseDispatch, ObservationReleaseFactError,
    ObservationSnapshotFailure, ReleaseFailure, SubscriberRelease,
};

const RELEASE_BATCH_WINDOW: Duration = Duration::from_millis(6);

// formal: no decision — Drive the two original workers concurrently until either worker finishes.
pub(super) async fn run(service: Weak<AgentObservationService>, receive: mpsc::Receiver<Fence>) {
    // Neither background refreshes nor a burst of release checks may block
    // the other. Keep one bounded batch in flight on each path.
    tokio::select! {
        _ = refreshes(service.clone()) => (),
        _ = releases(service, receive) => (),
    }
}

// formal: core — Use the original Tokio wake order, then check which sweep and interval update it reaches. | observation_refresh_rules::observation_refresh_cycle
async fn refreshes(service: Weak<AgentObservationService>) {
    let mut tick =
        tokio::time::interval_at(Instant::now() + OBSERVATION_INTERVAL, OBSERVATION_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let wake = tokio::select! {
            biased;
            _ = tick.tick() => ObservationRefreshWake::Timer,
            _ = async {
                if let Some(service) = service.upgrade() { service.wake.notified().await; }
            } => ObservationRefreshWake::Hint,
        };
        let Some(service) = service.upgrade() else { return };
        let cycle = observation_refresh_cycle(wake);
        periodic(&service, cycle.hinted_only).await;
        if cycle.reset_interval {
            // Start the next interval after completed work. Timer jitter
            // cannot repeatedly arrive just before the persisted slot.
            tick.reset_after(OBSERVATION_INTERVAL);
        }
    }
}

// formal: core — Use the original incomplete-batch deadline and append only the exact requests received before it. | observation_release_rules::observation_release_wait, observation_release_rules::observation_release_receive
async fn releases(service: Weak<AgentObservationService>, mut receive: mpsc::Receiver<Fence>) {
    let mut cohort = Vec::new();
    while receive.recv_many(&mut cohort, MAX_OBSERVATION_COHORT).await > 0 {
        let Some(service) = service.upgrade() else {
            return;
        };
        // Dispatch a lone subscriber or a full batch immediately.
        let subscribers = service.registry.lock().unwrap().subscribers;
        if observation_release_wait(subscribers, cohort.len(), MAX_OBSERVATION_COHORT) {
            let deadline = Instant::now() + RELEASE_BATCH_WINDOW;
            while cohort.len() < MAX_OBSERVATION_COHORT {
                let received = tokio::time::timeout_at(deadline, receive.recv()).await;
                let Some(request) = observation_release_receive(received) else {
                    break;
                };
                cohort.push(request);
            }
        }
        release(&service, std::mem::take(&mut cohort)).await;
    }
}

// formal: core — Preserve the full batch, exact membership error and checked custody, then use the selected Store fact and original retained refusal. | observation_batch_rules::observation_batch, observation_release_rules::observation_release_dispatch, observation_release_rules::observation_release_subscriber, observation_release_rules::observation_release_fact, observation_release_rules::observation_release_failure, observation_cache_admission_rules::observation_readiness
async fn release(service: &AgentObservationService, cohort: Vec<Fence>) {
    let ids: std::collections::BTreeSet<_> = cohort
        .iter()
        .map(|request| request.authorization.observation_agent_id().to_string())
        .collect();
    let ids: Vec<_> = ids.into_iter().map(AgentId).collect();
    let authorities: Vec<_> = {
        let registry = service.registry.lock().unwrap();
        ids.iter()
            .filter_map(|id| {
                registry
                    .lanes
                    .get(id.as_str())
                    .map(|lane| lane.authority.clone())
            })
            .collect()
    };
    let tokens: Vec<_> = authorities
        .iter()
        .map(|authority| authority.token.clone())
        .collect();
    let ids: Vec<_> = tokens.iter().map(|token| token.agent_id.clone()).collect();
    let checked = futures_util::future::join_all(
        cohort
            .iter()
            .map(|request| membership(service, &request.authorization)),
    )
    .await;
    let result = tokio::time::timeout(Duration::from_secs(10), service.store.fresh(&tokens)).await;
    let facts = match observation_batch(ids.len(), result) {
        Ok(facts) => ids
            .into_iter()
            .zip(facts)
            .map(|(id, fact)| (id.to_string(), fact))
            .collect::<BTreeMap<_, _>>(),
        _ => {
            for authority in &authorities {
                fail(service, authority);
            }
            for request in cohort {
                let _ = request.reply.send(Err(unavailable()));
            }
            return;
        }
    };
    for authority in &authorities {
        if matches!(
            facts.get(authority.token.agent_id.as_str()),
            Some(Err(AgentReadError::Unavailable(_)))
        ) {
            fail(service, authority);
        }
    }
    for (request, membership) in cohort.into_iter().zip(checked) {
        let dispatch = observation_release_dispatch(request.reply.is_closed(), membership);
        let result = match dispatch {
            ObservationReleaseDispatch::Closed => continue,
            ObservationReleaseDispatch::MembershipError(error) => Err(error),
            ObservationReleaseDispatch::Inspect => async {
                let admitted = || {
                    let registry = service.registry.lock().unwrap();
                    let lane = registry
                        .lanes
                        .get(request.authorization.observation_agent_id().as_str());
                    let live = lane.map(|lane| lane.authority.current());
                    let subscriber = request.authorization.observation_subscriber_id();
                    let (Some(lane), SubscriberRelease::Inspect(id)) = (
                        lane,
                        observation_release_subscriber(live, subscriber, None),
                    ) else {
                        return false;
                    };
                    let terminal = lane.subscribers.get(&id).map(|subscriber| subscriber.terminal);
                    observation_release_subscriber(live, subscriber, Some(terminal))
                        == SubscriberRelease::Ready
                };
                if !admitted() {
                    return Err(unavailable());
                }
                let selected = facts.get(request.authorization.observation_agent_id().as_str());
                let snapshot = observation_release_fact(selected).map_err(|error| match error {
                    ObservationReleaseFactError::Missing => unavailable(),
                    ObservationReleaseFactError::Read(original) => original.clone(),
                })?;
                service
                    .reads
                    .validate_observation_snapshot(&request.authorization, snapshot)
                    .await?;
                if !observation_reads_ready(service.store.ready(), admitted) {
                    return Err(unavailable());
                }
                Ok(snapshot.clone())
            }
            .await,
        };
        if let Err(error) = &result {
            if let Some(subscriber) = service
                .registry
                .lock()
                .unwrap()
                .lanes
                .get_mut(request.authorization.observation_agent_id().as_str())
                .and_then(|lane| {
                    request
                        .authorization
                        .observation_subscriber_id()
                        .and_then(|id| lane.subscribers.get_mut(&id))
                })
            {
                // A release recheck must not turn a prior denial into loss of
                // shared custody merely because this subscriber has ended.
                {
                    let terminal = subscriber.terminal;
                    let inspect = matches!(
                        observation_release_failure::<AgentReadError>(terminal, None),
                        ReleaseFailure::InspectRetained
                    );
                    let notice = inspect.then(|| subscriber.notice.borrow());
                    let observed = notice
                        .as_ref()
                        .map(|notice| notice.as_ref().and_then(|result| result.as_ref().err()));
                    if let ReleaseFailure::ReplyRetained(first) =
                        observation_release_failure(terminal, observed)
                    {
                        let _ = request.reply.send(Err(first.clone()));
                        continue;
                    }
                }
                subscriber.terminal = true;
                subscriber.notice.send_replace(Some(Err(error.clone())));
            }
        }
        let _ = request.reply.send(result);
    }
}

// formal: core — Refresh each checked lane and issue notices only for captured subscribers with the exact retained lease, Store result and Agent. | observation_refresh_rules::observation_refresh_collect, observation_refresh_rules::observation_refresh_lane, observation_refresh_rules::observation_refresh_member, observation_batch_rules::observation_batch, observation_refresh_rules::observation_refresh, observation_refresh_rules::observation_refresh_snapshot, observation_refresh_rules::observation_refresh_membership, observation_release_rules::observation_snapshot_incarnation, observation_refresh_rules::observation_refresh_publication
async fn periodic(service: &AgentObservationService, hint: bool) {
    let hinted = if hint {
        std::mem::take(&mut *service.hinted.lock().unwrap())
    } else {
        Default::default()
    };
    let authorities = {
        let registry = service.registry.lock().unwrap();
        observation_refresh_collect(registry.lanes.values(), |lane| {
            observation_refresh_lane(
                lane.subscribers.values(),
                |subscriber| !subscriber.terminal,
                hint,
                || hinted.contains(lane.authority.token.agent_id.as_str()),
            )
            .then(|| lane.authority.clone())
        })
    };
    for cohort in authorities.chunks(MAX_OBSERVATION_COHORT) {
        let tokens: Vec<_> = cohort
            .iter()
            .map(|authority| authority.token.clone())
            .collect();
        let subscribers: Vec<_> = {
            let registry = service.registry.lock().unwrap();
            cohort
                .iter()
                .flat_map(|authority| {
                    registry
                        .lanes
                        .get(authority.token.agent_id.as_str())
                        .into_iter()
                        .flat_map(|lane| {
                            lane.subscribers
                                .iter()
                                .filter_map(|(id, subscriber)| {
                                    observation_refresh_member(
                                        subscriber.terminal,
                                        *id,
                                        &subscriber.authorization,
                                    )
                                    .map(|(id, authorization)| (id, authorization.clone()))
                                })
                        })
                })
                .collect()
        };
        let mut memberships: BTreeMap<_, _> =
            futures_util::future::join_all(subscribers.iter().map(|(id, authorization)| async {
                (*id, membership(service, authorization).await)
            }))
            .await
            .into_iter()
            .collect();
        let started = Instant::now();
        let refreshed = tokio::time::timeout(Duration::from_secs(10), async {
            if hint {
                let facts = service.store.fresh(&tokens).await?;
                let observed: Result<Result<_, AgentReadError>, std::convert::Infallible> =
                    Ok(Ok(facts));
                let facts =
                    observation_batch(cohort.len(), observed).map_err(|_| unavailable())?;
                Ok(cohort
                    .iter()
                    .zip(facts)
                    .map(|(authority, snapshot)| AgentObservationRefresh {
                        token: authority.token.clone(),
                        until: authority.deadline.borrow().unwrap_or(started),
                        snapshot: Some(snapshot),
                    })
                    .collect())
            } else {
                service.store.refresh(&tokens).await
            }
        })
        .await;
        let rows = match observation_batch(tokens.len(), refreshed) {
            Ok(rows) => rows,
            Err(failure) => {
                let reason = match failure {
                    ObservationBatchFailure::Incomplete => "incomplete_cohort",
                    ObservationBatchFailure::StoreError => "store_error",
                    ObservationBatchFailure::Deadline => "worker_deadline",
                };
                tracing::warn!(target: "cma.agent_observation", reason,
                    agents = cohort.len(), hint, "Revoking Agent observation cohort");
                for authority in cohort {
                    fail(service, authority);
                }
                continue;
            }
        };
        for (authority, row) in cohort.iter().zip(rows) {
            let original = observation_token(&authority.token);
            let returned = observation_token(&row.token);
            let window = started.cmp(&row.until);
            if observation_refresh(original, returned, window, None) != ObservationRefresh::Renew {
                fail(service, authority);
                continue;
            }
            let renewed = authority.renew(row.until).is_ok();
            if observation_refresh(original, returned, window, Some(renewed))
                != ObservationRefresh::InspectSnapshot
            {
                fail(service, authority);
                continue;
            }
            let snapshot = match observation_refresh_snapshot(&row.snapshot, None) {
                ObservationRefreshSnapshot::Deliver(snapshot) => snapshot,
                ObservationRefreshSnapshot::InspectError(error) => {
                    let unavailable = matches!(error, AgentReadError::Unavailable(_));
                    match observation_refresh_snapshot(&row.snapshot, Some(unavailable)) {
                        ObservationRefreshSnapshot::Deliver(snapshot) => snapshot,
                        ObservationRefreshSnapshot::Revoke => {
                            fail(service, authority);
                            continue;
                        }
                        _ => continue,
                    }
                }
                _ => continue,
            };
            let subscribers: Vec<_> = service
                .registry
                .lock()
                .unwrap()
                .lanes
                .get(authority.token.agent_id.as_str())
                .map(|lane| {
                    lane.subscribers
                        .iter()
                        .filter_map(|(id, subscriber)| {
                            observation_refresh_member(
                                subscriber.terminal,
                                *id,
                                &subscriber.authorization,
                            )
                            .map(|(id, authorization)| (id, authorization.clone()))
                        })
                        .collect()
                })
                .unwrap_or_default();
            for (id, authorization) in subscribers {
                // A new subscriber may arrive while cohort IO is in flight.
                // Its opening/release has independent fresh authority; only
                // subscribers captured for this cohort receive its result.
                let action = observation_refresh_membership(memberships.remove(&id));
                let result = match action {
                    ObservationRefreshMembership::Skip => continue,
                    ObservationRefreshMembership::Refuse(error) => Err(error),
                    ObservationRefreshMembership::Inspect => async {
                        if !observation_reads_ready(service.store.ready(), || authority.current()) {
                            return Err(unavailable());
                        }
                        let snapshot = snapshot.as_ref().map_err(Clone::clone)?;
                        service
                            .reads
                            .validate_observation_snapshot(&authorization, snapshot)
                            .await?;
                        let observed = snapshot
                            .lineage
                            .agent
                            .as_ref()
                            .map(|agent| (agent.created_at.as_str(), agent));
                        let agent =
                            observation_snapshot_incarnation(observed, &authority.token.created_at)
                                .map_err(|error| match error {
                                    ObservationSnapshotFailure::Missing => unavailable(),
                                    ObservationSnapshotFailure::Incarnation => AgentReadError::NotFound,
                                })?;
                        Ok(AgentEventStreamHeader {
                            id: agent.id.clone(),
                            created_at: agent.created_at.clone(),
                            runtime_generation: agent.conversation.runtime_generation,
                            active_turn: agent.conversation.active_turn,
                            head: agent.conversation.last_seq,
                        })
                    }
                    .await,
                };
                if let Some(subscriber) = service
                    .registry
                    .lock()
                    .unwrap()
                    .lanes
                    .get_mut(authority.token.agent_id.as_str())
                    .and_then(|lane| lane.subscribers.get_mut(&id))
                {
                    if let ObservationRefreshPublication::Publish(terminal, _) =
                        observation_refresh_publication(subscriber.terminal, Some(&result))
                    {
                        subscriber.terminal = terminal;
                        subscriber.notice.send_replace(Some(result));
                    }
                }
            }
        }
    }
}

// formal: core — Revoke the supplied authority and notify only live subscribers of its exact retained lane. | observation_refresh_rules::observation_retained_lane, observation_refresh_rules::observation_refresh_publication
fn fail(service: &AgentObservationService, authority: &AgentObservationAuthority) {
    authority.revoke();
    if let Some(lane) = service
        .registry
        .lock()
        .unwrap()
        .lanes
        .get_mut(authority.token.agent_id.as_str())
    {
        if observation_retained_lane(
            observation_token(&authority.token),
            observation_token(&lane.authority.token),
            None,
        ) == ObservationLaneAdmission::InspectCurrent
        {
            for subscriber in lane.subscribers.values_mut() {
                if matches!(
                    observation_refresh_publication::<AgentEventStreamHeader, AgentReadError>(
                        subscriber.terminal,
                        None,
                    ),
                    ObservationRefreshPublication::End,
                ) {
                    subscriber.terminal = true;
                    subscriber.notice.send_replace(Some(Err(unavailable())));
                }
            }
        }
    }
}

// formal: no decision — Forward the original membership check through its two-second timeout and existing error mapping.
async fn membership(
    service: &AgentObservationService,
    authorization: &AgentEventStreamAuthorization,
) -> Result<(), AgentReadError> {
    tokio::time::timeout(
        Duration::from_secs(2),
        service.reads.validate_observation_membership(authorization),
    )
    .await
    .map_err(|_| unavailable())?
}
