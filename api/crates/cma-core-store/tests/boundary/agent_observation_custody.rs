use cma_core_store::agent_observation_lease::{custody, custody_rules::*, read, Lease};
use layer2_core::{
    agent_ownership::{Member, Membership},
    ids::AgentId,
    sandbox::{agent_observation::AgentObservationToken, AgentReadError},
};
use mongodb::bson::{doc, DateTime};
use tokio::time::Instant;

const CREATED: &str = "1970-01-01T00:00:01Z";

fn member(name: &str, expires_at_ms: i64, draining: bool) -> Member {
    Member {
        instance_id: name.into(),
        protocol: 1,
        relay_address: String::new(),
        expires_at_ms,
        draining,
        owned_agents: 0,
        max_owned_agents: 1,
    }
}

fn membership(members: Vec<Member>) -> Membership {
    Membership {
        now_ms: 1000,
        members,
    }
}

fn lease(instance: &str, expires: i64) -> Lease {
    read(&doc! {
        "document_schema_version": 1_i64, "epoch": 3_i64, "_id": "agt-a", "created_at": CREATED,
        "instance_id": instance, "expires_at": DateTime::from_millis(expires),
        "next_refresh_at": DateTime::from_millis(0), "round": "7",
    })
    .unwrap()
}

#[test]
fn a_token_names_only_its_own_row() {
    let token = AgentObservationToken {
        agent_id: AgentId("agt-a".into()),
        created_at: CREATED.into(),
        instance_id: "observer".into(),
        epoch: 3,
    };
    assert_eq!(
        custody::filter(&token).unwrap(),
        doc! {"_id": "agt-a", "created_at": CREATED, "instance_id": "observer", "epoch": 3_i64, "document_schema_version": 1_i64}
    );
    let above = AgentObservationToken {
        epoch: 1 << 63,
        ..token
    };
    assert!(
        matches!(custody::filter(&above), Err(AgentReadError::Unavailable(text)) if text.starts_with("read observation: "))
    );
}

#[test]
fn the_first_serving_member_is_selected() {
    let members = membership(vec![
        member("a", 1000, false),
        member("a", 2000, true),
        member("b", 2000, false),
        member("a", 3000, false),
        member("a", 4000, false),
    ]);
    assert_eq!(serving_index("a", &members), Some(3));
    assert_eq!(serving_index("b", &members), Some(2));
    assert_eq!(serving_index("c", &members), None);
    assert_eq!(
        custody::serving_member("a", &members).unwrap(),
        &members.members[3]
    );
    assert!(custody::serving_member("c", &members).is_none());
    assert!(!member_serves(&members.members[0], "a", 1000));
    assert!(member_serves(&members.members[0], "a", 999));
}

#[test]
fn a_lease_is_renewed_only_near_its_end() {
    let members = membership(vec![member("a", 9000, false)]);
    let renews = |instance, expires| custody::needs_renewal(&lease(instance, expires), &members);
    assert!(renews("a", 5999) && renews("a", 0));
    assert!(!renews("a", 6000) && !renews("b", 5999));
}

#[tokio::test(start_paused = true)]
async fn another_incarnation_is_refused_first() {
    let members = membership(vec![member("a", 9000, false)]);
    let started = Instant::now();
    let route = |instance, expires, created| {
        custody::destination(lease(instance, expires), created, &members, started)
    };
    let refused = |instance, expires, created| match route(instance, expires, created) {
        Ok(_) => panic!("the lease must be refused"),
        Err(error) => error.to_string(),
    };
    let text = |detail: &str| AgentReadError::Unavailable(detail.into()).to_string();
    assert_eq!(
        refused("b", 1000, "1970-01-01T00:00:02Z"),
        text("read observation: read custody incarnation changed")
    );
    assert_eq!(
        refused("b", 1000, CREATED),
        "observation member unavailable"
    );
    assert_eq!(
        refused("a", 1000, CREATED),
        text("read observation: read custody expired")
    );
    // The earlier end of the lease and its member limits the authority.
    for (expires, wait) in [(9500, 8000), (3000, 2000)] {
        let now = Instant::now();
        let found = custody::destination(lease("a", expires), CREATED, &members, now)
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(found.member, members.members[0]);
        assert!(!found.reselected && found.authority.current());
        tokio::time::advance(std::time::Duration::from_millis(wait - 1)).await;
        assert!(found.authority.current());
        tokio::time::advance(std::time::Duration::from_millis(1)).await;
        assert!(!found.authority.current());
    }
    // A route that took longer than the remaining time is refused.
    assert_eq!(
        refused("a", 9500, CREATED),
        text("read observation: read custody expired during routing")
    );
}

