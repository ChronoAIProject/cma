use std::sync::Mutex;

use cma_core_store::{
    agent_log_segments::TransactionLogError,
    agent_title_state::effect::{
        encode, legacy_unknown_fields,
        purge::{purge_custody, require_finality, server_time, TitlePurgePort},
        purge_rules::*,
        CUSTODY, FLOOR,
    },
};
use layer2_core::{
    sandbox::{
        store::SandboxStoreError, AgentTitle, AgentTitleEffect, AgentTitleEffectIntent,
        AgentTitleEffectState,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, DateTime, Document},
    Client, ClientSession,
};

fn effect(id: &str, result: Option<AgentTitle>) -> AgentTitleEffect {
    AgentTitleEffect {
        version: 1,
        intent: AgentTitleEffectIntent {
            agent_id: AgentId(id.into()),
            nonce: "eefc7507-7992-4106-8d44-9cd9d390dc1f".into(),
            holder: "worker".into(),
            claim_token: "claim".into(),
            acquired_ms: 1_000,
            expires_ms: 46_000,
            turn_sequence: 3,
            transcript_digest: "1".repeat(64),
            request_digest: "2".repeat(64),
            strategy: "fixture".into(),
        },
        result,
    }
}

fn row(id: &str, result: Option<AgentTitle>) -> Document {
    doc! {"_id": id, FLOOR: 2_i32, CUSTODY: encode(&effect(id, result)).unwrap()}
}

struct Recorder {
    time: i64,
    missing: Option<&'static str>,
    events: Mutex<Vec<String>>,
    session: Document,
}

impl TitlePurgePort for Recorder {
    async fn server_time_ms(&self) -> Result<i64, TransactionLogError> {
        self.events.lock().unwrap().push("clock".into());
        Ok(self.time)
    }

    async fn require_provenance(
        &self,
        agent: &str,
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        assert_eq!(session.id(), &self.session);
        self.events.lock().unwrap().push(agent.into());
        if self.missing == Some(agent) {
            return Err(SandboxStoreError::Conflict.into());
        }
        Ok(())
    }
}

#[test]
fn every_custody_has_one_route() {
    for (custody, route) in [
        (TitlePurgeCustody::Legacy, TitlePurgeRoute::Skip),
        (TitlePurgeCustody::Ready, TitlePurgeRoute::Skip),
        (
            TitlePurgeCustody::LegacyUnknown,
            TitlePurgeRoute::VerifyProvenance,
        ),
        (
            TitlePurgeCustody::Retained {
                result: Some("A title"),
                expires: 47_000,
            },
            TitlePurgeRoute::VerifyProvenance,
        ),
        (
            TitlePurgeCustody::Retained {
                result: None,
                expires: 47_000,
            },
            TitlePurgeRoute::CheckDeadline(47_000),
        ),
    ] {
        assert_eq!(title_purge_route(custody), route);
    }
}

#[test]
fn the_deadline_is_signed_and_inclusive() {
    assert_eq!(title_purge_deadline(0), Some(0));
    assert_eq!(title_purge_deadline(i64::MAX as u64), Some(i64::MAX));
    assert_eq!(title_purge_deadline(i64::MAX as u64 + 1), None);
    assert!(!title_purge_elapsed(46_999, 47_000));
    assert!(title_purge_elapsed(47_000, 47_000));
    assert!(title_purge_elapsed(47_001, 47_000));
}

#[test]
fn only_a_readable_creation_row_keeps_the_identity() {
    assert_eq!(
        title_purge_identity::<u8>(None),
        TitlePurgeIdentity::Missing
    );
    assert_eq!(
        title_purge_identity::<u8>(Some(Ok(()))),
        TitlePurgeIdentity::Kept
    );
    assert_eq!(
        title_purge_identity(Some(Err(7))),
        TitlePurgeIdentity::Unreadable(7)
    );
}

#[test]
fn only_a_stored_time_is_the_time_of_the_primary() {
    let reply = doc! {"localTime": DateTime::from_millis(46_000)};
    assert_eq!(server_time(&reply).unwrap(), 46_000);
    for reply in [doc! {}, doc! {"localTime": 46_000_i64}] {
        assert!(matches!(
            server_time(&reply),
            Err(SandboxStoreError::Conflict)
        ));
    }
}

#[test]
fn every_effect_state_names_its_custody() {
    let retained = |result| AgentTitleEffectState::Retained(Box::new(effect("agt", result)));
    let title = AgentTitle::new("A title").unwrap();
    for (state, custody) in [
        (AgentTitleEffectState::Legacy, TitlePurgeCustody::Legacy),
        (AgentTitleEffectState::Ready, TitlePurgeCustody::Ready),
        (
            AgentTitleEffectState::LegacyUnknown,
            TitlePurgeCustody::LegacyUnknown,
        ),
        (
            retained(None),
            TitlePurgeCustody::Retained {
                result: None,
                expires: 46_000,
            },
        ),
        (
            retained(Some(title.clone())),
            TitlePurgeCustody::Retained {
                result: Some(&title),
                expires: 46_000,
            },
        ),
    ] {
        assert_eq!(purge_custody(&state), custody);
    }
}

#[tokio::test]
async fn a_purge_keeps_the_order_of_clock_and_identity() {
    let mut unresolved = legacy_unknown_fields();
    unresolved.insert("_id", "agt-legacy");
    let rows = [
        doc! {},
        unresolved,
        row("agt-accepted", Some(AgentTitle::new("A title").unwrap())),
        row("agt-first-pending", None),
        row("agt-second-pending", None),
    ];
    let client = Client::with_options(mongodb::options::ClientOptions::default()).unwrap();
    let mut session = client.start_session().await.unwrap();
    let mut port = Recorder {
        time: 45_999,
        missing: None,
        events: Mutex::new(Vec::new()),
        session: session.id().clone(),
    };
    assert!(matches!(
        require_finality(&rows, None, &mut session, &port).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
    ));
    assert_eq!(
        port.events.get_mut().unwrap(),
        &["agt-legacy", "agt-accepted", "clock"]
    );

    port.events.get_mut().unwrap().clear();
    port.time = 46_000;
    require_finality(&rows, None, &mut session, &port)
        .await
        .unwrap();
    assert_eq!(
        port.events.get_mut().unwrap(),
        &[
            "agt-legacy",
            "agt-accepted",
            "clock",
            "agt-first-pending",
            "agt-second-pending"
        ]
    );

    port.events.get_mut().unwrap().clear();
    port.missing = Some("agt-accepted");
    assert!(matches!(
        require_finality(&rows, None, &mut session, &port).await,
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
    ));
    assert_eq!(
        port.events.get_mut().unwrap(),
        &["agt-legacy", "agt-accepted"]
    );
}
