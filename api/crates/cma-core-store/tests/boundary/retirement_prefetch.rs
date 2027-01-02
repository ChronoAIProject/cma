use cma_core_store::sandbox_storage::retirement_prefetch::{
    budget_keys_expr, decode_raw_batch, legacy_log_tail_lookup, matches_migrated_debt,
    rules::{
        prefetch_agent_evidence, prefetch_agent_field, prefetch_batch_evidence,
        prefetch_batch_field, AgentField, BatchField, MissingEvidence,
    },
    sandbox_projection_stage,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, Document, RawDocumentBuf};

fn raw(document: &Document) -> RawDocumentBuf {
    RawDocumentBuf::try_from(document).expect("encode a raw prefetch")
}

fn refusal(document: &Document) -> String {
    match decode_raw_batch(&raw(document)) {
        Err(SandboxStoreError::Corrupt(message)) => message,
        other => panic!("expected a corrupt prefetch, got {other:?}"),
    }
}

#[test]
fn prefetch_routes_only_the_exact_field_names() {
    for (name, agents) in [
        ("agents", true),
        ("Agents", false),
        ("agents ", false),
        ("agent", false),
        ("sandbox", false),
        ("", false),
    ] {
        assert_eq!(prefetch_batch_field(name) == BatchField::Agents, agents);
    }
    for (name, tails) in [
        ("legacy_log_tail", true),
        ("legacy_log_tails", false),
        ("Legacy_log_tail", false),
        ("_id", false),
        ("", false),
    ] {
        assert_eq!(prefetch_agent_field(name) == AgentField::LogTails, tails);
    }
}

#[test]
fn raw_prefetch_keeps_log_tail_bytes_and_refusal_order() {
    let first = doc! {"_id": "log-1", "seq": 7_i64, "nested": {"b": 2, "a": 1}};
    let second = doc! {"_id": "log-2", "seq": 8_i32};
    let batch = doc! {
        "sandbox": [{"_id": "sandbox"}],
        "agents": [
            {"_id": "one", "legacy_log_tail": [first.clone(), second.clone()], "revision": 3_i64},
            {"legacy_log_tail": [], "_id": "two"},
        ],
        "unfinished_commands": [],
    };
    let (rest, agents, tails) = decode_raw_batch(&raw(&batch)).expect("decode the prefetch");
    assert_eq!(
        rest,
        doc! {"sandbox": [{"_id": "sandbox"}], "unfinished_commands": []}
    );
    assert_eq!(
        agents,
        vec![doc! {"_id": "one", "revision": 3_i64}, doc! {"_id": "two"}]
    );
    assert_eq!(tails.len(), 2);
    let bytes: Vec<_> = tails["one"].iter().map(|tail| tail.as_bytes()).collect();
    assert_eq!(bytes, [raw(&first).as_bytes(), raw(&second).as_bytes()]);
    assert!(tails["two"].is_empty());

    let empty = decode_raw_batch(&raw(&doc! {"agents": []})).expect("retain an empty list");
    assert!(empty.0.is_empty() && empty.1.is_empty() && empty.2.is_empty());

    for (batch, message) in [
        (doc! {}, "missing retirement prefetch agents"),
        (
            doc! {"agents": Bson::Null},
            "invalid retirement prefetch agents",
        ),
        (doc! {"agents": [1]}, "invalid retirement prefetch agent"),
        (
            doc! {"agents": [{}]},
            "missing retirement prefetch agent _id",
        ),
        (
            doc! {"agents": [{"_id": 1, "legacy_log_tail": []}]},
            "missing retirement prefetch agent _id",
        ),
        (
            doc! {"agents": [{"_id": "one"}]},
            "missing retirement prefetch legacy_log_tail",
        ),
        (
            doc! {"agents": [{"_id": "one", "legacy_log_tail": {}}]},
            "invalid retirement prefetch legacy_log_tail",
        ),
        (
            doc! {"agents": [{"_id": "one", "legacy_log_tail": [1]}]},
            "invalid retirement prefetch legacy_log_tail entry",
        ),
    ] {
        assert_eq!(refusal(&batch), message);
    }

    assert_eq!(prefetch_agent_evidence(Some(1), Some(2)), Ok((1, 2)));
    assert_eq!(
        prefetch_agent_evidence(None::<u8>, None::<u8>),
        Err(MissingEvidence::AgentId)
    );
    assert_eq!(
        prefetch_agent_evidence(Some(1), None::<u8>),
        Err(MissingEvidence::LogTails)
    );
    assert_eq!(prefetch_batch_evidence(Some(0)), Ok(0));
    assert_eq!(
        prefetch_batch_evidence(None::<u8>),
        Err(MissingEvidence::Agents)
    );
}

