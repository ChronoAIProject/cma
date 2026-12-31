use cma_core_store::sandbox_storage::retirement_prefetch::{
    budget_keys_expr, decode_raw_batch, legacy_log_tail_lookup, matches_migrated_debt,
    retirement_prefetch_pipeline,
    rules::{
        claim_evidence, prefetch_agent_evidence, prefetch_agent_field, prefetch_batch_evidence,
        prefetch_batch_field, prefetch_scope, single_prefetch_row, AgentField, BatchField,
        ClaimEvidence, MissingEvidence, SecondSandbox,
    },
    sandbox_projection_stage, RetirementPrefetchNames, RetirementPrefetchRequest,
    SegmentedAgentPrefetch,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{OperationClaim, SandboxId, SubjectId};
use mongodb::bson::{doc, Bson, Document, RawDocumentBuf};
use std::collections::HashMap;
use std::time::{Duration, SystemTime};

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
fn a_list_at_its_limit_is_not_used() {
    for (agents, commands, tails, settles) in [
        (0, 0, true, true),
        (63, 127, true, true),
        (63, 128, true, false),
        (64, 0, false, false),
        (64, 128, false, false),
    ] {
        for (segmented, active) in [(true, true), (true, false), (false, true), (false, false)] {
            let scope = prefetch_scope(agents, commands, segmented, active);
            assert_eq!(scope.log_tails, tails);
            assert_eq!(scope.commands, settles);
            assert_eq!(scope.segmented, tails && segmented);
            assert_eq!(scope.active_proofs, tails && segmented && active);
        }
    }
}

#[test]
fn the_claim_and_its_account_are_read_together() {
    assert_eq!(single_prefetch_row(None::<u8>, false), Ok(None));
    assert_eq!(single_prefetch_row(Some(1), false), Ok(Some(1)));
    assert_eq!(single_prefetch_row(Some(1), true), Err(SecondSandbox));

    for claim in [None, Some("claim")] {
        for deletions in [vec![], vec!["deletion"], vec!["deletion", "other"]] {
            let account_erasing = !deletions.is_empty();
            assert_eq!(
                claim_evidence(Some((claim, deletions))),
                ClaimEvidence {
                    operation_claim: claim,
                    account_erasing
                }
            );
        }
    }
    assert_eq!(
        claim_evidence(None::<(Option<&str>, Vec<&str>)>),
        ClaimEvidence {
            operation_claim: None,
            account_erasing: false
        }
    );
}

#[test]
fn only_the_unscoped_predecessor_debt_matches() {
    let keys = ["revoke".to_owned(), "unbind".to_owned(), "home".to_owned()];
    for key in &keys {
        for fence in [Bson::Int64(7), Bson::Int32(7)] {
            let row = doc! { "_id": key, "op_fence": fence };
            assert!(matches_migrated_debt(&row, &keys, 7));
            assert!(!matches_migrated_debt(&row, &keys, 8));
            for field in ["op_id", "resource_id", "resource_kind"] {
                let mut scoped = row.clone();
                scoped.insert(field, Bson::Null);
                assert!(!matches_migrated_debt(&scoped, &keys, 7));
            }
        }
    }
    for row in [
        doc! { "_id": "other", "op_fence": 7_i64 },
        doc! { "_id": 1, "op_fence": 7_i64 },
        doc! { "_id": "home" },
        doc! { "_id": "home", "op_fence": 7.0 },
        doc! { "op_fence": 7_i64 },
    ] {
        assert!(!matches_migrated_debt(&row, &keys, 7));
    }
}

#[test]
fn only_the_audit_of_the_same_incarnation_is_taken() {
    let audit = |incarnation: &str| doc! { "agent_id": "a1", "incarnation": incarnation };
    let mut prefetch = SegmentedAgentPrefetch {
        heads: HashMap::from([("a1".to_owned(), doc! { "_id": "a1" })]),
        projections: HashMap::new(),
        corrupt_audits: HashMap::from([
            ("a1".to_owned(), vec![audit("old"), audit("new")]),
            (
                "a2".to_owned(),
                vec![audit("old"), doc! { "agent_id": "a2" }],
            ),
        ]),
        segments_empty: false,
        creations: HashMap::new(),
        active_proofs: None,
    };
    let first = prefetch.take_for_agent("a1", "new");
    assert_eq!(first.head, Some(doc! { "_id": "a1" }));
    assert_eq!(first.corrupt_audit, Some(audit("new")));
    assert_eq!(first.creation_entry, Some(None));
    assert_eq!(first.active_proof, None);
    assert_eq!(prefetch.take_for_agent("a2", "new").corrupt_audit, None);
    assert_eq!(prefetch.take_for_agent("a1", "new").head, None);
}

#[test]
fn optional_lookups_follow_the_request() {
    let names = RetirementPrefetchNames {
        issuance: "issuance_rows",
        credentials: "credential_rows",
        credential_projection: doc! { "_id": 1 },
        revocations: "revocation_rows",
        account_deletions: "deletion_rows",
        model_budgets: "budget_rows",
        bindings: "binding_rows",
        usage: "usage_rows",
    };
    let (sandbox_id, owner) = (SandboxId("sbx_1".into()), SubjectId("owner".into()));
    let claim = OperationClaim::new(
        owner.clone(),
        "retire",
        "key",
        [1; 32],
        SystemTime::UNIX_EPOCH,
        Duration::from_secs(1),
    );
    let lookups = |claim, segmented, active_proofs| {
        let request = RetirementPrefetchRequest {
            sandbox_id: &sandbox_id,
            owner: &owner,
            claim,
            segmented,
            active_proofs,
        };
        let stages = retirement_prefetch_pipeline(&names, request);
        assert_eq!(
            stages[0],
            doc! { "$match": { "_id": "sbx_1", "owner": "owner" } }
        );
        stages
            .iter()
            .filter_map(|stage| stage.get_document("$lookup").ok())
            .map(|lookup| lookup.get_str("as").unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let first = [
        "outbox_debts",
        "issuance",
        "credentials",
        "revocations",
        "agents",
        "unfinished_commands",
        "command_orders",
        "model_budgets",
    ];
    let last = ["worktrees", "workspaces", "bindings", "usage"];
    let segments = [
        "log_heads",
        "log_projections",
        "log_corrupt_audits",
        "log_segments_any",
        "log_creations",
    ];
    let plain = [&first[..], &last[..]].concat();
    assert_eq!(lookups(None, false, false), plain);
    assert_eq!(lookups(None, false, true), plain);
    let segmented = [&first[..], &segments[..], &last[..]].concat();
    assert_eq!(lookups(None, true, false), segmented);
    let claimed = [
        &["operation_claim", "account_deletions"][..],
        &first[..],
        &last[..],
    ]
    .concat();
    assert_eq!(lookups(Some(&claim), false, true), claimed);
    let active = [
        &["operation_claim", "account_deletions"][..],
        &first[..],
        &segments[..],
        &["log_active_proofs"][..],
        &last[..],
    ]
    .concat();
    assert_eq!(lookups(Some(&claim), true, true), active);
}
