use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use layer2_core::sandbox::store::{AgentWorkDiscovery, PendingAgentWork, StartupWorkFilter};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    AgentStatus,
};
use layer2_core::{AgentId, SandboxId};
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::{ClientOptions, Hint, ServerAddress};
use mongodb::Client;

use super::discovery::{
    filtered_owned_candidates_pipeline_scoped, filtered_owned_pipeline,
    filtered_owned_pipeline_scoped, filtered_pipeline, filtered_pipeline_scoped, owned_pipeline,
    pipeline, pipeline_hint, DiscoveryScope,
};
use super::ownership;
use super::FIELD as PACING_FIELD;
use crate::store::agent_inspection_park::FIELD as PARK_FIELD;
use crate::store::agent_ownership::MongoAgentOwnership;
use crate::store::sandbox_mongo::MongoSandboxStore;
use cma_core_store::agent_failure_pacing::discovery::{
    marker_probe_filter, ordinary_probe_filter, paced_probe_filter, pacing_latest, DUE_WORK_INDEX,
    PACED_WORK_INDEX,
};

const NOW: &str = "2026-11-29T10:00:00Z";

fn test_store(inspection_park: bool, ownership_hints: bool) -> MongoSandboxStore {
    let options = ClientOptions::builder()
        .hosts(vec![ServerAddress::Tcp {
            host: "127.0.0.1".into(),
            port: Some(1),
        }])
        .build();
    let client = Client::with_options(options).unwrap();
    let mut store = MongoSandboxStore::audit_handles(&client, "discovery_scope_test")
        .with_agent_inspection_parking(inspection_park)
        .with_ownership_retry_hints(ownership_hints);
    if ownership_hints {
        store.agent_ownership = Some(Arc::new(MongoAgentOwnership::handles(
            &client,
            "discovery_scope_test",
        )));
    }
    store
}

fn contains_key(value: &Bson, key: &str) -> bool {
    match value {
        Bson::Document(document) => {
            document.contains_key(key) || document.values().any(|v| contains_key(v, key))
        }
        Bson::Array(values) => values.iter().any(|v| contains_key(v, key)),
        _ => false,
    }
}

fn contains_str(value: &Bson, needle: &str) -> bool {
    match value {
        Bson::String(s) => s == needle,
        Bson::Document(document) => document.values().any(|v| contains_str(v, needle)),
        Bson::Array(values) => values.iter().any(|v| contains_str(v, needle)),
        _ => false,
    }
}

fn stage_names(pipeline: &[Document]) -> Vec<&str> {
    pipeline
        .iter()
        .filter_map(|stage| stage.keys().next().map(String::as_str))
        .collect()
}

fn has_lookup_as(pipeline: &[Document], target: &str) -> bool {
    let root = Bson::Array(pipeline.iter().cloned().map(Bson::Document).collect());
    fn walk(value: &Bson, target: &str) -> bool {
        match value {
            Bson::Document(document) => {
                if let Ok(lookup) = document.get_document("$lookup") {
                    if lookup.get_str("as").ok() == Some(target) {
                        return true;
                    }
                }
                document.values().any(|v| walk(v, target))
            }
            Bson::Array(values) => values.iter().any(|v| walk(v, target)),
            _ => false,
        }
    }
    walk(&root, target)
}

