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
            doc! {"agents": [{"_id": Bson::Null}]},
            "missing retirement prefetch agent _id",
        ),
        (
            doc! {"agents": [{"_id": false, "legacy_log_tail": {}}]},
            "invalid retirement prefetch legacy_log_tail",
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

    let head_seq = "$agent_log_integrity_v1.head_seq";
    let expected_lookup = doc! { "$lookup": {
        "from": "fixture_agent_log",
        "localField": "_id",
        "foreignField": "agent_id",
        "let": {
            "min_seq": {
                "$cond": [
                    { "$or": [
                        { "$ne": [{ "$type": "$agent_log_format_v1" }, "missing"] },
                        { "$not": [{ "$in": [{ "$type": head_seq }, ["int", "long"]] }] },
                        { "$lt": [head_seq, 0_i64] },
                    ] },
                    { "$literal": Bson::MaxKey },
                    { "$cond": [
                        { "$gt": [head_seq, 0_i64] },
                        head_seq,
                        { "$literal": Bson::MinKey },
                    ] },
                ]
            },
        },
        "pipeline": [
            { "$match": { "$expr": { "$gte": ["$seq", "$$min_seq"] } } },
            { "$sort": { "seq": 1 } },
            { "$limit": 2_i64 },
        ],
        "as": "legacy_log_tail",
    } };
    assert_eq!(
        raw(&legacy_log_tail_lookup("fixture_agent_log")).as_bytes(),
        raw(&expected_lookup).as_bytes(),
    );

    let expected_budget_keys = doc! {
        "$concatArrays": [
            { "$map": {
                "input": { "$filter": {
                    "input": "$unfinished_commands",
                    "as": "cmd",
                    "cond": { "$eq": [{ "$type": "$$cmd._id" }, "string"] },
                } },
                "as": "cmd",
                "in": { "$concat": ["command:", "$$cmd._id"] },
            } },
            { "$map": {
                "input": { "$filter": {
                    "input": "$agents",
                    "as": "ag",
                    "cond": { "$and": [
                        { "$eq": [{ "$type": "$$ag._id" }, "string"] },
                        { "$in": [
                            { "$type": "$$ag.record.conversation.active_turn" },
                            ["int", "long"],
                        ] },
                    ] },
                } },
                "as": "ag",
                "in": { "$concat": [
                    "turn:",
                    "$$ag._id",
                    ":",
                    { "$toString": "$$ag.record.conversation.active_turn" },
                ] },
            } },
        ]
    };
    assert_eq!(
        raw(&budget_keys_expr()).as_bytes(),
        raw(&expected_budget_keys).as_bytes(),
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
