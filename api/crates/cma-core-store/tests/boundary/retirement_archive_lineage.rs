use std::collections::BTreeSet;

use cma_core_store::retirement_archive::{
    lineage::{foreign_parent_filter, lineage_agent, Lineage},
    lineage_rules::*,
    REFUSED,
};
use layer2_core::{sandbox::AgentLogKind, WorkspaceId, WorktreeId};
use mongodb::bson::{doc, Bson};

fn names(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn created(workspace: &str, worktree: &str) -> AgentLogKind {
    AgentLogKind::Created {
        workspace_id: WorkspaceId(workspace.into()),
        worktree_id: WorktreeId(worktree.into()),
    }
}

#[test]
fn the_lineage_has_a_fixed_limit() {
    assert_eq!(LINEAGE_LIMIT, 100_000);
    assert!(archive_lineage_fits(100_000));
    assert!(!archive_lineage_fits(100_001));

    let mut ids: BTreeSet<_> = (0..LINEAGE_LIMIT - 1)
        .map(|id| format!("id_{id}"))
        .collect();
    let mut agents = BTreeSet::new();
    let mut lineage = Lineage {
        ids: &mut ids,
        agents: &mut agents,
    };
    assert_eq!(lineage.add("agt_last".into(), [None, None]), Ok(()));
    assert_eq!(lineage.add("agt_last".into(), [None, None]), Ok(()));
    assert_eq!(lineage.add("agt_over".into(), [None, None]), Err(REFUSED));
}

#[test]
fn only_the_same_sandbox_name_belongs_to_the_lineage() {
    assert!(archive_lineage_same_sandbox("sbx_one", "sbx_one"));
    for other in ["sbx_two", "sbx_one ", "SBX_ONE", ""] {
        assert!(!archive_lineage_same_sandbox(other, "sbx_one"), "{other}");
    }
}

#[test]
fn only_a_text_names_an_agent() {
    let text = Bson::from("agt_one");
    assert_eq!(
        lineage_agent(Some(&text)),
        (LineageAgent::Text, Some("agt_one"))
    );
    assert_eq!(lineage_agent(None), (LineageAgent::Missing, None));
    for (kind, value) in super::bson_values::every_value() {
        let named = match &value {
            Bson::Null => (LineageAgent::Null, None),
            Bson::String(agent) => (LineageAgent::Text, Some(agent.as_str())),
            _ => (LineageAgent::Other, None),
        };
        assert_eq!(lineage_agent(Some(&value)), named, "{kind}");
    }

    for (stored, required, taken) in [
        (Some(&text), false, Some(true)),
        (Some(&text), true, Some(true)),
        (None, false, Some(false)),
        (Some(&Bson::Null), false, Some(false)),
        (None, true, None),
        (Some(&Bson::Null), true, None),
        (Some(&Bson::Int64(1)), false, None),
    ] {
        let (mut ids, mut agents) = (names(&[]), names(&[]));
        let result = Lineage {
            ids: &mut ids,
            agents: &mut agents,
        }
        .take_agent(stored, required);
        assert_eq!(result.ok(), taken.map(|_| ()), "{stored:?} {required}");
        let expected = if taken == Some(true) {
            names(&["agt_one"])
        } else {
            names(&[])
        };
        assert_eq!((&ids, &agents), (&expected, &expected));
    }
}

#[test]
fn only_a_first_creation_entry_in_known_resources_binds() {
    for (sequence, kind, binds) in [
        (1, created("wsp_one", "wtr_one"), true),
        (2, created("wsp_one", "wtr_one"), false),
        (1, created("wsp_two", "wtr_one"), false),
        (1, created("wsp_one", "wtr_two"), false),
    ] {
        let (mut ids, mut agents) = (names(&["wsp_one", "wtr_one"]), names(&[]));
        let result = Lineage {
            ids: &mut ids,
            agents: &mut agents,
        }
        .take_creation("agt_one", sequence, &kind);
        assert_eq!(result, if binds { Ok(()) } else { Err(REFUSED) });
        assert_eq!(agents.contains("agt_one"), binds);
        assert_eq!(ids.contains("agt_one"), binds);
    }
}

#[test]
fn a_foreign_parent_is_asked_for_by_both_stored_names() {
    assert_eq!(
        foreign_parent_filter(&names(&["agt_two", "agt_one"]), "sbx_one"),
        doc! {
            "_id": {"$in": ["agt_one", "agt_two"]},
            "$or": [
                {"sandbox_id": {"$ne": "sbx_one"}},
                {"record.sandbox_id": {"$ne": "sbx_one"}},
            ],
        }
    );
}