#[tokio::test]
async fn scoped_pipelines_omit_inactive_arms_and_union_stages() {
    let store = test_store(true, true);
    let holds = BTreeSet::new();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);

    let ordinary_only = DiscoveryScope {
        ordinary: true,
        paced: false,
        inspection_park: false,
        ownership_hints: false,
    };
    let paced_only = DiscoveryScope {
        ordinary: false,
        paced: true,
        inspection_park: false,
        ownership_hints: false,
    };
    let both = DiscoveryScope {
        ordinary: true,
        paced: true,
        inspection_park: false,
        ownership_hints: false,
    };

    for (ordinary_pipe, paced_pipe, both_pipe) in [
        (
            filtered_pipeline_scoped(&store, NOW, 25, filter, ordinary_only),
            filtered_pipeline_scoped(&store, NOW, 25, filter, paced_only),
            filtered_pipeline_scoped(&store, NOW, 25, filter, both),
        ),
        (
            filtered_owned_pipeline_scoped(&store, NOW, 100, Some("agt_0"), filter, ordinary_only),
            filtered_owned_pipeline_scoped(&store, NOW, 100, Some("agt_0"), filter, paced_only),
            filtered_owned_pipeline_scoped(&store, NOW, 100, Some("agt_0"), filter, both),
        ),
    ] {
        assert_eq!(
            stage_names(&ordinary_pipe),
            vec!["$match", "$sort", "$limit", "$project"]
        );
        let ordinary_match = ordinary_pipe[0].get_document("$match").unwrap();
        assert_eq!(
            ordinary_match.get_document("work_ready_at").unwrap(),
            &doc! {"$lte": NOW}
        );
        assert!(!ordinary_match.contains_key(format!("{PACING_FIELD}.until")));
        assert!(!has_lookup_as(&ordinary_pipe, "pacing_sandbox"));
        assert!(!has_lookup_as(&ordinary_pipe, "pacing_workspace"));
        assert!(!has_lookup_as(&ordinary_pipe, "pacing_worktree"));

        let paced_stages = stage_names(&paced_pipe);
        assert!(!paced_stages.contains(&"$unionWith"));
        assert!(!paced_stages.contains(&"$group"));
        let paced_match = paced_pipe[0].get_document("$match").unwrap();
        assert!(!paced_match.contains_key("work_ready_at"));
        assert!(paced_match.contains_key(format!("{PACING_FIELD}.until")));
        assert!(has_lookup_as(&paced_pipe, "pacing_sandbox"));
        assert!(has_lookup_as(&paced_pipe, "pacing_workspace"));
        assert!(has_lookup_as(&paced_pipe, "pacing_worktree"));
        // Minimal wake projection omits ownership hint fields when hints are absent.
        let wake_project = paced_pipe[1].get_document("$project").unwrap();
        assert!(!wake_project.contains_key(ownership::FIELD));

        let both_stages = stage_names(&both_pipe);
        assert!(both_stages.contains(&"$unionWith"));
        assert!(both_stages.contains(&"$group"));
    }

    let empty = DiscoveryScope {
        ordinary: false,
        paced: false,
        inspection_park: false,
        ownership_hints: false,
    };
    let empty_pipe = filtered_pipeline_scoped(&store, NOW, 25, filter, empty);
    assert_eq!(stage_names(&empty_pipe), vec!["$match", "$project"]);
    assert!(!has_lookup_as(&empty_pipe, "pacing_sandbox"));
}

