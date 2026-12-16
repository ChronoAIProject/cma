//! A different Agent's bounded effect must not exhaust a live owner's renewal.
use super::*;
use layer2_core::agent_ownership::bounded;
use std::time::Duration;

async fn fixture_owner(
    store: &MongoAgentOwnership,
    id: impl Into<String>,
    member: &str,
) -> OwnershipLease {
    let id = AgentId(id.into());
    seed_fixture_agent(store, &id).await;
    store.acquire(&id, member).await.unwrap().unwrap()
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn failed_first_admission_is_the_only_renewal_without_an_attempt() {
    use crate::store::agent_ownership::admission::MemberAdmission;
    use std::sync::Arc;
    use tokio::time::Instant;

    const MEMBER: &str = "renewal-queue";
    let mut store = renewal_fixture().await;
    store.admission = Some(Arc::new(MemberAdmission::new(MEMBER.into())));
    store.register(member(MEMBER)).await.unwrap();
    let owner = fixture_owner(&store, "renewal-admission", MEMBER).await;
    let id = owner.token.agent_id.clone();
    let held = store
        .admit_member_write(
            MEMBER,
            Instant::now() + Duration::from_secs(2),
            "publish_connection",
        )
        .await
        .unwrap()
        .unwrap();
    let (tracked, ordinary) = tokio::join!(
        store.renew_for_custody(&owner.token),
        store.renew(&owner.token)
    );
    assert_eq!(tracked, Ok(None));
    assert!(matches!(ordinary, Err(OwnershipError::Unavailable(_))));
    drop(held);
    assert_eq!(store.owner(&id).await.unwrap().unwrap(), owner);
    store.release(&owner.token).await.unwrap();
    let next = store.acquire(&id, MEMBER).await.unwrap().unwrap();
    assert!(next.token.epoch > owner.token.epoch);
    assert_eq!(
        store.renew_for_custody(&owner.token).await,
        Err(OwnershipError::Stale)
    );
    let renewed = store.renew_for_custody(&next.token).await.unwrap().unwrap();
    assert_eq!(renewed.token, next.token);
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn challenge_renewal_uses_its_original_deadline_while_queued() {
    use crate::store::agent_ownership::admission::MemberAdmission;
    use std::sync::Arc;
    use tokio::time::Instant;

    const MEMBER: &str = "challenge-queue";
    let mut store = renewal_fixture().await;
    store.admission = Some(Arc::new(MemberAdmission::new(MEMBER.into())));
    let store = Arc::new(store);
    store.register(member(MEMBER)).await.unwrap();
    let owner = fixture_owner(&store, "challenged-agent", MEMBER).await;
    let held = store
        .admit_member_write(
            MEMBER,
            Instant::now() + Duration::from_secs(3),
            "publish_connection",
        )
        .await
        .unwrap()
        .unwrap();
    tokio::time::pause();
    let renewal = |window| {
        store
            .clone()
            .challenge_renewal(&owner.token, Instant::now() + window)
            .unwrap()
    };
    let mut short = renewal(Duration::from_millis(500));
    let mut long = renewal(Duration::from_secs(3));
    assert!(futures_util::poll!(&mut short).is_pending());
    assert!(futures_util::poll!(&mut long).is_pending());
    tokio::time::advance(Duration::from_millis(550)).await;
    assert_eq!(
        futures_util::poll!(&mut short),
        std::task::Poll::Ready(Ok(None))
    );
    tokio::time::advance(Duration::from_millis(1_600)).await;
    assert!(futures_util::poll!(&mut long).is_pending());
    tokio::time::resume();
    drop(held);
    let renewed = long.await.unwrap().unwrap();
    assert_eq!(renewed.token, owner.token);
    assert_eq!(
        store.owner(&owner.token.agent_id).await.unwrap(),
        Some(renewed)
    );
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn a_hundred_waiting_challenges_use_one_fresh_exact_member_write() {
    use crate::store::agent_ownership::admission::MemberAdmission;
    use std::sync::Arc;
    use tokio::time::Instant;

    const MEMBER: &str = "challenge-burst";
    let mut store = renewal_fixture().await;
    store.admission = Some(Arc::new(MemberAdmission::new(MEMBER.into())));
    let store = Arc::new(store);
    store.register(member(MEMBER)).await.unwrap();
    let first = fixture_owner(&store, "burst-0", MEMBER).await;
    let row = store
        .owners
        .find_one(doc! {"_id": "burst-0"})
        .await
        .unwrap()
        .unwrap();
    let mut tokens = vec![first.token];
    let rows = (1..100)
        .map(|i| {
            let mut next = row.clone();
            next.insert("_id", format!("burst-{i}"));
            next.insert("epoch", i64::from(i + 1));
            tokens.push(owner_from(&next).unwrap().token);
            next
        })
        .collect::<Vec<_>>();
    store.owners.insert_many(rows).await.unwrap();
    store
        .members
        .update_one(
            doc! {"_id": MEMBER},
            doc! {"$set": {"owned_agents": 100_i64}},
        )
        .await
        .unwrap();
    let revision = || async {
        store
            .members
            .find_one(doc! {"_id": MEMBER})
            .await
            .unwrap()
            .unwrap()
            .get_i64("renewal_revision")
            .unwrap()
    };
    let before = revision().await;
    let until = Instant::now() + Duration::from_secs(3);
    let held = store
        .admit_member_write(MEMBER, until, "publish_connection")
        .await
        .unwrap()
        .unwrap();
    let mut requests = Vec::new();
    for token in &tokens {
        let mut request = store.clone().challenge_renewal(token, until).unwrap();
        assert!(futures_util::poll!(&mut request).is_pending());
        requests.push(request);
    }
    drop(held);
    let results = futures_util::future::join_all(requests).await;
    let durable = store.observe_renewal_batch(&tokens).await.unwrap();
    assert_eq!(durable.len(), 100);
    for (request, result) in tokens.iter().zip(results) {
        let lease = result.unwrap().unwrap();
        assert_eq!(&lease.token, request);
        assert!(durable.contains(&lease));
    }
    assert_eq!(revision().await - before, 1);
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn cancelled_and_stale_challenges_do_not_revoke_their_peers() {
    use crate::store::agent_ownership::admission::MemberAdmission;
    use std::sync::Arc;
    use tokio::time::Instant;

    const MEMBER: &str = "challenge-peer";
    let mut store = renewal_fixture().await;
    store.admission = Some(Arc::new(MemberAdmission::new(MEMBER.into())));
    let store = Arc::new(store);
    store.register(member(MEMBER)).await.unwrap();
    let first = fixture_owner(&store, "first-challenge", MEMBER).await;
    let peer = fixture_owner(&store, "peer-challenge", MEMBER).await;
    for cancel in [true, false] {
        let until = Instant::now() + Duration::from_secs(3);
        let held = store
            .admit_member_write(MEMBER, until, "publish_connection")
            .await
            .unwrap()
            .unwrap();
        let mut wrong = first.token.clone();
        wrong.epoch += 1;
        let mut lead = store.clone().challenge_renewal(&wrong, until).unwrap();
        let mut other = store.clone().challenge_renewal(&peer.token, until).unwrap();
        assert!(futures_util::poll!(&mut lead).is_pending());
        assert!(futures_util::poll!(&mut other).is_pending());
        let lease = if cancel {
            drop(lead);
            drop(held);
            other.await
        } else {
            drop(held);
            let (stale, renewed) = tokio::join!(lead, other);
            assert_eq!(stale, Err(OwnershipError::Stale));
            renewed
        }
        .unwrap()
        .unwrap();
        assert_eq!(lease.token, peer.token);
        assert_eq!(
            store.owner(&peer.token.agent_id).await.unwrap(),
            Some(lease)
        );
        assert_eq!(
            store.owner(&first.token.agent_id).await.unwrap().as_ref(),
            Some(&first)
        );
    }
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn a_blocked_batch_leaves_time_to_read_the_original_live_grant() {
    use crate::store::agent_ownership::admission::MemberAdmission;
    use std::sync::Arc;
    use tokio::time::Instant;

    const MEMBER: &str = "batch-readback";
    let mut store = renewal_fixture().await;
    store.admission = Some(Arc::new(MemberAdmission::new(MEMBER.into())));
    store.register(member(MEMBER)).await.unwrap();
    let owner = fixture_owner(&store, "blocked-owner", MEMBER).await;
    let tokens = [owner.token.clone()];
    let held = store
        .admit_member_write(
            MEMBER,
            Instant::now() + Duration::from_secs(3),
            "publish_connection",
        )
        .await
        .unwrap()
        .unwrap();
    tokio::time::pause();
    let until = Instant::now() + Duration::from_secs(2);
    let mut batch = Box::pin(store.renew_batch_until(&tokens, until));
    assert!(futures_util::poll!(&mut batch).is_pending());
    tokio::time::advance(Duration::from_millis(1550)).await;
    assert!(matches!(
        futures_util::poll!(&mut batch),
        std::task::Poll::Ready(Err(OwnershipError::Unavailable(_)))
    ));
    assert!(Instant::now() < until);
    tokio::time::resume();
    assert_eq!(store.observe_renewal_batch(&tokens).await.unwrap(), [owner]);
    drop(held);
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn batch_admission_uses_the_coordinators_shorter_cutoff() {
    use crate::store::agent_ownership::admission::MemberAdmission;
    use layer2_core::agent_ownership::RenewalBatch;
    use std::sync::Arc;
    use tokio::time::Instant;

    const MEMBER: &str = "batch-cutoff";
    let mut store = renewal_fixture().await;
    store.admission = Some(Arc::new(MemberAdmission::new(MEMBER.into())));
    store.register(member(MEMBER)).await.unwrap();
    let id = AgentId("batch-cutoff-owner".into());
    seed_fixture_agent(&store, &id).await;
    let owner = store.acquire(&id, MEMBER).await.unwrap().unwrap();

    let now = Instant::now();
    let later = now + Duration::from_millis(1800);
    let held = store
        .admit_member_write(MEMBER, later, "publish_connection")
        .await
        .unwrap()
        .unwrap();
    let prior = store.admit_member_write(MEMBER, later, "renew");
    let tokens = [owner.token.clone()];
    let batch = store.renew_batch_until(&tokens, now + Duration::from_millis(1300));
    tokio::pin!(prior, batch);
    assert!(futures_util::poll!(&mut prior).is_pending());
    assert!(futures_util::poll!(&mut batch).is_pending());
    drop(held);
    assert!(futures_util::poll!(&mut prior).is_pending());
    assert!(
        matches!(batch.await, Ok(RenewalBatch::Committed(leases)) if leases[0].token == owner.token)
    );
    drop(prior.await.unwrap().unwrap());
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn cancelled_admitted_attempt_keeps_its_slot_through_cleanup() {
    use crate::store::transaction_terminal::{with_member_permit, AdmittedTransaction};
    use std::sync::Arc;
    use tokio::time::Instant;

    const MEMBER: &str = "admission-cancellation";
    let mut store = renewal_fixture().await;
    store.admission = Some(Arc::new(super::super::admission::MemberAdmission::new(
        MEMBER.into(),
    )));
    store.register(member(MEMBER)).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let permit = store
        .admit_member_write(MEMBER, deadline, "publish_connection")
        .await
        .unwrap()
        .unwrap();
    let mut session = crate::store::transaction_terminal::GuardedSession::from(
        store.client.start_session().await.unwrap(),
    );
    let guarding = AdmittedTransaction::new(permit, &session);
    let (wrote, mut written) = tokio::sync::oneshot::channel();
    let mut transaction = Box::pin(with_member_permit(Some(guarding), async {
        start_transaction(&mut session).await.unwrap();
        store
            .members
            .update_one(
                doc! {"_id": MEMBER},
                doc! {"$inc": {"effect_revision": 1_i64}},
            )
            .session(&mut session)
            .await
            .unwrap();
        wrote.send(()).unwrap();
        std::future::pending::<()>().await;
    }));
    tokio::select! {
        result = &mut written => result.unwrap(),
        _ = &mut transaction => panic!("the transaction should still be open"),
    }
    drop(transaction);
    let next = store.admit_member_write(MEMBER, deadline, "renew");
    tokio::pin!(next);
    assert!(
        futures_util::poll!(&mut next).is_pending(),
        "cleanup owns the admission slot"
    );
    // Cleanup requires both the cancelled operation and its retained driver
    // session. Keep the original deadline while waiting for the server reply.
    drop(session);
    let next = next.await.unwrap().unwrap();
    let reader = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let row = reader
        .database(store.database.name())
        .collection::<Document>(MEMBERS);
    let mut independent_session = reader.start_session().await.unwrap();
    start_transaction(&mut independent_session).await.unwrap();
    row.update_one(
        doc! {"_id": MEMBER},
        doc! {"$inc": {"renewal_revision": 1_i64}},
    )
    .session(&mut independent_session)
    .await
    .unwrap();
    commit_transaction(&mut independent_session).await;
    drop(next);
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn admitted_renewal_and_drain_take_priority_over_waiting_publications() {
    use crate::store::agent_ownership::admission::MemberAdmission;
    use layer2_core::agent_ownership::RenewalBatch;
    use std::sync::Arc;
    use tokio::time::Instant;

    const MEMBER: &str = "renewal-admission";
    const OTHER: &str = "renewal-independent";
    let mut store = renewal_fixture().await;
    store.admission = Some(Arc::new(MemberAdmission::new(MEMBER.into())));
    store.register(member(MEMBER)).await.unwrap();
    let owner = fixture_owner(&store, "admitted-renewal", MEMBER).await;
    store.register(member(OTHER)).await.unwrap();

    let deadline = Instant::now() + Duration::from_secs(2);
    let running = store
        .admit_member_write(MEMBER, deadline, "publish_connection")
        .await
        .unwrap()
        .unwrap();
    let waiting = store.admit_member_write(MEMBER, deadline, "publish_connection");
    let batch = [owner.token.clone()];
    let renew = store.renew_batch(&batch);
    tokio::pin!(waiting, renew);
    assert!(futures_util::poll!(&mut waiting).is_pending());
    assert!(futures_util::poll!(&mut renew).is_pending());
    store.heartbeat(OTHER, false).await.unwrap();
    drop(running);
    assert!(futures_util::poll!(&mut waiting).is_pending());
    assert!(
        matches!(renew.await, Ok(RenewalBatch::Committed(leases)) if leases[0].token == owner.token)
    );
    drop(waiting.await.unwrap().unwrap());

    let deadline = Instant::now() + Duration::from_secs(2);
    let running = store
        .admit_member_write(MEMBER, deadline, "publish_connection")
        .await
        .unwrap()
        .unwrap();
    let waiting = store.admit_member_write(MEMBER, deadline, "publish_connection");
    let drain = store.heartbeat(MEMBER, true);
    tokio::pin!(waiting, drain);
    assert!(futures_util::poll!(&mut waiting).is_pending());
    assert!(futures_util::poll!(&mut drain).is_pending());
    drop(running);
    assert!(futures_util::poll!(&mut waiting).is_pending());
    drain.await.unwrap();
    let permit = waiting.await.unwrap().unwrap();
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store
            .fence_transaction_typed(&owner.token, &mut session)
            .await,
        Err(FenceError::Domain(SandboxStoreError::Conflict))
    ));
    session.abort_transaction().await.unwrap();
    drop(permit);
    assert_eq!(store.renew(&owner.token).await, Err(OwnershipError::Stale));
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn renewal_survives_bounded_contention_from_another_agents_effect() {
    let store = renewal_fixture().await;
    store.register(member("renewal-member")).await.unwrap();
    let effect = fixture_owner(&store, "effect-agent", "renewal-member").await;
    let renewing = fixture_owner(&store, "renewing-agent", "renewal-member").await;

    // The owner rows differ. Only the member row is shared by the effect's
    // fencing transaction and the other Agent's renewal transaction.
    let mut effect_session = store.client.start_session().await.unwrap();
    start_transaction(&mut effect_session).await.unwrap();
    store
        .fence_transaction(&effect.token, &mut effect_session)
        .await
        .unwrap();
    let started = tokio::time::Instant::now();
    let (renewed, committed) = tokio::join!(bounded(store.renew(&renewing.token)), async {
        tokio::time::sleep(Duration::from_millis(400)).await;
        commit_transaction(&mut effect_session).await
    });
    let membership = store.membership().await.unwrap();
    let member_still_live = membership.members.iter().any(|member| {
        member.instance_id == "renewal-member"
            && !member.draining
            && member.protocol == PROTOCOL_VERSION
            && member.expires_at_ms > membership.now_ms
    });
    let original_owner = store.owner(&renewing.token.agent_id).await.unwrap();
    store.database.drop().await.unwrap();

    eprintln!(
        "bounded_member_contention elapsed_ms={} renewal={renewed:?}",
        started.elapsed().as_millis()
    );
    assert!(matches!(committed, CommitOutcome::Committed));
    assert!(member_still_live, "the effect did not expire membership");
    assert_eq!(
        original_owner.as_ref().map(|lease| &lease.token),
        Some(&renewing.token)
    );
    assert!(
        renewed.is_ok(),
        "a bounded effect on another Agent must not lose a live owner's renewal: {renewed:?}"
    );
    assert_eq!(renewed.unwrap().token, renewing.token);
}

// The reserved native runner supplies a single scoped database. Hosted CI
// retains its existing independently disposable database per test.
async fn renewal_fixture() -> MongoAgentOwnership {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("use the disposable Mongo integration harness");
    let database = match std::env::var("CHRONO_TEST_MONGODB_DATABASE") {
        Ok(database) => database,
        Err(std::env::VarError::NotPresent) => return fixture().await,
        Err(error) => panic!("invalid disposable Mongo database: {error}"),
    };
    assert!(
        database.starts_with("cma_"),
        "use a disposable CMA database"
    );
    let client = Client::with_uri_str(uri).await.unwrap();
    MongoAgentOwnership::open(&client, &database).await.unwrap()
}
#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn renewal_rechecks_expiry_drain_and_epoch_after_contention() {
    for change in ["expired", "draining", "new_epoch"] {
        let mut store = renewal_fixture().await;
        if change == "new_epoch" {
            store.admission = Some(std::sync::Arc::new(
                super::super::admission::MemberAdmission::new("renewal-member".into()),
            ));
        }
        store.register(member("renewal-member")).await.unwrap();
        let effect = fixture_owner(&store, "effect-agent", "renewal-member").await;
        let renewing = fixture_owner(&store, "renewing-agent", "renewal-member").await;
        let mut session = store.client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        store
            .fence_transaction(&effect.token, &mut session)
            .await
            .unwrap();
        match change {
            "expired" => {
                store
                    .members
                    .update_one(
                        doc! {"_id": "renewal-member"},
                        doc! {"$set": {"expires_at": mongodb::bson::DateTime::from_millis(0)}},
                    )
                    .session(&mut session)
                    .await
                    .unwrap();
            }
            "draining" => {
                store
                    .members
                    .update_one(
                        doc! {"_id": "renewal-member"},
                        doc! {"$set": {"draining": true}},
                    )
                    .session(&mut session)
                    .await
                    .unwrap();
            }
            _ => {
                store
                    .owners
                    .update_one(
                        doc! {"_id": renewing.token.agent_id.as_str()},
                        doc! {"$inc": {"epoch": 1_i64}},
                    )
                    .session(&mut session)
                    .await
                    .unwrap();
            }
        }
        let (renewed, committed) = tokio::join!(bounded(store.renew(&renewing.token)), async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            commit_transaction(&mut session).await
        });
        let stale = store.check(&renewing.token).await;
        store.database.drop().await.unwrap();
        assert!(matches!(committed, CommitOutcome::Committed));
        assert_eq!(renewed, Err(OwnershipError::Stale), "{change}");
        assert_eq!(stale, Err(OwnershipError::Stale), "{change}");
    }
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn sustained_member_contention_still_exhausts_the_store_deadline() {
    let store = renewal_fixture().await;
    store.register(member("renewal-member")).await.unwrap();
    let effect = fixture_owner(&store, "effect-agent", "renewal-member").await;
    let renewing = fixture_owner(&store, "renewing-agent", "renewal-member").await;
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    store
        .fence_transaction(&effect.token, &mut session)
        .await
        .unwrap();
    let ((renewed, elapsed), aborted) = tokio::join!(
        async {
            let started = tokio::time::Instant::now();
            // Exercise the store's own total budget, without an outer test timeout
            // converting an accidental unbounded retry into the expected result.
            let renewed =
                tokio::time::timeout(Duration::from_secs(3), store.renew(&renewing.token))
                    .await
                    .expect("store did not enforce its own deadline");
            (renewed, started.elapsed())
        },
        async {
            tokio::time::sleep(Duration::from_millis(2_400)).await;
            session.abort_transaction().await
        }
    );
    let after = store.owner(&renewing.token.agent_id).await.unwrap();
    store.database.drop().await.unwrap();
    eprintln!(
        "sustained_member_contention renewal_elapsed_ms={} result={renewed:?}",
        elapsed.as_millis()
    );
    aborted.unwrap();
    assert!(matches!(renewed, Err(OwnershipError::Unavailable(_))));
    assert!(elapsed >= Duration::from_millis(1_900));
    assert!(elapsed < Duration::from_millis(2_400));
    assert_eq!(
        after,
        Some(renewing),
        "failed renewal must not change its lease"
    );
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn four_owner_renewals_recover_after_a_shared_member_effect_commits() {
    let store = renewal_fixture().await;
    store.register(member("renewal-member")).await.unwrap();
    let effect = fixture_owner(&store, "effect-agent", "renewal-member").await;
    let mut owners = Vec::new();
    for index in 0..4 {
        owners
            .push(fixture_owner(&store, format!("renewing-agent-{index}"), "renewal-member").await);
    }
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    store
        .fence_transaction(&effect.token, &mut session)
        .await
        .unwrap();
    let (results, committed) = tokio::join!(
        futures_util::future::join_all(
            owners
                .iter()
                .map(|owner| bounded(store.renew(&owner.token)))
        ),
        async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            commit_transaction(&mut session).await
        }
    );
    store.database.drop().await.unwrap();
    assert!(matches!(committed, CommitOutcome::Committed));
    for (result, original) in results.into_iter().zip(owners) {
        assert_eq!(result.unwrap().token, original.token);
    }
}
