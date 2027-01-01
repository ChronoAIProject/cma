use cma_core_store::{
    agent_title_state::mutation::TitleMutation,
    agent_titles::{
        claims::{title_lineage, title_parent_filter, CLAIM_LINEAGE},
        publication::{rules::*, *},
    },
    guarded::RuntimeGenerationField::{AgentConversation, SandboxProvision},
};
use layer2_core::{
    sandbox::{
        store::SandboxStoreError, Agent, AgentLogKind, AgentTitle, AgentTitleSource,
        AgentTitleStoreError, RuntimeBinding, Sandbox, SandboxStatus,
    },
    SubjectId,
};
use mongodb::bson::{doc, Bson, Document};

use super::retained_decisions::{agent, sandbox};

#[test]
fn a_title_takes_the_next_revision_and_sequence() {
    use TitlePublicationStep::{Next, NoRevision, NoSequence};
    let next = Next {
        revision: 6,
        sequence: 10,
    };
    assert_eq!(title_publication_step(5, 9), next);
    assert_eq!(title_publication_step(u64::MAX, 9), NoRevision);
    assert_eq!(title_publication_step(u64::MAX, u64::MAX), NoRevision);
    assert_eq!(title_publication_step(5, u64::MAX), NoSequence);

    let mut current = agent();
    current.conversation.last_seq = 9;
    let mutation = TitleMutation::User {
        id: current.id.clone(),
        title: AgentTitle::new("A title").unwrap(),
        set_at: "2026-09-05T01:00:00Z".into(),
        operation_token: "token".into(),
    };
    let (next, entry, stored) = next_title_state(&current, &mutation).unwrap();
    let mut expected = current.clone();
    expected.title = Some("A title".into());
    expected.updated_at = "2026-09-05T01:00:00Z".into();
    expected.revision = 6;
    expected.conversation.last_seq = 10;
    assert_eq!(next, expected);
    assert_eq!((&entry.agent_id, entry.seq), (&current.id, 10));
    assert_eq!(entry.appended_at, "2026-09-05T01:00:00Z");
    assert_eq!(
        entry.kind,
        AgentLogKind::TitleSet {
            title: "A title".into(),
            source: AgentTitleSource::User.as_str().into(),
        }
    );
    assert_eq!(stored.agent_id, current.id);
    assert_eq!(&stored.title, mutation.title());
    assert_eq!(stored.source, AgentTitleSource::User);
    assert_eq!(stored.set_at, "2026-09-05T01:00:00Z");

    current.conversation.last_seq = u64::MAX;
    assert_eq!(
        next_title_state(&current, &mutation).err(),
        Some(AgentTitleStoreError::SequenceConflict)
    );
    current.revision = u64::MAX;
    assert_eq!(
        next_title_state(&current, &mutation).err(),
        Some(AgentTitleStoreError::Unavailable)
    );
}

#[test]
fn only_a_positive_generation_guards_a_title() {
    use GuardGeneration::{Absent, Bound, Corrupt};
    for (stored, expected) in [
        (StoredGeneration::Int64(7), Bound(7)),
        (StoredGeneration::Int64(i64::MAX), Bound(i64::MAX as u64)),
        (StoredGeneration::Int64(0), Corrupt),
        (StoredGeneration::Int64(-1), Corrupt),
        (StoredGeneration::Null, Absent),
        (StoredGeneration::Malformed, Corrupt),
    ] {
        assert_eq!(title_guard_generation(stored), expected);
    }
}

#[test]
fn each_stored_generation_is_named_by_its_type() {
    for (stored, expected) in [
        (Some(Bson::Int64(7)), StoredGeneration::Int64(7)),
        (Some(Bson::Int64(-1)), StoredGeneration::Int64(-1)),
        (Some(Bson::Null), StoredGeneration::Null),
        (Some(Bson::Int32(7)), StoredGeneration::Malformed),
        (Some(Bson::Double(7.0)), StoredGeneration::Malformed),
        (Some(Bson::String("7".into())), StoredGeneration::Malformed),
        (None, StoredGeneration::Malformed),
    ] {
        assert_eq!(stored_generation(stored.as_ref()), expected);
    }
}

fn running(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    if row.contains_key("corrupt") {
        return Err(SandboxStoreError::Corrupt("fixture".into()));
    }
    let mut sandbox = sandbox();
    sandbox.status = SandboxStatus::Active;
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(2),
        bound_at: "2026-09-05T00:00:00Z".into(),
    });
    Ok(sandbox)
}