#[tokio::test]
async fn scoped_pipelines_gate_inspection_park_and_ownership_hint_lookups() {
    let store = test_store(true, true);
    let holds = BTreeSet::new();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);

    for (ordinary, paced) in [(true, false), (false, true), (true, true)] {
        let without_markers = DiscoveryScope {
            ordinary,
            paced,
            inspection_park: false,
            ownership_hints: false,
        };
        let with_park = DiscoveryScope {
            ordinary,
            paced,
            inspection_park: true,
            ownership_hints: false,
        };
        let with_hints = DiscoveryScope {
            ordinary,
            paced,
            inspection_park: false,
            ownership_hints: true,
        };
        let with_both = DiscoveryScope {
            ordinary,
            paced,
            inspection_park: true,
            ownership_hints: true,
        };

        let p_none = filtered_owned_pipeline_scoped(&store, NOW, 50, None, filter, without_markers);
        assert!(!has_lookup_as(&p_none, "__inspection_park_parent"));
        assert!(!has_lookup_as(&p_none, "_ownership_retry_parents"));

        let p_park = filtered_owned_pipeline_scoped(&store, NOW, 50, None, filter, with_park);
        assert!(has_lookup_as(&p_park, "__inspection_park_parent"));
        assert!(!has_lookup_as(&p_park, "_ownership_retry_parents"));

        let p_hints = filtered_owned_pipeline_scoped(&store, NOW, 50, None, filter, with_hints);
        assert!(!has_lookup_as(&p_hints, "__inspection_park_parent"));
        assert!(has_lookup_as(&p_hints, "_ownership_retry_parents"));

        let p_both = filtered_owned_pipeline_scoped(&store, NOW, 50, None, filter, with_both);
        assert!(has_lookup_as(&p_both, "__inspection_park_parent"));
        assert!(has_lookup_as(&p_both, "_ownership_retry_parents"));
    }

    // Store feature flags remain authoritative even if scope requests markers.
    let disabled = test_store(false, false);
    let requested = DiscoveryScope {
        ordinary: true,
        paced: true,
        inspection_park: true,
        ownership_hints: true,
    };
    let pipe = filtered_pipeline_scoped(&disabled, NOW, 25, filter, requested);
    assert!(!has_lookup_as(&pipe, "__inspection_park_parent"));
    assert!(!has_lookup_as(&pipe, "_ownership_retry_parents"));
}

#[tokio::test]
async fn ownership_discovery_filter_uses_indexed_lookup_without_duplicating_active_ast() {
    let store = test_store(false, true);
    let stages = ownership::discovery::filter(&store);
    assert_eq!(
        stage_names(&stages),
        vec!["$lookup", "$set", "$match", "$unset"]
    );

    let lookup = stages[0].get_document("$lookup").unwrap();
    assert_eq!(lookup.get_str("from").unwrap(), "sandboxes");
    assert_eq!(lookup.get_str("localField").unwrap(), "record.sandbox_id");
    assert_eq!(lookup.get_str("foreignField").unwrap(), "_id");
    let let_vars = lookup.get_document("let").unwrap();
    assert_eq!(let_vars.get_str("id").unwrap(), "$record.sandbox_id");
    let active_ast = let_vars.get_document("active").unwrap();
    assert_eq!(active_ast, &ownership::discovery::active(&store));

    let sub_match = lookup.get_array("pipeline").unwrap()[0]
        .as_document()
        .unwrap()
        .get_document("$match")
        .unwrap();
    assert_eq!(
        sub_match,
        &doc! {"$expr": {"$and": ["$$active", {"$eq": ["$_id", "$$id"]}]}}
    );

    let outer_match = stages[2].get_document("$match").unwrap();
    let outer_bson = Bson::Document(outer_match.clone());
    // Hint validation lives exclusively in `$lookup.let.active`; outer `$match`
    // must not duplicate it.
    assert!(!contains_key(&outer_bson, "$bsonSize"));
    assert!(!contains_key(&outer_bson, "$objectToArray"));
    assert!(!contains_str(
        &outer_bson,
        &format!("${}.retry_classifier_version", ownership::FIELD),
    ));
    // Parent presence/type guards remain in `$match` so an empty lookup result
    // (when `$$active` is false) always makes the outer `$and` false.
    let equal = outer_match
        .get_document("$expr")
        .unwrap()
        .get_array("$not")
        .unwrap()[0]
        .as_document()
        .unwrap()
        .get_array("$and")
        .unwrap();
    assert!(!equal.contains(&Bson::Document(ownership::discovery::active(&store))));
    assert!(equal.contains(&Bson::Document(
        doc! {"$in": [{"$type": "$_ownership_retry_parent.revision"}, ["long"]]}
    )));
    assert!(equal.contains(&Bson::Document(
        doc! {"$eq": ["$_ownership_retry_parent._id", "$record.sandbox_id"]}
    )));
}