#[test]
fn a_handoff_ends_only_own_moved_leases() {
    assert!(moved_observer("a", "a", true));
    assert!(!moved_observer("a", "a", false) && !moved_observer("b", "a", true));
}

#[tokio::test]
async fn an_unreachable_store_extends_nothing() {
    let mut options = mongodb::options::ClientOptions::parse("mongodb://127.0.0.1:1/")
        .await
        .unwrap();
    options.server_selection_timeout = Some(std::time::Duration::from_millis(50));
    let client = mongodb::Client::with_options(options).unwrap();
    let leases = client.database("unreachable_fixture").collection("leases");
    let token = |epoch| AgentObservationToken {
        agent_id: AgentId("agt-a".into()),
        created_at: CREATED.into(),
        instance_id: "observer".into(),
        epoch,
    };
    let text = |result| match result {
        Err(AgentReadError::Unavailable(text)) => text,
        other => panic!("{other:?}"),
    };
    let sent = text(custody::extend_retained(&leases, &token(3)).await);
    assert!(sent.starts_with("read observation: ") && sent.contains("127.0.0.1:1"));
    // An epoch that the database cannot hold is refused before the request.
    let above = text(custody::extend_retained(&leases, &token(1 << 63)).await);
    assert!(above.starts_with("read observation: ") && !above.contains("127.0.0.1:1"));
}

#[tokio::test]
async fn an_extension_keeps_the_exact_live_token() {
    use super::mongo_peer::Peer;
    use mongodb::bson::{Bson, Document};

    let token = lease("observer", 17_000).token;
    let original = doc! {
        "document_schema_version": 1_i64, "epoch": 3_i64, "_id": "agt-a", "created_at": CREATED,
        "instance_id": "observer", "expires_at": DateTime::from_millis(17_000),
        "next_refresh_at": DateTime::from_millis(0), "round": "7",
    };
    for change in [
        None,
        Some(("_id", Bson::String("agt-b".into()))),
        Some(("created_at", Bson::String("1970-01-01T00:00:02Z".into()))),
        Some(("instance_id", Bson::String("other".into()))),
        Some(("epoch", Bson::Int64(4))),
        Some(("document_schema_version", Bson::Int64(2))),
        Some(("expires_at", Bson::DateTime(DateTime::from_millis(15_999)))),
    ] {
        let mut result = original.clone();
        result.insert("lease_write_time", DateTime::from_millis(1000));
        if let Some((name, value)) = &change {
            result.insert(*name, value.clone());
        }
        let peer = Peer::start(move |command| {
            command.get_str("findAndModify").ok()?;
            Some(doc! { "ok": 1, "value": &result })
        })
        .await;
        let leases = peer
            .client
            .database("peer_fixture")
            .collection::<Document>("leases");
        let extended = custody::extend_retained(&leases, &token).await;
        if change.is_none() {
            assert_eq!(extended.unwrap(), Some(original.clone()));
        } else {
            assert!(matches!(extended, Err(AgentReadError::Unavailable(_))));
        }
        let sent = peer.sent();
        assert_eq!(sent.len(), 1);
        let written = &sent[0];
        assert_eq!(
            written.get_document("query").unwrap(),
            &doc! {
                "_id": "agt-a", "created_at": CREATED, "instance_id": "observer",
                "epoch": 3_i64, "document_schema_version": 1_i64,
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            }
        );
        assert_eq!(
            written.get_array("update").unwrap(),
            &vec![Bson::Document(doc! {
                "$set": {"expires_at": {"$max": ["$expires_at", {"$add": ["$$NOW", 15_000_i64]}]}},
            })]
        );
        assert!(written.get_bool("new").unwrap());
    }
}