/// The Agent row of a claim, the Agent, the Sandbox row and the lineage of the claim.
fn claimed() -> (Document, Agent, Document, Document) {
    let agent = agent();
    let parent = doc! {"revision": 3_i64, "op_lease": {"op_fence": 8_i64}};
    let lineage = title_lineage(&agent, &running(&parent).unwrap(), &parent)
        .unwrap()
        .unwrap();
    let row = doc! {CLAIM_LINEAGE: lineage.clone()};
    (row, agent, parent, lineage)
}

#[test]
fn a_parent_guard_needs_the_unchanged_lineage() {
    let (row, agent, parent, lineage) = claimed();
    let guard = |row: &Document, agent: &Agent, parent: Option<&Document>| {
        automatic_parent_guard(row, agent, parent, running)
    };
    assert_eq!(
        guard(&row, &agent, Some(&parent)),
        Ok(Some(TitleGuard {
            generation: 2,
            predicate: title_parent_filter(&parent, &lineage).unwrap(),
        }))
    );

    assert_eq!(guard(&doc! {}, &agent, Some(&parent)), Ok(None));
    assert_eq!(guard(&row, &agent, None), Ok(None));
    let mut moved = agent.clone();
    moved.conversation.runtime_generation = Some(5);
    assert_eq!(guard(&row, &moved, Some(&parent)), Ok(None));
    let mut foreign = agent.clone();
    foreign.owner = SubjectId("another".into());
    assert_eq!(guard(&row, &foreign, Some(&parent)), Ok(None));
    let refenced = doc! {"revision": 3_i64, "op_lease": {"op_fence": 9_i64}};
    assert_eq!(guard(&row, &agent, Some(&refenced)), Ok(None));
    assert!(guard(&row, &agent, Some(&doc! {"corrupt": true})).is_err());
}

#[test]
fn an_agent_guard_adds_the_stored_lineage() {
    let (mut row, agent, _, lineage) = claimed();
    let filter = doc! {"_id": "agt_fixture", "revision": 5_i64};
    let mut predicate = filter.clone();
    predicate.extend(doc! {
        CLAIM_LINEAGE: lineage.clone(),
        "owner": "owner",
        "sandbox_id": "sbx_lifecycle",
    });
    assert_eq!(
        automatic_agent_guard(filter.clone(), &row, &agent),
        Ok(Some(TitleGuard {
            generation: 4,
            predicate,
        }))
    );
    assert_eq!(
        automatic_agent_guard(filter.clone(), &doc! {}, &agent),
        Err(AgentTitleStoreError::Corrupt)
    );
    for (generation, expected) in [
        (Bson::Null, Ok(None)),
        (Bson::Int64(0), Err(AgentTitleStoreError::Corrupt)),
        (Bson::Int32(4), Err(AgentTitleStoreError::Corrupt)),
    ] {
        let stored = row.get_document_mut(CLAIM_LINEAGE).unwrap();
        stored.insert("agent_generation", generation);
        assert_eq!(
            automatic_agent_guard(filter.clone(), &row, &agent),
            expected
        );
    }
    assert_eq!(
        publication_fence_write(),
        doc! {"$inc": {"title_publication_fence": 1_i64}}
    );
}

#[test]
fn each_guard_holds_the_generation_of_its_own_row() {
    const AGENT: &str = "record.conversation.runtime_generation";
    const SANDBOX: &str = "record.runtime.provision_generation";
    let guard = |generation| TitleGuard {
        generation,
        predicate: doc! {"revision": 5_i64},
    };
    for (field, own, other) in [
        (SandboxProvision, SANDBOX, AGENT),
        (AgentConversation, AGENT, SANDBOX),
    ] {
        let filter = guard_filter("row", field, guard(4)).unwrap();
        assert_eq!(filter.get_str("_id").unwrap(), "row");
        assert_eq!(filter.get_i64(own).unwrap(), 4);
        assert!(!filter.contains_key(other));
        let conditions = filter.get_array("$and").unwrap();
        assert!(conditions.contains(&doc! {"revision": 5_i64}.into()));
        // A generation that no row can hold has no guard.
        assert_eq!(
            guard_filter("row", field, guard(u64::MAX)),
            Err(AgentTitleStoreError::Corrupt)
        );
    }
}