#[test]
fn prefetch_stages_keep_their_original_terms() {
    let projection = sandbox_projection_stage();
    let removed = projection.get_document("$set").expect("a $set stage");
    assert_eq!(
        removed.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "warm_pool_v2_claim_guard",
            "op_create_workspace",
            "op_create_workspace_lineage",
            "op_create_additional_workspaces",
            "op_create_provider_posts",
            "op_create_publication_session",
            "op_create_publication_at",
            "op_image_update_rollback",
            "op_image_update_target_dispatch",
        ]
    );
    assert!(removed
        .values()
        .all(|value| value == &Bson::String("$$REMOVE".into())));

    let stage = legacy_log_tail_lookup("agent_log");
    let lookup = stage.get_document("$lookup").expect("a $lookup stage");
    assert_eq!(lookup.get_str("from").ok(), Some("agent_log"));
    assert_eq!(lookup.get_str("as").ok(), Some("legacy_log_tail"));
    assert_eq!(
        lookup.get_array("pipeline").expect("a tail pipeline"),
        &vec![
            Bson::Document(doc! {"$match": {"$expr": {"$gte": ["$seq", "$$min_seq"]}}}),
            Bson::Document(doc! {"$sort": {"seq": 1}}),
            Bson::Document(doc! {"$limit": 2_i64}),
        ]
    );
    let bound = lookup
        .get_document("let")
        .and_then(|bounds| bounds.get_document("min_seq"))
        .and_then(|bound| bound.get_array("$cond"))
        .expect("a lower sequence bound");
    assert_eq!(bound[1], Bson::Document(doc! {"$literal": Bson::MaxKey}));

    let keys = budget_keys_expr();
    let sources = keys.get_array("$concatArrays").expect("two key sources");
    let prefixes: Vec<_> = sources
        .iter()
        .map(|source| {
            source
                .as_document()
                .expect("a map")
                .get_document("$map")
                .expect("a $map stage")
                .get_document("in")
                .expect("a key expression")
                .get_array("$concat")
                .expect("a joined key")[0]
                .clone()
        })
        .collect();
    assert_eq!(
        prefixes,
        [
            Bson::String("command:".into()),
            Bson::String("turn:".into())
        ]
    );
}

#[test]
fn migrated_debt_checks_the_raw_fence_tags_and_full_key_set() {
    let keys = ["credential", "channel", "home"].map(str::to_owned);
    for key in &keys {
        let narrow = doc! {"_id": key.as_str(), "op_fence": 17_i32};
        let wide = doc! {"_id": key.as_str(), "op_fence": 17_i64};
        assert!(matches_migrated_debt(&narrow, &keys, 17));
        assert!(matches_migrated_debt(&wide, &keys, 17));
    }
    let matching = doc! {"_id": "home", "op_fence": 17_i64};
    for field in ["op_id", "resource_id", "resource_kind"] {
        let mut tagged = matching.clone();
        tagged.insert(field, Bson::Null);
        assert!(!matches_migrated_debt(&tagged, &keys, 17), "{field}");
    }
    for row in [
        doc! {"_id": "home", "op_fence": 17.0},
        doc! {"_id": "home", "op_fence": "17"},
        doc! {"_id": "home", "op_fence": Bson::Null},
        doc! {"_id": "home"},
        doc! {"_id": "home", "op_fence": 18_i64},
        doc! {"_id": "foreign", "op_fence": 17_i64},
        doc! {"_id": 17_i32, "op_fence": 17_i64},
        doc! {"op_fence": 17_i64},
    ] {
        assert!(!matches_migrated_debt(&row, &keys, 17), "{row:?}");
    }
    let wide = doc! {"_id": "channel", "op_fence": i64::MAX};
    assert!(matches_migrated_debt(&wide, &keys, i64::MAX));
}