#[tokio::test]
async fn unscoped_pipeline_entrypoints_retain_full_backward_compatible_shape() {
    let store = test_store(true, true);
    let holds = BTreeSet::from([AgentId("agt_held".into())]);
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let all = DiscoveryScope::all(&super::discovery::context(&store));
    assert_eq!(
        all,
        DiscoveryScope {
            ordinary: true,
            paced: true,
            inspection_park: true,
            ownership_hints: true,
        }
    );

    assert_eq!(
        pipeline(&store, NOW, 10, &holds),
        filtered_pipeline_scoped(&store, NOW, 10, filter, all)
    );
    assert_eq!(
        filtered_pipeline(&store, NOW, 10, filter),
        filtered_pipeline_scoped(&store, NOW, 10, filter, all)
    );
    assert_eq!(
        owned_pipeline(&store, NOW, 10, Some("agt_a"), &holds),
        filtered_owned_pipeline_scoped(&store, NOW, 10, Some("agt_a"), filter, all)
    );
    assert_eq!(
        filtered_owned_pipeline(&store, NOW, 10, Some("agt_a"), filter),
        filtered_owned_pipeline_scoped(&store, NOW, 10, Some("agt_a"), filter, all)
    );
}

#[tokio::test]
async fn scoped_single_arm_pipelines_preserve_filters_and_pagination_cursor() {
    let store = test_store(false, false);
    let holds = BTreeSet::from([AgentId("agt_held".into())]);
    use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
    let parent = active_sandbox("sbx_probe");
    let mut cooling = ready_agent(&parent, "agt_cool");
    cooling.status = AgentStatus::Starting;
    cooling.ready_at = None;
    cooling.work.ready_at = NOW.into();
    cooling.work.attempts = 2;
    cooling.work.next_fence = 5;
    cooling.revision = 9;
    let admitted_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000;
    cooling.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        "startup-cooldown".into(),
        MajorOpKind::StartAgent,
        "manager".into(),
        admitted_ms,
    ));
    let cooldowns = BTreeMap::from([(
        cooling.id.clone(),
        PendingAgentWork::from_agent(&cooling).expect("numbered startup has pending work"),
    )]);
    let probe_sandbox = SandboxId("sbx_probe".into());
    let filter = AgentWorkDiscovery {
        receiver_holds: &holds,
        startup: StartupWorkFilter::Probe(&probe_sandbox),
        acquisition_cooldowns: Some(&cooldowns),
    };
    for scope in [
        DiscoveryScope {
            ordinary: true,
            paced: false,
            inspection_park: false,
            ownership_hints: false,
        },
        DiscoveryScope {
            ordinary: false,
            paced: true,
            inspection_park: false,
            ownership_hints: false,
        },
    ] {
        let pipe =
            filtered_owned_pipeline_scoped(&store, NOW, 100, Some("agt_last"), filter, scope);
        let initial = pipe[0].get_document("$match").unwrap();
        assert_eq!(
            initial.get_document("_id").unwrap(),
            &doc! {"$gt": "agt_last"}
        );
        assert_eq!(initial.get_str("record.sandbox_id").unwrap(), "sbx_probe");
        assert_eq!(initial.get_array("$nor").unwrap().len(), 2);
        assert!(!initial.contains_key("$or"));
    }
}

