use super::mongo_peer::{found, Peer};
use cma_core_store::{
    sandbox_custody_validation::allows_decoded_agent_purge,
    sandbox_storage::agent_records::{agent_document, read_agent, AgentRowRepairs},
    turn_timeout_purge::{
        agent_filter, load_purgeable_agents, row_disposition,
        rules::{decoded_row_matches, RowDisposition, TimeoutShape},
        timeout_shape, PurgeAgentsError,
    },
};
use layer2_core::sandbox::{
    store::SandboxStoreError,
    turn_timeout::{TurnTimeout, TurnTimeoutBinding, TurnTimeoutCause},
    Agent,
};
use layer2_core::{ids::AgentCommandId, AgentId, SandboxId};
use mongodb::bson::{doc, Bson, Document};

const ACTION_ID: &str = "712993f5-ce84-4605-91f9-1f61a9b644ab";

#[test]
fn purge_read_checks_both_sandbox_addresses() {
    assert_eq!(
        agent_filter("sbx-a"),
        doc! {"$or": [{"sandbox_id": "sbx-a"}, {"record.sandbox_id": "sbx-a"}]},
    );
}

#[test]
fn purge_row_refuses_malformed_or_disagreeing_evidence() {
    for row in [
        doc! {"sandbox_id":"sbx-a", "record":{"sandbox_id":"sbx-a"}},
        doc! {"sandbox_id":"sbx-a", "record":{"sandbox_id":"sbx-a", "conversation":{}}},
    ] {
        assert_eq!(row_disposition(&row, "sbx-a"), RowDisposition::Allow);
    }

    for invalid in [
        Document::new(),
        doc! {"sandbox_id":"sbx-a", "record":null},
        doc! {"sandbox_id":"sbx-a", "record":{"sandbox_id":"sbx-b"}},
        doc! {"sandbox_id":"sbx-b", "record":{"sandbox_id":"sbx-a"}},
        doc! {"sandbox_id":"sbx-a", "record":{"sandbox_id":"sbx-a", "conversation":null}},
        doc! {"sandbox_id":"sbx-a", "record":{"sandbox_id":"sbx-a", "conversation":{"turn_timeout":null}}},
    ] {
        assert_eq!(row_disposition(&invalid, "sbx-a"), RowDisposition::Refuse);
    }

    let timeout = doc! {"sandbox_id":"sbx-a", "record":{"sandbox_id":"sbx-a", "conversation":{"turn_timeout":"invalid decoded shape"}}};
    assert_eq!(row_disposition(&timeout, "sbx-a"), RowDisposition::Decode);
}

#[test]
fn every_stored_timeout_shape_keeps_its_own_name() {
    let name = |shape| match shape {
        TimeoutShape::Absent => "absent",
        TimeoutShape::Invalid => "invalid",
        TimeoutShape::Present => "present",
    };
    let check = |record: Bson, shape: &str, answer: RowDisposition, case: &str| {
        let row = doc! {"sandbox_id": "sbx-a", "record": record};
        assert_eq!(name(timeout_shape(&row)), shape, "{case}");
        assert_eq!(row_disposition(&row, "sbx-a"), answer, "{case}");
    };
    // Without a record there is no timeout, and the missing Sandbox ID refuses the row.
    assert_eq!(name(timeout_shape(&Document::new())), "absent");
    let record = |conversation: Bson| {
        Bson::Document(doc! {"sandbox_id": "sbx-a", "conversation": conversation})
    };
    check(
        Bson::Document(doc! {"sandbox_id": "sbx-a"}),
        "absent",
        RowDisposition::Allow,
        "no conversation",
    );
    check(
        record(Bson::Document(doc! {"title": "kept"})),
        "absent",
        RowDisposition::Allow,
        "no timeout",
    );
    check(
        record(Bson::Document(
            doc! {"turn_timeout": {"sandbox_id": "sbx-a", "phase": "terminal"}},
        )),
        "present",
        RowDisposition::Decode,
        "stored timeout document",
    );
    for (kind, value) in super::bson_values::every_value() {
        if kind != "Document" {
            check(
                record(value.clone()),
                "invalid",
                RowDisposition::Refuse,
                &format!("conversation as {kind}"),
            );
        }
        let (shape, answer) = if kind == "Null" {
            ("invalid", RowDisposition::Refuse)
        } else {
            ("present", RowDisposition::Decode)
        };
        check(
            record(Bson::Document(doc! {"turn_timeout": value})),
            shape,
            answer,
            &format!("timeout as {kind}"),
        );
    }
}

#[test]
fn purge_decoded_agent_requires_sandbox_and_timeout() {
    assert!(decoded_row_matches("sbx-a", "sbx-a", true));
    assert!(!decoded_row_matches("sbx-a", "sbx-b", true));
    assert!(!decoded_row_matches("sbx-a", "sbx-a", false));
}