#[test]
fn probe_filters_stay_pure_indexed_predicates_without_expr_or_lookup() {
    let latest = pacing_latest(NOW);
    assert_eq!(latest, "2026-11-29T10:05:00Z");

    let ord_unclaimed = ordinary_probe_filter(NOW, false);
    assert_eq!(
        ord_unclaimed,
        doc! {
            "document_schema_version": {"$in": [1_i64, 2_i64]},
            "work_pending": true,
            "op_lease.op_kind": {"$ne": "start_agent"},
            "$or": [
                {"work_lease_expires_at": Bson::Null},
                {"work_lease_expires_at": {"$lte": NOW}},
            ],
            "work_ready_at": {"$lte": NOW},
        }
    );
    assert!(!contains_key(&Bson::Document(ord_unclaimed), "$expr"));

    let ord_owned = ordinary_probe_filter(NOW, true);
    assert_eq!(
        ord_owned,
        doc! {
            "document_schema_version": {"$in": [1_i64, 2_i64]},
            "work_pending": true,
            "op_lease.op_kind": {"$ne": "start_agent"},
            "work_ready_at": {"$lte": NOW},
        }
    );

    let paced_unclaimed = paced_probe_filter(NOW, &latest, false);
    assert_eq!(
        paced_unclaimed,
        doc! {
            "document_schema_version": {"$in": [1_i64, 2_i64]},
            "work_pending": true,
            "op_lease.op_kind": {"$ne": "start_agent"},
            "$or": [
                {"work_lease_expires_at": Bson::Null},
                {"work_lease_expires_at": {"$lte": NOW}},
            ],
            format!("{PACING_FIELD}.until"): {"$exists": true, "$gt": NOW, "$lte": &latest},
        }
    );
    assert!(!contains_key(&Bson::Document(paced_unclaimed), "$expr"));

    let paced_owned = paced_probe_filter(NOW, &latest, true);
    assert_eq!(
        paced_owned,
        doc! {
            "document_schema_version": {"$in": [1_i64, 2_i64]},
            "work_pending": true,
            "op_lease.op_kind": {"$ne": "start_agent"},
            format!("{PACING_FIELD}.until"): {"$exists": true, "$gt": NOW, "$lte": &latest},
        }
    );

    assert_eq!(
        marker_probe_filter(PARK_FIELD),
        doc! {
            "work_pending": true,
            "op_lease.op_kind": {"$ne": "start_agent"},
            PARK_FIELD: {"$exists": true},
        }
    );
    assert_eq!(
        marker_probe_filter(ownership::FIELD),
        doc! {
            "work_pending": true,
            "op_lease.op_kind": {"$ne": "start_agent"},
            ownership::FIELD: {"$exists": true},
        }
    );
}

#[tokio::test]
async fn pipeline_hints_and_owned_candidate_projection_match_active_arms() {
    let store = test_store(false, false);
    let holds = BTreeSet::new();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let projection = doc! {"_id": 1, "work_lease_expires_at": 1, "op_lease": 1};
    let scope = |ordinary, paced| DiscoveryScope {
        ordinary,
        paced,
        inspection_park: false,
        ownership_hints: false,
    };
    let candidates = |s| {
        filtered_owned_candidates_pipeline_scoped(
            &store,
            NOW,
            100,
            None,
            filter,
            s,
            projection.clone(),
        )
    };
    for (ord, paced, expected) in [
        (false, false, None),
        (true, false, Some(DUE_WORK_INDEX)),
        (true, true, Some(DUE_WORK_INDEX)),
        (false, true, Some(PACED_WORK_INDEX)),
    ] {
        assert_eq!(
            pipeline_hint(scope(ord, paced)),
            expected.map(|n| Hint::Name(n.into()))
        );
    }

    let ord = candidates(scope(true, false));
    assert!(!has_lookup_as(&ord, "owned_candidate"));
    assert!(!stage_names(&ord).contains(&"$unwind"));
    assert!(!stage_names(&ord).contains(&"$replaceWith"));
    assert_eq!(
        ord.last().unwrap().get_document("$project").unwrap(),
        &projection
    );

    for active in [scope(false, true), scope(true, true)] {
        let pipe = candidates(active);
        assert!(has_lookup_as(&pipe, "owned_candidate"));
        assert!(stage_names(&pipe).contains(&"$unwind"));
        assert!(stage_names(&pipe).contains(&"$replaceWith"));
        if !active.ordinary {
            let until = pipe[0]
                .get_document("$match")
                .unwrap()
                .get_document(format!("{PACING_FIELD}.until"))
                .unwrap();
            assert!(until.get_bool("$exists").unwrap());
        }
    }
}