/// An Agent with an armed timeout of its own incarnation.
fn waiting() -> (Agent, TurnTimeout) {
    let mut agent = super::retained_decisions::agent();
    agent.conversation.conversation_id = Some("conversation".into());
    agent.conversation.runtime_generation = Some(1);
    let binding = TurnTimeoutBinding {
        agent_id: agent.id.clone(),
        creation_key: agent.creation_key.clone(),
        creation_fingerprint: agent.creation_fingerprint.clone(),
        command_id: AgentCommandId(format!("cmd_{}", agent.id)),
        turn_sequence: 1,
        operation_sequence: 1,
        runtime_generation: 1,
        runtime_boot: "b".repeat(32),
        conversation_id: "conversation".into(),
        prompt_id: layer3_adapter::PromptIdentity::new("conversation", 1, 1)
            .as_str()
            .into(),
    };
    let armed = TurnTimeout::admit(
        binding,
        ACTION_ID.into(),
        TurnTimeoutCause::ServiceDeadline,
        1_000,
        301_000,
    )
    .unwrap();
    (agent, armed)
}

/// The reader of Agent rows without the two repairs that the application adds.
fn stored_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
    let repairs = AgentRowRepairs {
        bind_first_message: |_, _| Ok(()),
        settle_purged_first_message: |_, _| (),
    };
    read_agent(row, repairs)
}

async fn load(peer: &Peer, sandbox: &SandboxId) -> Result<Vec<Document>, PurgeAgentsError> {
    let mut session = peer.client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    load_purgeable_agents(&peer.store(), sandbox, &mut session, stored_agent).await
}

#[tokio::test]
async fn only_a_settled_timeout_of_the_same_agent_allows_the_purge() {
    let (agent, armed) = waiting();
    let expired = armed.expire(1, 301_000).unwrap();
    let superseded = armed.supersede(1).unwrap();
    for (name, timeout, allowed) in [
        ("none", None, true),
        ("armed", Some(armed), false),
        ("expired", Some(expired.clone()), true),
        ("superseded", Some(superseded), true),
    ] {
        let mut stored = agent.clone();
        stored.conversation.turn_timeout = timeout;
        let row = agent_document(&stored).unwrap();
        let answer = vec![row.clone()];
        let peer = Peer::start(move |command| found(command, answer.clone())).await;
        match load(&peer, &agent.sandbox_id).await {
            Ok(rows) => assert!(allowed && rows == [row], "{name}"),
            Err(PurgeAgentsError::Conflict) => assert!(!allowed, "{name}"),
            Err(PurgeAgentsError::Driver(error)) => panic!("{name}: {error}"),
        }
    }

    // A settled timeout of another incarnation refuses the purge as well.
    let mut other = agent.clone();
    other.creation_key.push_str("-replacement");
    other.conversation.turn_timeout = Some(expired);
    let row = agent_document(&other).unwrap();
    let peer = Peer::start(move |command| found(command, vec![row.clone()])).await;
    assert!(matches!(
        load(&peer, &agent.sandbox_id).await,
        Err(PurgeAgentsError::Conflict)
    ));

    for (observed, has_timeout, blocks, allowed) in [
        ("sbx-a", true, false, true),
        ("sbx-a", true, true, false),
        ("sbx-a", false, false, false),
        ("sbx-b", true, false, false),
        ("sbx-b", true, true, false),
    ] {
        let accepted = allows_decoded_agent_purge("sbx-a", observed, has_timeout, || blocks);
        assert_eq!(accepted, allowed, "{observed} {has_timeout} {blocks}");
    }
}

#[tokio::test]
async fn every_agent_of_the_sandbox_is_checked_in_the_purge_session() {
    let (agent, _) = waiting();
    let rows: Vec<_> = (0..3)
        .map(|index| {
            let mut agent = agent.clone();
            agent.id = AgentId(format!("child-{index}"));
            agent_document(&agent).unwrap()
        })
        .collect();
    let answer = rows.clone();
    let peer = Peer::start(move |command| found(command, answer.clone())).await;
    assert_eq!(load(&peer, &agent.sandbox_id).await.unwrap(), rows);
    let sent = peer.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].get_str("find").unwrap(), "agents");
    let selected = agent_filter(agent.sandbox_id.as_str());
    assert_eq!(sent[0].get_document("filter").unwrap(), &selected);
    assert_eq!(sent[0].get_i32("batchSize").unwrap(), 16);
    // The read is part of the open transaction.
    assert!(!sent[0].get_bool("autocommit").unwrap());
    assert!(sent[0].contains_key("lsid") && sent[0].contains_key("txnNumber"));

    // One bad row at any place refuses the whole purge.
    let changes: [fn(&mut Document); 2] = [
        |row| drop(row.insert("sandbox_id", "another")),
        |row| {
            let record = row.get_document_mut("record").unwrap();
            let conversation = record.get_document_mut("conversation").unwrap();
            conversation.insert("turn_timeout", "unreadable");
        },
    ];
    for at in 0..3 {
        for change in changes {
            let mut answer = rows.clone();
            change(&mut answer[at]);
            let peer = Peer::start(move |command| found(command, answer.clone())).await;
            assert!(matches!(
                load(&peer, &agent.sandbox_id).await,
                Err(PurgeAgentsError::Conflict)
            ));
        }
    }

    // A driver error stays a driver error.
    let peer = Peer::start(|command| {
        command
            .contains_key("find")
            .then(|| doc! {"ok": 0, "code": 8_000, "errmsg": "read refused"})
    })
    .await;
    assert!(matches!(
        load(&peer, &agent.sandbox_id).await,
        Err(PurgeAgentsError::Driver(error)) if error.to_string().contains("read refused")
    ));
}
