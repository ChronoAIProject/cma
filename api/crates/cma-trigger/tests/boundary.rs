use cma_trigger::rules::*;

#[path = "agent_access_update.rs"]
mod agent_access_update;
#[path = "admitted_agent_readback.rs"]
mod admitted_agent_readback;
#[path = "agent_admission_protocol.rs"]
mod agent_admission_protocol;
#[path = "guild_shares.rs"]
mod guild_share_cases;
#[path = "launch_home_transfer.rs"]
mod launch_home_transfer;
#[path = "launch_publisher_admission.rs"]
mod launch_publisher_admission;
#[path = "launch_service_tests/main.rs"]
mod launch_service_cases;
#[path = "nyxid_github.rs"]
mod nyxid_github_cases;
#[path = "nyxid_github_recorded_scope.rs"]
mod nyxid_github_recorded_scope_cases;
#[path = "nyxid_github_verification.rs"]
mod nyxid_github_verification_cases;
#[path = "nyxid_handoff.rs"]
mod nyxid_handoff_cases;
#[path = "nyxid_protocol.rs"]
mod nyxid_protocol_cases;
#[path = "nyxid_requestable.rs"]
mod nyxid_requestable_cases;
#[path = "nyxid_requirements.rs"]
mod nyxid_requirements_cases;
#[path = "pending_home_readiness.rs"]
mod pending_home_readiness;
#[path = "policy_tests.rs"]
mod policy_cases;
#[path = "service_connection_service_tests.rs"]
mod service_connection_cases;
#[path = "visitor_quota.rs"]
mod visitor_quota;
#[path = "trigger_service_tests.rs"]
mod trigger_service_cases;

#[test]
fn publisher_erasure_evidence_requires_the_exact_revision() {
    use cma_trigger::trigger_definition_document_rules::{
        publisher_revision_erasure, PublisherRevisionError, PublisherRevisionKey,
        RetainedPublisherRevision,
    };

    let key = || PublisherRevisionKey {
        trigger: "trg_example",
        public: "public_example",
        digest: "revision_one",
    };
    assert_eq!(publisher_revision_erasure(key(), None), Ok(false));
    for (publisher_deleted, erasure_fenced, expected) in [
        (false, false, false),
        (false, true, true),
        (true, false, true),
        (true, true, true),
    ] {
        assert_eq!(
            publisher_revision_erasure(
                key(),
                Some(RetainedPublisherRevision {
                    identity: key(),
                    publisher_deleted,
                    erasure_fenced,
                }),
            ),
            Ok(expected)
        );
    }
    for identity in [
        PublisherRevisionKey {
            trigger: "trg_other",
            ..key()
        },
        PublisherRevisionKey {
            public: "public_other",
            ..key()
        },
        PublisherRevisionKey {
            digest: "revision_other",
            ..key()
        },
    ] {
        assert_eq!(
            publisher_revision_erasure(
                key(),
                Some(RetainedPublisherRevision {
                    identity,
                    publisher_deleted: true,
                    erasure_fenced: true,
                }),
            ),
            Err(PublisherRevisionError::WrongIdentity)
        );
    }
}

#[test]
fn launch_event_page_bounds_preserve_the_limit_and_cursor() {
    use cma_trigger::launch_store_event_log::validate_limit;
    use cma_trigger::launch_store_event_log_rules::{
        event_page_count, require_owned_event_head,
    };
    use layer2_core::trigger_domain::LaunchStoreError;

    assert_eq!(validate_limit(0), Err(LaunchStoreError::InvalidCursor));
    assert_eq!(validate_limit(200), Ok(()));
    assert_eq!(validate_limit(201), Err(LaunchStoreError::InvalidCursor));
    assert_eq!(
        require_owned_event_head(None, LaunchStoreError::NotFound),
        Err(LaunchStoreError::NotFound)
    );
    assert_eq!(
        require_owned_event_head(Some(0), LaunchStoreError::NotFound),
        Ok(0)
    );
    assert_eq!(
        require_owned_event_head(Some(17), LaunchStoreError::NotFound),
        Ok(17)
    );
    assert_eq!(event_page_count(17, 10, 3), Some(3));
    assert_eq!(event_page_count(17, 10, 200), Some(7));
    assert_eq!(event_page_count(17, 17, 3), Some(0));
    assert_eq!(event_page_count(17, 18, 3), None);
}

#[test]
fn launch_event_rows_preserve_identity_and_gap_refusals() {
    use cma_trigger::launch_store_event_log_rules::{check_event_row, EventRowError};

    assert_eq!(check_event_row(8, 2, "lch_one", "lch_one", 10), Ok(()));
    assert_eq!(
        check_event_row(8, 2, "lch_one", "lch_other", 10),
        Err(EventRowError::Noncontiguous)
    );
    assert_eq!(
        check_event_row(8, 2, "lch_one", "lch_one", 11),
        Err(EventRowError::Noncontiguous)
    );
    assert_eq!(
        check_event_row(u64::MAX, 1, "lch_one", "lch_other", 0),
        Err(EventRowError::SequenceOverflow)
    );
}

#[test]
fn launch_event_readback_requires_complete_retained_positions() {
    use cma_trigger::launch_store_event_log_rules::{
        event_history_count_matches, event_history_head_count, event_readback_index,
    };

    assert_eq!(event_history_head_count(usize::MAX as u64), Some(usize::MAX));
    if usize::BITS < u64::BITS {
        assert_eq!(event_history_head_count((usize::MAX as u64).checked_add(1).unwrap()), None);
    }
    assert!(event_history_count_matches(4, 4));
    assert!(!event_history_count_matches(3, 4));
    assert!(!event_history_count_matches(5, 4));
    assert_eq!(event_readback_index(1, 4), Some(0));
    assert_eq!(event_readback_index(4, 4), Some(3));
    assert_eq!(event_readback_index(5, 4), None);
    assert_eq!(event_readback_index(0, 4), None);
    assert_eq!(event_readback_index(1, 0), None);
}

#[test]
fn launch_event_readback_compares_every_projected_field() {
    use cma_trigger::launch_store_event_log_rules::{
        event_readback_matches, EventField, EventReadback,
    };
    use EventField::{Absent, Number, Text};

    let receipt = || EventReadback {
        launch_id: "lch_demo",
        sequence: 7,
        appended_at: "2026-09-05T00:00:00Z",
        kind: 3,
        payload: [Number(1), Number(2), Text("checking"), Absent, Absent],
    };
    assert!(event_readback_matches(receipt(), receipt()));
    assert!(!event_readback_matches(
        EventReadback {
            launch_id: "lch_other",
            ..receipt()
        },
        receipt()
    ));
    assert!(!event_readback_matches(
        EventReadback {
            sequence: 8,
            ..receipt()
        },
        receipt()
    ));
    assert!(!event_readback_matches(
        EventReadback {
            appended_at: "2026-09-05T00:01:00Z",
            ..receipt()
        },
        receipt()
    ));
    assert!(!event_readback_matches(
        EventReadback {
            kind: 4,
            ..receipt()
        },
        receipt()
    ));
    assert!(!event_readback_matches(
        EventReadback {
            payload: [Number(1), Number(2), Text("checking"), Absent, Text("")],
            ..receipt()
        },
        receipt()
    ));
    assert!(!event_readback_matches(
        EventReadback {
            payload: [Number(1), Number(2), Text("finished"), Absent, Absent],
            ..receipt()
        },
        receipt()
    ));
}

#[test]
fn launch_store_documents_preserve_event_identity_and_bson_shape() {
    use cma_trigger::launch_store_documents::{event_document, read_event};
    use layer2_core::ids::LaunchId;
    use layer2_core::trigger_domain::{LaunchEvent, LaunchEventKind, LaunchStoreError};
    use mongodb::bson::Bson;

    let mut event = LaunchEvent {
        launch_id: LaunchId("lch_one".into()),
        seq: 10,
        appended_at: "2026-09-05T00:00:00Z".into(),
        kind: LaunchEventKind::Created,
    };
    let mut document = event_document(&event).unwrap();
    assert_eq!(
        document.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "_id",
            "document_schema_version",
            "launch_id",
            "seq",
            "appended_at",
            "record",
        ]
    );
    assert_eq!(
        document.get_str("_id").unwrap(),
        "lch_one:00000000000000000010"
    );
    assert_eq!(document.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(document.get_str("launch_id").unwrap(), "lch_one");
    assert_eq!(document.get_i64("seq").unwrap(), 10);
    assert_eq!(
        document.get_str("appended_at").unwrap(),
        "2026-09-05T00:00:00Z"
    );
    assert!(matches!(document.get("record"), Some(Bson::Document(_))));
    assert_eq!(read_event(&document), Ok(event.clone()));

    for sequence in [Bson::Int64(9), Bson::Int32(10)] {
        let mut changed_sequence = document.clone();
        changed_sequence.insert("seq", sequence);
        assert_eq!(
            read_event(&changed_sequence),
            Err(LaunchStoreError::Corrupt(
                "Launch event query fields disagree with its record".into()
            ))
        );
    }
    document.insert("launch_id", "lch_other");
    assert_eq!(
        read_event(&document),
        Err(LaunchStoreError::Corrupt(
            "Launch event query fields disagree with its record".into()
        ))
    );
    event.seq = 0;
    assert_eq!(
        event_document(&event),
        Err(LaunchStoreError::Corrupt(
            "Launch event sequence must be positive".into()
        ))
    );
    event.seq = i64::MAX as u64 + 1;
    assert_eq!(
        event_document(&event),
        Err(LaunchStoreError::Corrupt(
            "Launch event sequence exceeds the BSON integer range".into()
        ))
    );
}

#[tokio::test]
async fn ambiguous_launch_reconciliation_preserves_readback_and_wait_failure() {
    use cma_trigger::launch_store_transactions::{no_operation_time, reconcile, still_unknown};
    use layer2_core::trigger_domain::LaunchStoreError;
    use std::future::ready;

    let commit_error = mongodb::error::Error::custom(String::from("commit reply lost"));
    assert_eq!(
        reconcile(commit_error.clone(), ready(Ok(Ok(71)))).await,
        Ok(71)
    );
    assert_eq!(
        reconcile::<u64>(
            commit_error.clone(),
            ready(Ok(Err(LaunchStoreError::LeaseHeld)))
        )
        .await,
        Err(LaunchStoreError::LeaseHeld),
    );
    assert_eq!(
        reconcile::<u64>(
            commit_error.clone(),
            ready(Err("readback timed out".into()))
        )
        .await,
        Err(LaunchStoreError::Unavailable(format!(
            "readback timed out; ambiguous commit: {commit_error}"
        ))),
    );
    assert_eq!(
        no_operation_time("Launch lease claim", commit_error.clone()),
        LaunchStoreError::Unavailable(format!(
            "Launch lease claim remained unknown without an operation time: {commit_error}"
        )),
    );
    assert_eq!(
        still_unknown("Launch commit", "no matching receipt"),
        LaunchStoreError::Unavailable("Launch commit remained unknown: no matching receipt".into()),
    );
}

#[test]
fn due_work_filter_preserves_wakeable_reasons_and_inclusive_times() {
    use cma_trigger::launch_store_due::filter;
    use mongodb::bson::{doc, Bson};

    let now = "2026-09-05T00:00:00Z";
    assert_eq!(
        filter(now),
        doc! {
            "work_step": { "$ne": "none" },
            "work_ready_at": { "$lte": "2026-09-05T00:00:00Z" },
            "$and": [
                {
                    "$or": [
                        { "blocked_reason": Bson::Null },
                        { "blocked_reason.type": { "$in": [
                            "connection_required",
                            "orchestration_paused",
                            "sandbox_paused_reviving",
                        ] } },
                    ],
                },
                {
                    "$or": [
                        { "work_lease_expires_at": Bson::Null },
                        { "work_lease_expires_at": { "$lte": "2026-09-05T00:00:00Z" } },
                    ],
                },
            ],
        },
    );
}

#[test]
fn mongo_index_models_preserve_compound_key_order_and_public_id_filter() {
    use cma_trigger::launch_store_indexes::{event_indexes, handoff_indexes, launch_indexes};
    use cma_trigger::trigger_definition_indexes::{definition_indexes, revision_indexes};
    use mongodb::bson::doc;

    for (models, name, keys) in [
        (
            launch_indexes(),
            "trigger_launches_owner_command",
            ["owner", "public_id", "command_key_hash"].as_slice(),
        ),
        (
            event_indexes(),
            "trigger_launch_events_launch_sequence",
            ["launch_id", "seq"].as_slice(),
        ),
        (
            handoff_indexes(),
            "service_connection_handoffs_owner_intent",
            ["owner", "launch_id", "intent_id"].as_slice(),
        ),
        (
            revision_indexes(),
            "trigger_definition_revisions_trigger_revision",
            ["trigger_id", "revision"].as_slice(),
        ),
    ] {
        let model = models
            .into_iter()
            .find(|model| model.options.as_ref().unwrap().name.as_deref() == Some(name))
            .unwrap();
        assert_eq!(
            model.keys.keys().map(String::as_str).collect::<Vec<_>>(),
            keys
        );
        for key in keys {
            assert_eq!(model.keys.get_i32(key).unwrap(), 1);
        }
        assert_eq!(model.options.unwrap().unique, Some(true));
    }

    let public_id = definition_indexes()
        .into_iter()
        .find(|model| {
            model.options.as_ref().unwrap().name.as_deref() == Some("trigger_definitions_public_id")
        })
        .unwrap();
    assert_eq!(public_id.keys, doc! { "public_id": 1_i32 });
    let options = public_id.options.unwrap();
    assert_eq!(options.unique, Some(true));
    assert_eq!(
        options.partial_filter_expression,
        Some(doc! { "public_id": { "$type": "string" } }),
    );
}

#[test]
fn explicit_choices_require_ask() {
    assert!(choice_allowed(RepeatPolicy::Ask, RepeatRequest::Resume));
    assert!(choice_allowed(RepeatPolicy::Ask, RepeatRequest::New));
    assert!(choice_allowed(
        RepeatPolicy::AlwaysNew,
        RepeatRequest::Unspecified
    ));
    assert!(!choice_allowed(
        RepeatPolicy::AlwaysNew,
        RepeatRequest::Resume
    ));
    assert!(!choice_allowed(
        RepeatPolicy::ResumeExisting,
        RepeatRequest::New
    ));
}

#[test]
fn repeat_policy_matrix() {
    use RepeatDecision::*;
    let cases = [
        (
            RepeatPolicy::Ask,
            RepeatRequest::Unspecified,
            [ResolveNew, RequireChoice],
        ),
        (RepeatPolicy::Ask, RepeatRequest::Resume, [Refuse, Reuse]),
        (
            RepeatPolicy::Ask,
            RepeatRequest::New,
            [ResolveNew, ResolveNew],
        ),
        (
            RepeatPolicy::ResumeExisting,
            RepeatRequest::Unspecified,
            [ResolveNew, Reuse],
        ),
        (
            RepeatPolicy::ResumeExisting,
            RepeatRequest::Resume,
            [Refuse, Refuse],
        ),
        (
            RepeatPolicy::ResumeExisting,
            RepeatRequest::New,
            [Refuse, Refuse],
        ),
        (
            RepeatPolicy::AlwaysNew,
            RepeatRequest::Unspecified,
            [ResolveNew, ResolveNew],
        ),
        (
            RepeatPolicy::AlwaysNew,
            RepeatRequest::Resume,
            [Refuse, Refuse],
        ),
        (
            RepeatPolicy::AlwaysNew,
            RepeatRequest::New,
            [Refuse, Refuse],
        ),
    ];
    for (policy, request, expected) in cases {
        assert_eq!(repeat_decision(policy, request, false), expected[0]);
        assert_eq!(repeat_decision(policy, request, true), expected[1]);
    }
}

#[test]
fn explicit_landing_consent() {
    assert!(!record_landing_consent(false, false));
    assert!(!record_landing_consent(false, true));
    assert!(record_landing_consent(true, false));
    assert!(!record_landing_consent(true, true));
}

#[test]
fn repeated_consent_refusal_order() {
    use StartConsent::*;
    for publisher_review in [false, true] {
        for acknowledgements in [false, true] {
            assert_eq!(
                start_consent(false, publisher_review, acknowledgements),
                RequireReview
            );
        }
    }
    assert_eq!(
        start_consent(true, true, true),
        RefuseMissingPublisherReview
    );
    assert_eq!(
        start_consent(true, true, false),
        RefuseMissingPublisherReview
    );
    assert_eq!(start_consent(true, false, true), RefuseReplacement);
    assert_eq!(start_consent(true, false, false), UseRecorded);
}

#[test]
fn settled_effect_failure_order() {
    use FailureDisposition::*;
    use WorkerEffectState::{Applied, Executing};
    use WorkerLaunchState::{MessagePending, Ready};
    for retryable in [false, true] {
        for effect in [None, Some(Executing), Some(Applied)] {
            assert_eq!(failure_disposition(Ready, retryable, effect), DeferReady);
        }
    }
    assert_eq!(failure_disposition(MessagePending, true, Some(Applied)), DeferApplied);
    assert_eq!(failure_disposition(MessagePending, true, Some(Executing)), Retry);
    assert_eq!(failure_disposition(MessagePending, true, None), Retry);
    assert_eq!(failure_disposition(MessagePending, false, Some(Applied)), Fail);
    assert_eq!(failure_disposition(MessagePending, false, None), Fail);
}

#[test]
fn bounded_exponential_delay() {
    assert_eq!(retry_delay_seconds(5, 0, 900), 5);
    assert_eq!(retry_delay_seconds(5, 1, 900), 10);
    assert_eq!(retry_delay_seconds(5, 7, 900), 640);
    assert_eq!(retry_delay_seconds(5, 8, 900), 900);
    assert_eq!(retry_delay_seconds(1, 30, u64::MAX), 1_073_741_824);
    assert_eq!(retry_delay_seconds(1, 31, u64::MAX), 1_073_741_824);
    assert_eq!(retry_delay_seconds(u64::MAX, 30, 900), 900);
    assert_eq!(retry_delay_seconds(u64::MAX, 30, u64::MAX), u64::MAX);
    assert_eq!(retry_delay_seconds(0, u32::MAX, 900), 0);
    assert_eq!(retry_delay_seconds(5, 8, 0), 0);
}

#[test]
fn frozen_requirement_order() {
    assert!(matching_requirement_ids(&[], &[]));
    assert!(matching_requirement_ids(&["a", "b"], &["a", "b"]));
    assert!(!matching_requirement_ids(&["a", "b"], &["b", "a"]));
    assert!(!matching_requirement_ids(&["a"], &["a", "a"]));
    assert!(!matching_requirement_ids(&["a", "b"], &["a", "a"]));
}

#[test]
fn recorded_agent_effect_precedence() {
    use ResolveAgentAction::*;

    for resolution in [
        AgentResolution::Pending,
        AgentResolution::Reused("agt_here"),
        AgentResolution::Created,
    ] {
        assert_eq!(
            resolve_agent_action(Some(WorkerEffectKind::CreateAgent), resolution),
            Create
        );
        for kind in [
            WorkerEffectKind::CreateSandbox,
            WorkerEffectKind::ReviveSandbox,
            WorkerEffectKind::RepairSandboxServiceGrant,
            WorkerEffectKind::CreateWorkspace,
        ] {
            assert_eq!(resolve_agent_action(Some(kind), resolution), Refuse);
        }
    }
    assert_eq!(resolve_agent_action(None, AgentResolution::<&str>::Pending), Create);
    assert_eq!(
        resolve_agent_action(None, AgentResolution::Reused("agt_here")),
        ReadReused("agt_here"),
    );
    assert_eq!(resolve_agent_action(None, AgentResolution::<&str>::Created), Refuse);
}

#[test]
fn launch_policy_fields() {
    let value = project_launch_policy(true, false, 42);
    assert_eq!(
        value,
        LaunchPolicy {
            enabled: true,
            orchestration_paused: false,
            visitor_launches_per_day: 42
        }
    );
    let value = project_launch_policy(false, true, u32::MAX);
    assert_eq!(
        value,
        LaunchPolicy {
            enabled: false,
            orchestration_paused: true,
            visitor_launches_per_day: u32::MAX
        }
    );
}

#[test]
fn orchestration_pause_precedence() {
    use BoundaryAction::*;
    for (block, expected) in [
        (LaunchBlock::None, Continue),
        (LaunchBlock::Paused, ResumePaused),
        (LaunchBlock::Connection, RefreshConnection),
        (LaunchBlock::Reviving, ReadReviving),
        (LaunchBlock::Recovery, RefuseRecovery),
    ] {
        assert_eq!(boundary_action(true, block), BlockPaused);
        assert_eq!(boundary_action(false, block), expected);
    }
}

#[test]
fn start_requirements_refusal_order() {
    use StartRequirements::*;
    assert_eq!(start_requirements(true, false, false), RefreshMissing);
    assert_eq!(start_requirements(true, true, false), RefreshMissing);
    assert_eq!(start_requirements(true, false, true), RefreshMissing);
    assert_eq!(start_requirements(true, true, true), RefreshMissing);
    assert_eq!(start_requirements(false, false, false), RefuseCorruptReview);
    assert_eq!(start_requirements(false, false, true), RefuseCorruptReview);
    assert_eq!(start_requirements(false, true, false), RefreshTrustMismatch);
    assert_eq!(start_requirements(false, true, true), Continue);
}

#[test]
fn launch_capability_admission() {
    assert!(!launch_authorized(false, false));
    assert!(launch_authorized(true, false));
    assert!(launch_authorized(false, true));
    assert!(launch_authorized(true, true));
}

#[test]
fn exhausted_visitor_limit() {
    assert!(!visitor_allowance_exhausted(2, 3));
    assert!(visitor_allowance_exhausted(3, 3));
    assert!(visitor_allowance_exhausted(4, 3));
    assert!(visitor_allowance_exhausted(0, 0));
}

#[test]
fn frozen_profiles_include_nested_workspaces() {
    assert!(valid_frozen_profile_digests(true, true, true, true));
    assert!(!valid_frozen_profile_digests(false, true, true, true));
    assert!(!valid_frozen_profile_digests(true, false, true, true));
    assert!(!valid_frozen_profile_digests(true, true, false, true));
    assert!(!valid_frozen_profile_digests(true, true, true, false));
}

#[test]
fn service_handoff_request_bounds() {
    assert!(valid_connection_request(true, 128, true, 256, true, 5));
    assert!(!valid_connection_request(true, 129, true, 256, true, 5));
    assert!(!valid_connection_request(true, 128, true, 257, true, 5));
    assert!(!valid_connection_request(false, 1, true, 256, true, 5));
    assert!(!valid_connection_request(true, 128, false, 1, true, 5));
    assert!(!valid_connection_request(true, 128, true, 256, false, 5));
    assert!(!valid_connection_request(true, 128, true, 256, true, 4));
    assert!(!valid_connection_request(true, 128, true, 256, true, 3));
}

#[test]
fn referrer_origin_bounds() {
    assert!(valid_origin_observation(
        512, true, true, false, false, false, true
    ));
    assert!(!valid_origin_observation(
        513, true, true, false, false, false, true
    ));
    assert!(!valid_origin_observation(
        20, false, true, false, false, false, true
    ));
    assert!(!valid_origin_observation(
        20, true, false, false, false, false, true
    ));
    assert!(!valid_origin_observation(
        20, true, true, true, false, false, true
    ));
    assert!(!valid_origin_observation(
        20, true, true, false, true, false, true
    ));
    assert!(!valid_origin_observation(
        20, true, true, false, false, true, true
    ));
    assert!(!valid_origin_observation(
        20, true, true, false, false, false, false
    ));
}

#[test]
fn trust_digest_hex_bytes() {
    assert!(!valid_trust_digest(&[]));
    assert!(valid_trust_digest(&[b'F'; 64]));
    assert!(valid_trust_digest(
        b"a0f9A0F9a0f9A0F9a0f9A0F9a0f9A0F9a0f9A0F9a0f9A0F9a0f9A0F9a0f9A0F9"
    ));
    assert!(!valid_trust_digest(&[b'f'; 63]));
    assert!(!valid_trust_digest(&[b'a'; 65]));
    assert!(!valid_trust_digest(&[b'g'; 64]));
}

#[test]
fn start_acknowledgement_bounds() {
    assert!(valid_start_observation(true, 0, true));
    assert!(valid_start_observation(true, 32, true));
    assert!(!valid_start_observation(true, 33, true));
    assert!(!valid_start_observation(false, 0, true));
    assert!(!valid_start_observation(true, 1, false));
}

#[test]
fn launch_resource_error_values() {
    let retry = LaunchResourceError::retryable("wait", "try later");
    assert_eq!(retry.code, "wait");
    assert_eq!(retry.safe_detail, "try later");
    assert!(retry.retryable);
    assert_eq!(retry.to_string(), "wait: try later");
    let terminal = LaunchResourceError::terminal("refused", "owner limit");
    assert_eq!(terminal.code, "refused");
    assert_eq!(terminal.safe_detail, "owner limit");
    assert!(!terminal.retryable);
    assert_eq!(terminal.to_string(), "refused: owner limit");
}

#[test]
fn placement_counter_overflow_precedence() {
    assert_eq!(
        add_launch_counts(
            LaunchCounts {
                launches: u64::MAX,
                ready: u64::MAX,
            },
            LaunchCounts {
                launches: 1,
                ready: 2,
            },
        ),
        Err(CountOverflow::Launches)
    );
    assert_eq!(
        add_launch_counts(
            LaunchCounts {
                launches: u64::MAX,
                ready: u64::MAX
            },
            LaunchCounts {
                launches: 1,
                ready: 1
            }
        ),
        Err(CountOverflow::Launches)
    );
    assert_eq!(
        add_launch_counts(
            LaunchCounts {
                launches: 0,
                ready: u64::MAX
            },
            LaunchCounts {
                launches: 0,
                ready: 1
            }
        ),
        Err(CountOverflow::ReadyAgents)
    );
    assert_eq!(
        add_launch_counts(
            LaunchCounts {
                launches: 10,
                ready: 3
            },
            LaunchCounts {
                launches: 2,
                ready: 1
            }
        ),
        Ok(LaunchCounts {
            launches: 12,
            ready: 4
        })
    );
    assert_eq!(
        add_launch_counts(
            LaunchCounts {
                launches: u64::MAX - 1,
                ready: u64::MAX - 1
            },
            LaunchCounts {
                launches: 1,
                ready: 1
            }
        ),
        Ok(LaunchCounts {
            launches: u64::MAX,
            ready: u64::MAX
        })
    );
}

#[test]
fn applied_child_effect_is_not_rechecked() {
    assert!(needs_checkpoint_observation(true, false));
    assert!(!needs_checkpoint_observation(true, true));
    assert!(!needs_checkpoint_observation(false, true));
    assert!(!needs_checkpoint_observation(false, false));
}

#[test]
fn pending_workspace_discovery() {
    assert!(should_discover_workspace(true, false, true, true));
    assert!(should_discover_workspace(true, true, false, false));
    assert!(!should_discover_workspace(true, false, true, false));
    assert!(!should_discover_workspace(true, false, false, true));
    assert!(!should_discover_workspace(false, true, true, true));
}

#[test]
fn publisher_erasure_recheck_authority() {
    for code in [
        "sandbox_launch_rejected",
        "workspace_launch_rejected",
        "agent_launch_rejected",
    ] {
        assert!(should_recheck_publisher(code, false));
        assert!(!should_recheck_publisher(code, true));
    }
    assert!(!should_recheck_publisher(
        "launch_dependency_unavailable",
        false
    ));
}

#[test]
fn resource_and_origin_identifier_bounds() {
    assert!(valid_resource_observation(true, 256, 4, false));
    assert!(!valid_resource_observation(true, 4, 4, false));
    assert!(!valid_resource_observation(true, 257, 4, false));
    assert!(!valid_resource_observation(false, 5, 4, false));
    assert!(!valid_resource_observation(true, 5, 4, true));
    assert!(valid_origin_id_observation(true, 128, false));
    assert!(!valid_origin_id_observation(true, 129, false));
    assert!(!valid_origin_id_observation(false, 1, false));
    assert!(!valid_origin_id_observation(true, 1, true));
}

#[test]
fn admission_key_candidates() {
    assert_eq!(
        admission_candidate_choice(None, None),
        AdmissionChoice::Missing
    );
    assert_eq!(
        admission_candidate_choice(Some("agt_first"), None),
        AdmissionChoice::First
    );
    assert_eq!(
        admission_candidate_choice(None, Some("agt_second")),
        AdmissionChoice::Second
    );
    assert_eq!(
        admission_candidate_choice(Some("agt_same"), Some("agt_same")),
        AdmissionChoice::Second
    );
    assert_eq!(
        admission_candidate_choice(Some("agt_first"), Some("agt_second")),
        AdmissionChoice::RefuseDifferent
    );
}

#[test]
fn discovery_page_refusal_precedence() {
    assert_eq!(
        discovery_page(101, 100, false, true, false),
        DiscoveryPage::RefuseBound
    );
    assert_eq!(
        discovery_page(100, 100, false, true, false),
        DiscoveryPage::RefuseOrder
    );
    assert_eq!(
        discovery_page(100, 100, true, true, false),
        DiscoveryPage::RefuseCursor
    );
    assert_eq!(
        discovery_page(100, 100, true, true, true),
        DiscoveryPage::Accept
    );
    assert_eq!(
        discovery_page(0, 100, true, false, false),
        DiscoveryPage::Accept
    );
}

#[test]
fn discovery_newest_rank() {
    assert!(replace_discovery_candidate(None, 0, false));
    assert!(replace_discovery_candidate(Some(12), 12, true));
    assert!(replace_discovery_candidate(Some(12), 13, false));
    assert!(!replace_discovery_candidate(Some(12), 12, false));
    assert!(!replace_discovery_candidate(Some(12), 11, true));
}

#[test]
fn admission_receipt_requires_exact_keys() {
    let valid = [b'a'; 64];
    assert!(valid_admission_receipt(true, true, true, &valid));
    assert!(!valid_admission_receipt(false, true, true, &valid));
    assert!(!valid_admission_receipt(true, false, true, &valid));
    assert!(!valid_admission_receipt(true, true, false, &valid));
    assert!(!valid_admission_receipt(true, true, true, &[b'0'; 63]));
    assert!(!valid_admission_receipt(true, true, true, &[b'A'; 64]));
}

#[test]
fn admission_lineage_requires_its_authority_path() {
    assert!(!valid_admission_lineage(
        true,
        true,
        true,
        Some(false),
        true,
        true
    ));
    assert!(valid_admission_lineage(
        true,
        true,
        true,
        Some(true),
        false,
        false
    ));
    assert!(valid_admission_lineage(true, true, true, None, true, true));
    assert!(!valid_admission_lineage(
        true, true, true, None, false, true
    ));
    assert!(!valid_admission_lineage(
        true, true, true, None, true, false
    ));
    assert!(!valid_admission_lineage(
        false,
        true,
        true,
        Some(true),
        true,
        true
    ));
    assert!(!valid_admission_lineage(
        true,
        false,
        true,
        Some(true),
        true,
        true
    ));
    assert!(!valid_admission_lineage(
        true,
        true,
        false,
        Some(true),
        true,
        true
    ));
}

#[test]
fn handoff_expiry_and_revision_boundaries() {
    assert!(!locally_expired_handoff(9, 10));
    assert!(locally_expired_handoff(10, 10));
    assert!(locally_expired_handoff(11, 10));
    assert_eq!(handoff_update(false, false, u64::MAX), HandoffUpdate::Keep);
    assert_eq!(handoff_update(true, true, u64::MAX), HandoffUpdate::Keep);
    assert_eq!(
        handoff_update(true, false, u64::MAX),
        HandoffUpdate::Overflow
    );
    assert_eq!(
        handoff_update(true, false, u64::MAX - 1),
        HandoffUpdate::Save { revision: u64::MAX }
    );
}

#[test]
fn handoff_replay_service_identity() {
    assert!(same_handoff_service("github", "github"));
    assert!(!same_handoff_service("registry", "github"));
    assert!(!same_handoff_service("github", "GitHub"));
}

#[test]
fn launch_driver_failure_codes_details_and_retry_classes() {
    let cases = [
        (
            DriverFailureKind::DependencyUnavailable,
            "launch_dependency_unavailable",
            "A launch dependency is temporarily unavailable",
            true,
        ),
        (
            DriverFailureKind::ResourceCorrupt,
            "launch_resource_invalid",
            "Stored launch resource data is not usable",
            false,
        ),
        (
            DriverFailureKind::SandboxNotReady,
            "launch_sandbox_not_ready",
            "The Sandbox is not ready for launch creation",
            true,
        ),
        (
            DriverFailureKind::MissingFrozenProfile,
            "frozen_profile_missing",
            "A profile revision required by this launch is unavailable",
            false,
        ),
        (
            DriverFailureKind::ConnectionRefused,
            "service_connection_refused",
            "Service connection status could not be verified",
            false,
        ),
        (
            DriverFailureKind::CredentialSetupRequired,
            "sandbox_credential_setup_required",
            "Sign in to CMA with this same account before starting a new Launch",
            false,
        ),
        (
            DriverFailureKind::GlobalSandboxCapacity,
            "sandbox_capacity_unavailable",
            "Sandbox capacity is temporarily unavailable; the original Launch will retry",
            true,
        ),
        (
            DriverFailureKind::SandboxChanged,
            "sandbox_state_changed",
            "Sandbox state changed while launch work was running",
            true,
        ),
        (
            DriverFailureKind::SandboxLimit,
            "sandbox_limit_reached",
            "Sandbox capacity is unavailable for this launch",
            false,
        ),
        (
            DriverFailureKind::SandboxRejected,
            "sandbox_launch_rejected",
            "Sandbox creation or recovery was rejected",
            false,
        ),
        (
            DriverFailureKind::WorkspaceLimit,
            "workspace_limit_reached",
            "Workspace capacity is unavailable for this launch",
            false,
        ),
        (
            DriverFailureKind::WorkspaceRejected,
            "workspace_launch_rejected",
            "Workspace creation was rejected",
            false,
        ),
        (
            DriverFailureKind::AgentLimit,
            "agent_limit_reached",
            "Agent capacity is unavailable for this launch",
            false,
        ),
        (
            DriverFailureKind::AgentRejected,
            "agent_launch_rejected",
            "Agent creation was rejected",
            false,
        ),
    ];
    for (kind, code, detail, retryable) in cases {
        let failure = driver_failure(kind);
        assert_eq!(
            (failure.code, failure.safe_detail, failure.retryable),
            (code, detail, retryable)
        );
    }
}

#[test]
fn exact_replayed_command_identity() {
    assert!(same_command_fingerprint("0123", "0123"));
    assert!(!same_command_fingerprint("0123", "0124"));
    assert!(!same_command_fingerprint("0123", "012"));
    assert!(!same_command_fingerprint("abcd", "ABCD"));
}

#[test]
fn failed_admission_replay_precedence() {
    assert_eq!(reconcile_failed_admission("original", Ok(Some(42))), Ok(42));
    assert_eq!(
        reconcile_failed_admission("original", Ok::<Option<u64>, _>(None)),
        Err("original")
    );
    assert_eq!(
        reconcile_failed_admission("original", Err::<Option<u64>, _>("lookup")),
        Err("lookup")
    );
}

#[test]
fn prepared_agent_refusal_precedence() {
    use PreparedAgentAction::*;
    assert_eq!(
        prepared_agent_action(false, true, true, true),
        RefuseLineage
    );
    assert_eq!(
        prepared_agent_action(false, false, false, false),
        RefuseLineage
    );
    assert_eq!(prepared_agent_action(true, false, true, true), Skip);
    assert_eq!(prepared_agent_action(true, true, false, true), Skip);
    assert_eq!(prepared_agent_action(true, true, true, false), Skip);
    assert_eq!(
        prepared_agent_action(true, true, true, true),
        ValidateConversation
    );
}

#[test]
fn agent_source_authority_precedence() {
    use AgentSourceAuthority::*;
    assert_eq!(agent_source_authority(false, "alice", "alice"), Forbidden);
    assert_eq!(agent_source_authority(false, "alice", "bob"), Forbidden);
    assert_eq!(agent_source_authority(true, "alice", "bob"), NotFound);
    assert_eq!(agent_source_authority(true, "alice", "alice"), Read);
}

#[test]
fn agent_source_binding_is_exact() {
    let expected = || SourceLaunchIdentity {
        launch_id: "lch_x",
        owner: "alice",
        trigger_id: "trg_x",
    };
    assert!(agent_source_binding(expected(), expected(), None, "agt_x"));
    assert!(agent_source_binding(
        expected(),
        expected(),
        Some("agt_x"),
        "agt_x"
    ));
    assert!(!agent_source_binding(
        expected(),
        expected(),
        Some("agt_y"),
        "agt_x"
    ));
    assert!(!agent_source_binding(
        expected(),
        SourceLaunchIdentity {
            launch_id: "lch_y",
            ..expected()
        },
        None,
        "agt_x"
    ));
    assert!(!agent_source_binding(
        expected(),
        SourceLaunchIdentity {
            owner: "bob",
            ..expected()
        },
        Some("agt_x"),
        "agt_x"
    ));
    assert!(!agent_source_binding(
        expected(),
        SourceLaunchIdentity {
            trigger_id: "trg_y",
            ..expected()
        },
        Some("agt_x"),
        "agt_x"
    ));
}

#[test]
fn launch_hash_namespaces_and_delimiter() {
    let command = launch_hash_parts(LaunchHashDomain::CommandKey, b"key");
    assert_eq!(
        command,
        [
            b"cma.trigger-launch.command-key.v1".as_slice(),
            &[0],
            b"key"
        ]
    );
    let request = launch_hash_parts(LaunchHashDomain::RequestFingerprint, b"{}");
    assert_eq!(
        request,
        [
            b"cma.trigger-launch.request-fingerprint.v1".as_slice(),
            &[0],
            b"{}"
        ]
    );
    let empty = launch_hash_parts(LaunchHashDomain::CommandKey, b"");
    assert_eq!(
        empty,
        [b"cma.trigger-launch.command-key.v1".as_slice(), &[0], b""]
    );
}

#[test]
fn publisher_permission_preserves_refusal() {
    assert_eq!(publisher_permission(false, "forbidden"), Err("forbidden"));
    assert_eq!(publisher_permission(true, "forbidden"), Ok(()));
}

#[test]
fn publisher_standing_preserves_exact_refusal() {
    assert_eq!(
        publisher_standing(Err::<bool, _>("provider detail")),
        Err("publisher standing is unavailable")
    );
    assert_eq!(
        publisher_standing(Ok::<bool, ()>(true)),
        Err("publisher is unavailable")
    );
    assert_eq!(publisher_standing(Ok::<bool, ()>(false)), Ok(()));
}

#[test]
fn handoff_requires_exact_unmet_service() {
    assert!(!has_unmet_requirement("github", &[]));
    assert!(!has_unmet_requirement(
        "github",
        &[("github", false), ("gitlab", true)]
    ));
    assert!(has_unmet_requirement(
        "gitlab",
        &[("github", false), ("gitlab", true)]
    ));
    assert!(!has_unmet_requirement("GitHub", &[("github", true)]));
    assert!(has_unmet_requirement(
        "github",
        &[("github", false), ("github", true)]
    ));
}

#[test]
fn publisher_recheck_preserves_evidence_and_refusals() {
    assert_eq!(
        publisher_retired_refusal(),
        LaunchResourceError {
            code: "trigger_retired",
            safe_detail:
                "The Trigger publisher is unavailable; choose another Trigger to start a new Launch",
            retryable: false
        }
    );
    let original = LaunchResourceError::terminal("original", "original refusal");
    let transient = LaunchResourceError::retryable("temporary", "retry observation");
    let terminal = LaunchResourceError::terminal("unknown", "not usable");
    assert_eq!(
        publisher_recheck_observation(Some(original.clone()), Ok(true)),
        Ok(LaunchResourceError {
            code: "trigger_retired",
            safe_detail:
                "The Trigger publisher is unavailable; choose another Trigger to start a new Launch",
            retryable: false
        })
    );
    assert_eq!(
        publisher_recheck_observation(Some(original.clone()), Ok(false)),
        Ok(original.clone())
    );
    assert_eq!(
        publisher_recheck_observation(None, Ok(false)),
        Err("frozen Trigger revision is unexpectedly missing")
    );
    assert_eq!(
        publisher_recheck_observation(Some(original), Err(transient.clone())),
        Ok(transient)
    );
    assert_eq!(
        publisher_recheck_observation(None, Err(terminal)),
        Err("publisher erasure evidence is not usable")
    );
}

#[test]
fn launch_hierarchy_is_exact() {
    let expected = || LaunchResourceIdentity {
        owner: "alice",
        sandbox: Some("sbx_x"),
        workspace: Some("wks_x"),
        agent: Some("agt_x"),
    };
    assert!(launch_resource_identity_matches(expected(), expected()));
    for wrong in [
        LaunchResourceIdentity {
            owner: "bob",
            ..expected()
        },
        LaunchResourceIdentity {
            sandbox: Some("sbx_y"),
            ..expected()
        },
        LaunchResourceIdentity {
            workspace: None,
            ..expected()
        },
        LaunchResourceIdentity {
            agent: Some("agt_y"),
            ..expected()
        },
    ] {
        assert!(!launch_resource_identity_matches(expected(), wrong));
    }
    assert!(!launch_resource_identity_matches(
        LaunchResourceIdentity {
            agent: None,
            ..expected()
        },
        expected()
    ));
}

#[test]
fn nested_workspace_requires_the_exact_profile_revision() {
    assert!(worker_profile_reference_matches(
        ("wkp_frozen", 4),
        ("wkp_frozen", 4)
    ));
    assert!(!worker_profile_reference_matches(
        ("wkp_frozen", 4),
        ("wkp_frozen", 5)
    ));
    assert!(!worker_profile_reference_matches(
        ("wkp_frozen", 4),
        ("wkp_foreign", 4)
    ));
}

#[test]
fn worker_provider_failures_keep_retryability_and_code() {
    for (failure, code, retryable) in [
        (
            worker_sandbox_failure(SandboxDriverFailure::CredentialSetupRequired),
            "sandbox_credential_setup_required",
            false,
        ),
        (
            worker_sandbox_failure(SandboxDriverFailure::GlobalCapacity),
            "sandbox_capacity_unavailable",
            true,
        ),
        (
            worker_workspace_failure(WorkspaceDriverFailure::Limit),
            "workspace_limit_reached",
            false,
        ),
        (
            worker_workspace_failure(WorkspaceDriverFailure::SandboxNotReady),
            "launch_sandbox_not_ready",
            true,
        ),
        (
            worker_agent_service_failure(AgentDriverFailure::ControlConflict),
            "launch_dependency_unavailable",
            true,
        ),
        (
            worker_agent_service_failure(AgentDriverFailure::Limit),
            "agent_limit_reached",
            false,
        ),
    ] {
        assert_eq!(failure.code, code);
        assert_eq!(failure.retryable, retryable);
    }
}

#[test]
fn connection_lookup_preserves_retry_and_terminal_refusals() {
    let refused = LaunchResourceError::terminal(
        "service_connection_refused",
        "Service connection status could not be verified",
    );
    assert_eq!(
        worker_connection_failure(ConnectionLookupFailure::NotFound),
        refused
    );
    assert_eq!(
        worker_connection_failure(ConnectionLookupFailure::Refused),
        refused
    );
    assert_eq!(
        worker_connection_failure(ConnectionLookupFailure::Unavailable),
        LaunchResourceError::retryable(
            "launch_dependency_unavailable",
            "A launch dependency is temporarily unavailable",
        )
    );
    assert_eq!(
        worker_connection_failure(ConnectionLookupFailure::Malformed),
        LaunchResourceError::terminal(
            "launch_resource_invalid",
            "Stored launch resource data is not usable",
        )
    );
}

#[test]
fn retained_resolution_corruption_is_terminal() {
    assert_eq!(
        worker_resolution_failure(ResolutionFailure::Corrupt),
        LaunchResourceError::terminal(
            "launch_resource_invalid",
            "Stored launch resource data is not usable",
        )
    );
    assert_eq!(
        worker_resolution_failure(ResolutionFailure::Unavailable),
        LaunchResourceError::retryable(
            "launch_dependency_unavailable",
            "A launch dependency is temporarily unavailable",
        )
    );
}

#[test]
fn nested_workspace_requires_computed_digest() {
    assert!(!worker_profile_digest_matches("saved-digest", None));
    assert!(!worker_profile_digest_matches(
        "saved-digest",
        Some("different-digest")
    ));
    assert!(worker_profile_digest_matches(
        "saved-digest",
        Some("saved-digest")
    ));
}

#[test]
fn frozen_resource_pin_includes_content_and_revision() {
    let expected = || LaunchProfilePin {
        id: "agp_x",
        revision: 3,
        digest: "digest",
    };
    assert!(frozen_resource_pin_matches(expected(), expected(), true));
    assert!(!frozen_resource_pin_matches(expected(), expected(), false));
    assert!(!frozen_resource_pin_matches(
        expected(),
        LaunchProfilePin {
            id: "agp_y",
            ..expected()
        },
        true
    ));
    assert!(!frozen_resource_pin_matches(
        expected(),
        LaunchProfilePin {
            revision: 4,
            ..expected()
        },
        true
    ));
    assert!(!frozen_resource_pin_matches(
        expected(),
        LaunchProfilePin {
            digest: "different",
            ..expected()
        },
        true
    ));
}

#[test]
fn fence_requires_the_exact_lease_holder() {
    assert_eq!(worker_fence("worker-a", None), None);
    assert_eq!(worker_fence("worker-a", Some(("worker-b", 42))), None);
    assert_eq!(worker_fence("worker-a", Some(("WORKER-A", 42))), None);
    assert_eq!(worker_fence("worker-a", Some(("worker-a", 42))), Some(42));
    assert_eq!(
        worker_fence("worker-a", Some(("worker-a", u64::MAX))),
        Some(u64::MAX)
    );
}

#[test]
fn command_key_validation_precedence() {
    use CreateRequestValidation::*;
    assert_eq!(
        create_request_validation(false, Some("broken-origin")),
        RefuseKey
    );
    assert_eq!(create_request_validation(false, None), RefuseKey);
    assert_eq!(
        create_request_validation(true, Some("https://example.test")),
        ValidateOrigin("https://example.test")
    );
    assert_eq!(create_request_validation(true, None), Accept);
}

#[test]
fn guild_grant_requires_the_exact_workspace_active_share_and_grant() {
    use GuildGrantReadiness::*;
    assert_eq!(
        guild_grant_readiness("gws_other", "gws_home", false, Some(7)),
        WorkspaceMismatch(Some(7))
    );
    assert_eq!(
        guild_grant_readiness("gws_home", "gws_home", false, None::<u64>),
        ShareInactive(None)
    );
    assert_eq!(
        guild_grant_readiness("gws_home", "gws_home", true, None::<u64>),
        GrantMissing
    );
    assert_eq!(
        guild_grant_readiness("gws_home", "gws_home", true, Some(42)),
        CheckGrant(42)
    );
}

#[test]
fn guild_share_change_prioritizes_terminal_state_then_version() {
    use GuildShareChange::*;
    assert_eq!(guild_share_change(true, 4, 3), Closed);
    assert_eq!(guild_share_change(false, 4, 3), VersionConflict);
    assert_eq!(guild_share_change(false, 4, 4), Proceed);
}

#[test]
fn guild_share_requires_the_present_agent_of_its_exact_owner() {
    assert!(!guild_agent_owned("owner-a", "owner-b", true));
    assert!(!guild_agent_owned("owner-a", "owner-a", false));
    assert!(guild_agent_owned("owner-a", "owner-a", true));
}

#[test]
fn guild_policy_preserves_both_limits_and_refusals() {
    use GuildPolicyRefusal::*;
    assert_eq!(guild_policy_limits(false, Some(5), Some(20)), Err(Disabled));
    assert_eq!(
        guild_policy_limits(true, Some(5), None),
        Err(LimitsUnconfigured)
    );
    assert_eq!(guild_policy_limits(true, Some(5), Some(20)), Ok((5, 20)));
}

#[test]
fn guild_cooldown_doubles_then_caps() {
    assert_eq!(
        [0, 1, 2, 3, 4, u32::MAX].map(cma_trigger::guild_shares::work::cool_seconds),
        [300, 600, 1200, 2400, 3600, 3600]
    );
}

#[test]
fn guild_stop_origin_never_moves_to_the_later_reason() {
    assert_eq!(guild_stop_origin(Some(900), Some(200)), Some(200));
    assert_eq!(guild_stop_origin(Some(200), Some(900)), Some(200));
    assert_eq!(guild_stop_origin(None, Some(22)), Some(22));
    assert_eq!(guild_stop_origin(Some(22), None), Some(22));
    assert_eq!(guild_stop_origin(None, None), None);
}

#[test]
fn guild_question_requires_a_live_held_turn() {
    assert!(guild_question_hold(true, false, 1));
    assert!(!guild_question_hold(false, false, 1));
    assert!(!guild_question_hold(true, true, 1));
    assert!(!guild_question_hold(true, false, 0));
}

#[test]
fn guild_question_turn_binds_every_identity() {
    let expected = || GuildQuestionTarget {
        owner: "owner-a",
        agent: "agent-a",
        share: "share-a",
        run: "run-a",
        turn: 7,
    };
    let observed = || GuildQuestionObservation {
        owner: "owner-a",
        agent: "agent-a",
        share: "share-a",
        run: "run-a",
        turn: Some(7),
        started: true,
        stopped: false,
    };
    assert!(guild_question_scope(expected(), observed()));
    assert!(!guild_question_scope(
        expected(),
        GuildQuestionObservation {
            owner: "owner-b",
            ..observed()
        }
    ));
    assert!(!guild_question_scope(
        expected(),
        GuildQuestionObservation {
            agent: "agent-b",
            ..observed()
        }
    ));
    assert!(!guild_question_scope(
        expected(),
        GuildQuestionObservation {
            share: "share-b",
            ..observed()
        }
    ));
    assert!(!guild_question_scope(
        expected(),
        GuildQuestionObservation {
            run: "run-b",
            ..observed()
        }
    ));
    assert!(!guild_question_scope(
        expected(),
        GuildQuestionObservation {
            turn: None,
            ..observed()
        }
    ));
    assert!(!guild_question_scope(
        expected(),
        GuildQuestionObservation {
            turn: Some(8),
            ..observed()
        }
    ));
    assert!(!guild_question_scope(
        expected(),
        GuildQuestionObservation {
            started: false,
            ..observed()
        }
    ));
    assert!(!guild_question_scope(
        expected(),
        GuildQuestionObservation {
            stopped: true,
            ..observed()
        }
    ));
}

#[test]
fn guild_question_grant_rechecks_owner_agent_workspace_and_handover() {
    assert!(guild_question_grant(
        true, false, "a", "a", "o", "o", "w", "w"
    ));
    assert!(!guild_question_grant(
        false, false, "a", "a", "o", "o", "w", "w"
    ));
    assert!(!guild_question_grant(
        true, true, "a", "a", "o", "o", "w", "w"
    ));
    assert!(!guild_question_grant(
        true, false, "a", "b", "o", "o", "w", "w"
    ));
    assert!(!guild_question_grant(
        true, false, "a", "a", "o", "p", "w", "w"
    ));
    assert!(!guild_question_grant(
        true, false, "a", "a", "o", "o", "w", "x"
    ));
}

#[test]
fn guild_question_text_uses_byte_length_and_rejects_nul() {
    assert!(!guild_question_text_valid(b""));
    assert!(guild_question_text_valid(b"x"));
    assert!(guild_question_text_valid(&[b'x'; 4096]));
    assert!(!guild_question_text_valid(&[b'x'; 4097]));
    assert!(!guild_question_text_valid(b"one\0two"));
}

#[test]
fn guild_stop_is_bound_to_the_started_turn_and_grant() {
    assert!(guild_stop_target(
        "grant-1",
        Some("grant-1"),
        true,
        Some(11),
        Some(11)
    ));
    assert!(!guild_stop_target(
        "grant-1",
        Some("grant-2"),
        true,
        Some(11),
        Some(11)
    ));
    assert!(!guild_stop_target(
        "grant-1",
        None,
        true,
        Some(11),
        Some(11)
    ));
    assert!(!guild_stop_target(
        "grant-1",
        Some("grant-1"),
        false,
        Some(11),
        Some(11)
    ));
    assert!(!guild_stop_target(
        "grant-1",
        Some("grant-1"),
        true,
        Some(11),
        Some(12)
    ));
    assert!(!guild_stop_target(
        "grant-1",
        Some("grant-1"),
        true,
        None,
        None
    ));
}

#[test]
fn guild_stop_requires_a_recorded_reason_and_checks_whether_the_turn_started() {
    assert!(!guild_gate_stop(None, true));
    assert!(!guild_gate_stop(None, false));
    assert!(!guild_gate_stop(Some(false), false));
    assert!(guild_gate_stop(Some(false), true));
    assert!(guild_gate_stop(Some(true), false));
}

#[test]
fn guild_work_renewal_requires_live_confirmation() {
    assert!(guild_renewal(true, true));
    assert!(!guild_renewal(true, false));
    assert!(!guild_renewal(false, true));
    assert!(!guild_renewal(false, false));
}

#[test]
fn guild_work_retry_keeps_one_last_attempt_before_renewal() {
    assert_eq!(guild_retry_window(300, 100, true), 85);
    assert_eq!(guild_retry_window(300, 15, true), 15);
    assert_eq!(guild_retry_window(300, 1, true), 1);
    assert_eq!(guild_retry_window(0, 15, true), 1);
    assert_eq!(guild_retry_window(5, 100, true), 5);
    assert_eq!(guild_retry_window(300, 0, true), 300);
    assert_eq!(guild_retry_window(300, 100, false), 300);
}

#[test]
fn guild_question_replay_returns_only_the_exact_recorded_question() {
    use GuildQuestionReplayError::*;
    assert_eq!(
        guild_question_replay("run-a", "run-b", Some(("first", 19)), "second"),
        Err(Lost)
    );
    assert_eq!(
        guild_question_replay("run-a", "run-a", None::<(&str, u64)>, "digest"),
        Err(Lost)
    );
    assert_eq!(
        guild_question_replay("run-a", "run-a", Some(("first", 27)), "second"),
        Err(Conflict)
    );
    assert_eq!(
        guild_question_replay("run-a", "run-a", Some(("digest", 31)), "digest"),
        Ok(31)
    );
}

#[test]
fn guild_an_ended_grant_stops_only_when_it_was_not_exhausted() {
    let end = "2026-12-23T10:00:00Z";
    assert_eq!(guild_ended_stop_at(true, Some((false, end))), Some(end));
    assert_eq!(guild_ended_stop_at(true, Some((true, end))), None);
    assert_eq!(guild_ended_stop_at(false, Some((false, end))), None);
    assert_eq!(guild_ended_stop_at(true, None), None);
}

#[test]
fn guild_stop_retry_windows_double_after_ten_seconds() {
    assert_eq!(guild_stop_window(100, 99), 0);
    assert_eq!(guild_stop_window(100, 109), 0);
    assert_eq!(guild_stop_window(100, 110), 1);
    assert_eq!(guild_stop_window(100, 129), 1);
    assert_eq!(guild_stop_window(100, 130), 2);
    assert_eq!(guild_stop_window(100, 169), 2);
    assert_eq!(guild_stop_window(100, 170), 3);
    assert_eq!(guild_stop_window(0, 30 * 86_400), 17);
    assert_eq!(guild_stop_window(0, u64::MAX), 60);
    for window in 1..=60 {
        let transition = ((1u64 << window) - 1) * 10;
        assert_eq!(guild_stop_window(0, transition - 1), window - 1);
        assert_eq!(guild_stop_window(0, transition), window);
    }
}

#[test]
fn guild_owner_loss_plans_exact_withdrawal_scope_and_time() {
    use GuildOwnerStanding::*;
    let at = "2026-12-23T10:00:00Z";
    assert_eq!(
        guild_owner_standing("owner-a", "grant-1", at, None),
        Unavailable
    );
    assert_eq!(
        guild_owner_standing("owner-a", "grant-1", at, Some((true, false))),
        Stands
    );
    for disabled_since in [false, true] {
        assert_eq!(
            guild_owner_standing("owner-a", "grant-1", at, Some((false, disabled_since))),
            WithdrawOwner {
                owner: "owner-a",
                asked_at: at
            }
        );
    }
    assert_eq!(
        guild_owner_standing("owner-a", "grant-1", at, Some((true, true))),
        WithdrawGrant {
            grant: "grant-1",
            asked_at: at
        }
    );
}

#[test]
fn guild_stop_retries_only_a_lost_request_in_a_new_window() {
    use GuildStopReceipt::*;
    assert!(!guild_retry_stop(InFlight, 1, 2));
    assert!(!guild_retry_stop(Delivered, 1, 2));
    assert!(!guild_retry_stop(Lost, 2, 2));
    assert!(!guild_retry_stop(Lost, 3, 2));
    assert!(guild_retry_stop(Lost, 1, 2));
}

#[test]
fn guild_stop_refusals_have_exact_round_dispositions() {
    use GuildStopFailure::*;
    for failure in [
        LedgerNotAdmissible,
        LedgerNotFound,
        LedgerStaleClaim,
        LedgerIdempotencyConflict,
        AccountDeletionInProgress,
        AccessNotFound,
    ] {
        assert_eq!(guild_stop_refusal(failure), GuildStopDisposition::Settled);
    }
    for failure in [
        LedgerUnavailable,
        LedgerCorrupt,
        OwnerAgentSandboxMissing,
        AccessForbidden,
        AccessRevalidationRequired,
        AccessUnsafeInteractiveShare,
        AccessStore,
        AccessMembership,
        Authority,
    ] {
        assert_eq!(
            guild_stop_refusal(failure),
            GuildStopDisposition::Unavailable
        );
    }
    for failure in [
        LedgerBudget,
        LedgerOwnerBudgetExhausted,
        LedgerAdmissionPaused,
        LedgerSessionCapacityUnavailable,
        LedgerApprovalRequiresExternalCaller,
        LedgerInvalid,
        LedgerConflict,
        LedgerControlBusy,
        LedgerKnownAborted,
        LedgerQueueFull,
        Input,
        ModelMismatch,
    ] {
        assert_eq!(guild_stop_refusal(failure), GuildStopDisposition::Retry);
    }
}

#[test]
fn guild_share_refreshes_only_for_a_newer_grant() {
    assert!(!guild_share_needs_refresh(7, None));
    assert!(!guild_share_needs_refresh(7, Some(6)));
    assert!(!guild_share_needs_refresh(7, Some(7)));
    assert!(guild_share_needs_refresh(7, Some(8)));
    assert!(guild_share_needs_refresh(0, Some(u64::MAX)));
    assert!(!guild_share_needs_refresh(u64::MAX, Some(u64::MAX)));
}

#[test]
fn guild_share_ending_requires_current_loss_of_coverage() {
    assert!(guild_share_moved_on(7, None));
    assert!(!guild_share_moved_on(7, Some((6, false))));
    assert!(!guild_share_moved_on(7, Some((6, true))));
    assert!(guild_share_moved_on(7, Some((7, false))));
    assert!(!guild_share_moved_on(7, Some((7, true))));
    assert!(guild_share_moved_on(7, Some((8, false))));
    assert!(!guild_share_moved_on(7, Some((8, true))));
}

#[test]
fn guild_exhaustion_keeps_the_exact_reached_limit() {
    assert_eq!(guild_exhaustion_limit(u64::MAX, None), None);
    assert_eq!(guild_exhaustion_limit(6, Some(7)), None);
    assert_eq!(guild_exhaustion_limit(7, Some(7)), Some(7));
    assert_eq!(guild_exhaustion_limit(8, Some(7)), Some(7));
    assert_eq!(
        guild_exhaustion_limit(u64::MAX, Some(u32::MAX)),
        Some(u32::MAX)
    );
}

#[test]
fn discovery_requires_live_consistent_lifecycle() {
    use ReusableWorkspaceState as Workspace;
    assert!(!reusable_workspace_lifecycle(
        Workspace::Ready,
        false,
        Some(true),
        true,
        true
    ));
    assert!(reusable_workspace_lifecycle(
        Workspace::Ready,
        false,
        Some(true),
        true,
        false
    ));
    assert!(!reusable_workspace_lifecycle(
        Workspace::Ready,
        false,
        Some(true),
        false,
        false
    ));
    assert!(!reusable_workspace_lifecycle(
        Workspace::Removed,
        false,
        None,
        false,
        false
    ));
    assert!(reusable_workspace_lifecycle(
        Workspace::Preparing,
        false,
        None,
        false,
        false
    ));
    assert!(!reusable_workspace_lifecycle(
        Workspace::Removing,
        false,
        Some(false),
        false,
        false
    ));
    assert!(!reusable_workspace_lifecycle(
        Workspace::Failed,
        false,
        None,
        false,
        false
    ));
    use ReusableAgentState as Agent;
    assert!(!reusable_agent_lifecycle(
        Agent::Ready,
        Some(true),
        false,
        false,
        false,
        true
    ));
    assert!(reusable_agent_lifecycle(
        Agent::Working,
        Some(true),
        false,
        false,
        false,
        false
    ));
    for state in [
        Agent::Stopping,
        Agent::Stopped,
        Agent::Restarting,
        Agent::Deleting,
        Agent::Deleted,
        Agent::Failed,
    ] {
        assert!(!reusable_agent_lifecycle(
            state,
            Some(true),
            false,
            false,
            false,
            false
        ));
    }
    assert!(reusable_agent_lifecycle(
        Agent::Starting,
        None,
        false,
        false,
        false,
        false
    ));
    assert!(!reusable_agent_lifecycle(
        Agent::Starting,
        Some(true),
        false,
        false,
        false,
        false
    ));
}

#[test]
fn discovery_origin_distinguishes_foreign_from_corrupt() {
    assert_eq!(trigger_origin_match("trigger-a", None), Ok(false));
    assert_eq!(
        trigger_origin_match("trigger-a", Some(("trigger-b", false))),
        Ok(false)
    );
    assert_eq!(
        trigger_origin_match("trigger-a", Some(("trigger-a", false))),
        Err("matching Agent has an invalid Trigger launch origin")
    );
    assert_eq!(
        trigger_origin_match("trigger-a", Some(("trigger-a", true))),
        Ok(true)
    );
}

#[test]
fn requested_live_placement_is_exact() {
    assert!(!live_placement_matches("placement-a", "placement-a", true));
    assert!(live_placement_matches("placement-a", "placement-a", false));
    assert!(!live_placement_matches("placement-a", "placement-b", false));
}

#[test]
fn guild_grant_never_projects_ordinary_authority() {
    use GuildAuthorizationRequest::*;
    use GuildAuthorizationRoute::*;
    assert_eq!(guild_authorization_route(true, Caller), Revoked);
    for request in [Resource, Queued, Revival] {
        assert_eq!(guild_authorization_route(true, request), GrantAuthorizer);
    }
    for request in [Caller, Resource, Queued, Revival] {
        assert_eq!(
            guild_authorization_route(false, request),
            ExistingAuthorizer
        );
    }
}

#[test]
fn trigger_capability_gate_preserves_exact_refusals() {
    use cma_trigger::authority::{require_trigger_launcher, require_trigger_publisher};
    use cma_types::Capability::*;
    use layer2_core::trigger_domain::{LaunchServiceError, TriggerServiceError};
    assert_eq!(
        require_trigger_publisher(&[LaunchTriggers], TriggerServiceError::Forbidden),
        Err(TriggerServiceError::Forbidden)
    );
    assert_eq!(
        require_trigger_publisher(&[PublishTriggers], TriggerServiceError::Forbidden),
        Ok(())
    );
    assert_eq!(
        require_trigger_launcher(&[PublishTriggers], LaunchServiceError::Forbidden),
        Err(LaunchServiceError::Forbidden)
    );
    assert_eq!(
        require_trigger_launcher(&[LaunchTriggers], LaunchServiceError::Forbidden),
        Ok(())
    );
    assert_eq!(
        require_trigger_launcher(&[CreateSandbox], LaunchServiceError::Forbidden),
        Ok(())
    );
}

#[test]
fn create_validation_keeps_typed_key_refusal() {
    use layer2_core::trigger_domain::LaunchServiceError;
    assert_eq!(
        check_create_validation(
            CreateRequestValidation::RefuseKey,
            LaunchServiceError::InvalidIdempotencyKey
        ),
        Err(LaunchServiceError::InvalidIdempotencyKey)
    );
    assert_eq!(
        check_create_validation(
            CreateRequestValidation::ValidateOrigin("origin"),
            LaunchServiceError::InvalidIdempotencyKey
        ),
        Ok(Some("origin"))
    );
    assert_eq!(
        check_create_validation(
            CreateRequestValidation::Accept,
            LaunchServiceError::InvalidIdempotencyKey
        ),
        Ok(None)
    );
}

#[test]
fn discovery_pages_enforce_strict_id_order_and_tail() {
    assert!(!discovery_bytes_less(b"agt_a", b"agt_a"));
    assert!(discovery_bytes_less(b"agt_a", b"agt_aa"));
    assert!(!discovery_bytes_less(b"agt_b", b"agt_a"));
    assert_eq!(
        discovery_page_ids(&[b"agt_a", b"agt_a"], None, None, 2),
        DiscoveryPage::RefuseOrder
    );
    assert_eq!(
        discovery_page_ids(&[b"agt_a"], None, Some(b"agt_a"), 2),
        DiscoveryPage::RefuseOrder
    );
    assert_eq!(
        discovery_page_ids(&[b"agt_a", b"agt_b"], Some(b"agt_a"), None, 2),
        DiscoveryPage::RefuseCursor
    );
    assert_eq!(
        discovery_page_ids(&[b"agt_a", b"agt_b"], Some(b"agt_b"), None, 2),
        DiscoveryPage::Accept
    );
    assert_eq!(
        discovery_page_ids(&[b"agt_a", b"agt_a"], None, None, 1),
        DiscoveryPage::RefuseBound
    );
}

#[test]
fn launch_text_bounds_preserve_unicode_whitespace() {
    assert!(!launch_nonblank(&[]));
    assert!(!launch_nonblank(&['\u{a0}', '\u{3000}', '\t']));
    assert!(launch_nonblank(&[' ', 'x', '\u{3000}']));
    assert!(launch_nonblank(&['\u{200b}']));
    assert!(valid_optional_launch_digest(None));
    assert!(!valid_optional_launch_digest(Some(b"bad")));
    assert!(!valid_launch_acknowledgements(&[(&['x'], 129)]));
    assert!(valid_launch_acknowledgements(&[(&['x'], 128)]));
    assert!(!valid_launch_acknowledgements(&[(&['\u{a0}'], 2)]));
    assert!(valid_launch_acknowledgements(&vec![(&['x'][..], 1); 32]));
    assert!(!valid_launch_acknowledgements(&vec![(&['x'][..], 1); 33]));
}

#[test]
fn launch_connection_text_requires_full_prefix_and_bounds() {
    assert!(!valid_launch_connection_text(
        (&['s'], 1),
        (&['i'], 1),
        b"tch_a"
    ));
    assert!(!valid_launch_connection_text(
        (&['s'], 1),
        (&['i'], 1),
        b"lch_"
    ));
    assert!(valid_launch_connection_text(
        (&['s'], 128),
        (&['i'], 256),
        b"lch_a"
    ));
    assert!(!valid_launch_connection_text(
        (&['s'], 129),
        (&['i'], 256),
        b"lch_a"
    ));
    assert!(!valid_launch_connection_text(
        (&['s'], 128),
        (&['i'], 257),
        b"lch_a"
    ));
    assert!(!valid_launch_connection_text(
        (&['\u{3000}'], 3),
        (&['i'], 1),
        b"lch_a"
    ));
}

#[test]
fn worker_effect_evidence_is_kind_and_owner_bound() {
    use WorkerEffectKind::*;
    assert!(!worker_effect_result_id(CreateWorkspace, "sbx_a"));
    assert!(worker_effect_result_id(CreateWorkspace, "wks_a"));
    assert!(!worker_effect_result_id(CreateAgent, "agt_"));
    for invalid in ["agt_\0", "agt_a\u{7f}", "agt_\u{80}", "agt_\u{9f}"] {
        assert!(!worker_effect_result_id(CreateAgent, invalid));
    }
    assert!(worker_effect_result_id(CreateAgent, "agt_\u{a0}"));
    assert!(worker_effect_result_id(
        CreateAgent,
        &format!("agt_{}", "é".repeat(126))
    ));
    assert!(!worker_effect_result_id(
        CreateAgent,
        &format!("agt_{}a", "é".repeat(126))
    ));
    for kind in [CreateSandbox, ReviveSandbox, RepairSandboxServiceGrant] {
        assert!(worker_effect_result_id(kind, "sbx_a"));
        assert!(!worker_effect_result_id(kind, "wks_a"));
    }
    use cma_sandbox_domain::status::SandboxStatus;
    assert!(!worker_checkpoint_matches(
        "sandbox", "owner-a", "sandbox", "owner-b", SandboxStatus::Active, true,
    ));
    assert!(!worker_checkpoint_matches(
        "sandbox", "owner-a", "other", "owner-a", SandboxStatus::Active, true,
    ));
    assert!(!worker_checkpoint_matches(
        "sandbox", "owner-a", "sandbox", "owner-a", SandboxStatus::Paused, true,
    ));
    assert!(!worker_checkpoint_matches(
        "sandbox", "owner-a", "sandbox", "owner-a", SandboxStatus::Active, false,
    ));
    assert!(worker_checkpoint_matches(
        "sandbox", "owner-a", "sandbox", "owner-a", SandboxStatus::Active, true,
    ));
    use WorkerEffectState::*;
    assert!(!worker_effect_dispatchable(Applied));
    assert!(!worker_effect_dispatchable(Prepared));
    assert!(worker_effect_dispatchable(Executing));
    assert!(worker_effect_dispatchable(RecoveryRequired));
}

#[test]
fn worker_retained_agent_recovery_preserves_settlement_kind() {
    use RetainedAgentRecovery::{KeepApplied, Record, Retire};
    use WorkerEffectState::{Applied, Executing, Prepared, RecoveryRequired};

    assert_eq!(worker_retained_agent_recovery(None), Retire);
    assert_eq!(worker_retained_agent_recovery(Some(Applied)), KeepApplied);
    assert_eq!(
        worker_retained_agent_recovery(Some(RecoveryRequired)),
        Record { reconcile: true },
    );
    for state in [Prepared, Executing] {
        assert_eq!(
            worker_retained_agent_recovery(Some(state)),
            Record { reconcile: false },
        );
    }
}

#[test]
fn worker_retained_agent_requires_the_exact_applied_receipt() {
    use WorkerEffectState::{Applied, Executing, Prepared, RecoveryRequired};

    assert!(worker_retained_agent_receipt_matches(
        Applied, Some("agt_retained"), "agt_retained",
    ));
    for receipt in [None, Some("agt_retaineD"), Some("agt_crossed_long")] {
        assert!(!worker_retained_agent_receipt_matches(Applied, receipt, "agt_retained"));
        for unfinished in [Prepared, Executing, RecoveryRequired] {
            assert!(worker_retained_agent_receipt_matches(unfinished, receipt, "agt_retained"));
        }
    }
}

#[test]
fn retained_admission_is_available_only_after_agent_dispatch_starts() {
    use WorkerEffectKind::{CreateAgent, CreateWorkspace};
    use WorkerEffectState::{Applied, Executing, Prepared, RecoveryRequired};
    use WorkerLaunchStep::{ResolveAgent, WaitForAgent};

    assert!(!worker_retained_admission_allowed(ResolveAgent, CreateAgent, Prepared));
    for started in [Executing, RecoveryRequired, Applied] {
        assert!(worker_retained_admission_allowed(ResolveAgent, CreateAgent, started));
        assert!(!worker_retained_admission_allowed(WaitForAgent, CreateAgent, started));
        assert!(!worker_retained_admission_allowed(ResolveAgent, CreateWorkspace, started));
    }
}

#[test]
fn assigned_agent_lookup_requires_the_original_id() {
    assert!(worker_assigned_agent_id_matches("agt_assigned", "agt_assigned"));
    assert!(!worker_assigned_agent_id_matches("agt_assigned", "agt_foreign_long"));
    assert!(!worker_assigned_agent_id_matches("agt_assigned", "agt_assigneD"));
}

#[test]
fn retained_effect_kind_must_match_the_request() {
    use WorkerEffectKind::*;
    let kinds = [CreateSandbox, ReviveSandbox, RepairSandboxServiceGrant, CreateWorkspace, CreateAgent];
    for requested in kinds {
        assert!(worker_effect_kind_matches(None, requested));
        for recorded in kinds {
            assert_eq!(worker_effect_kind_matches(Some(recorded), requested), recorded == requested);
        }
    }
}

#[test]
fn effects_read_checkpoints_only_before_child_application() {
    use WorkerEffectKind::*;
    use WorkerEffectState::*;
    for state in [None, Some(Prepared), Some(Executing), Some(RecoveryRequired)] {
        assert!(worker_effect_checkpoint_read_needed(CreateWorkspace, state));
        assert!(worker_effect_checkpoint_read_needed(CreateAgent, state));
        for sandbox in [CreateSandbox, ReviveSandbox, RepairSandboxServiceGrant] {
            assert!(!worker_effect_checkpoint_read_needed(sandbox, state));
        }
    }
    assert!(!worker_effect_checkpoint_read_needed(CreateWorkspace, Some(Applied)));
    assert!(!worker_effect_checkpoint_read_needed(CreateAgent, Some(Applied)));
}

#[test]
fn only_agent_effect_with_input_protocol_rereads_the_launch() {
    use WorkerEffectKind::*;
    assert!(worker_effect_readback_needed(CreateAgent, true));
    assert!(!worker_effect_readback_needed(CreateAgent, false));
    for kind in [CreateSandbox, ReviveSandbox, RepairSandboxServiceGrant, CreateWorkspace] {
        assert!(!worker_effect_readback_needed(kind, true));
        assert!(!worker_effect_readback_needed(kind, false));
    }
}

#[test]
fn effect_readback_allows_only_one_revision_for_a_new_binding() {
    use AgentBindingRevision::*;
    assert_eq!(worker_effect_binding_revision(10, None, Some("binding")), Added(11));
    assert_eq!(worker_effect_binding_revision(u64::MAX - 1, None, Some("binding")), Added(u64::MAX));
    assert_eq!(worker_effect_binding_revision(u64::MAX, None, Some("binding")), Exhausted);
    assert_eq!(worker_effect_binding_revision(u64::MAX, None, None), Unchanged);
    assert_eq!(worker_effect_binding_revision(u64::MAX, Some("old"), None), Unchanged);
    assert_eq!(worker_effect_binding_revision(u64::MAX, Some("old"), Some("new")), Unchanged);
}

#[test]
fn applied_effect_replays_only_the_original_receipt() {
    use RecordedEffect::{Begin, Continue, Replay};
    use WorkerEffectState::{Applied, Executing, Prepared, RecoveryRequired};
    assert_eq!(worker_recorded_effect(Some((Applied, Some("agt_stored")))), Replay(Some("agt_stored")));
    assert_eq!(worker_recorded_effect(Some((Applied, None::<&str>))), Replay(None));
    assert_eq!(worker_recorded_effect(Some((Prepared, None::<&str>))), Begin);
    assert_eq!(worker_recorded_effect(Some((Executing, None::<&str>))), Continue);
    assert_eq!(worker_recorded_effect(Some((RecoveryRequired, None::<&str>))), Continue);
    assert_eq!(worker_recorded_effect::<&str>(None), Continue);
}

#[test]
fn only_sandbox_not_ready_refusal_rechecks_checkpoint() {
    assert!(worker_effect_recheck_checkpoint("launch_sandbox_not_ready"));
    for code in ["launch_resource_missing", "launch_workspace_not_ready", "launch_sandbox_not_ready "] {
        assert!(!worker_effect_recheck_checkpoint(code));
    }
}

#[test]
fn only_started_effects_settle_using_the_original_state() {
    use WorkerEffectSettlement::{MarkApplied, Reconcile};
    use WorkerEffectState::{Applied, Executing, Prepared, RecoveryRequired};

    assert_eq!(worker_effect_settlement(Executing), Some(MarkApplied));
    assert_eq!(worker_effect_settlement(RecoveryRequired), Some(Reconcile));
    assert_eq!(worker_effect_settlement(Prepared), None);
    assert_eq!(worker_effect_settlement(Applied), None);
}

#[test]
fn publisher_recheck_preserves_only_observed_revision_evidence() {
    use PublisherRevisionCheck::{Corrupt, ReadErasure, Retry};
    let prior = LaunchResourceError::terminal("agent_launch_rejected", "Agent creation was rejected");
    let retry = LaunchResourceError::retryable("revision_read_unavailable", "Retry the frozen revision read");
    let bad = LaunchResourceError::terminal("revision_invalid", "Frozen revision is unusable");

    assert_eq!(worker_publisher_revision_check(prior.clone(), Ok(Some(7))), ReadErasure(Some(prior.clone())));
    assert_eq!(worker_publisher_revision_check(prior.clone(), Ok(None::<u32>)), ReadErasure(None));
    assert_eq!(worker_publisher_revision_check(prior.clone(), Err::<Option<u32>, _>(retry.clone())), Retry(retry));
    assert_eq!(worker_publisher_revision_check(prior, Err::<Option<u32>, _>(bad)), Corrupt);
}

#[test]
fn waiting_sandbox_replays_the_exact_sandbox_operation() {
    use SandboxRecoveryOperation::{RepairServiceGrant, Revive};
    use WaitSandboxAction::{Inspect, Recover, Refuse, Replace};
    use WorkerEffectKind::*;

    assert_eq!(worker_wait_sandbox_effect(None), Inspect);
    assert_eq!(worker_wait_sandbox_effect(Some(CreateSandbox)), Replace);
    assert_eq!(worker_wait_sandbox_effect(Some(ReviveSandbox)), Recover(Revive));
    assert_eq!(worker_wait_sandbox_effect(Some(RepairSandboxServiceGrant)), Recover(RepairServiceGrant));
    assert_eq!(worker_wait_sandbox_effect(Some(CreateWorkspace)), Refuse);
    assert_eq!(worker_wait_sandbox_effect(Some(CreateAgent)), Refuse);
}

#[test]
fn sandbox_recovery_receipt_requires_the_original_id() {
    assert!(worker_sandbox_recovery_matches("sbx_original", "sbx_original"));
    assert!(!worker_sandbox_recovery_matches("sbx_original", "sbx_foreign_readback"));
    assert!(!worker_sandbox_recovery_matches("sbx_original", "sbx_originaL"));
}

#[test]
fn assigned_resources_keep_the_original_id_and_reuse_flag() {
    use WorkerResourceAssignment::{Created, Pending, Reused};
    assert_eq!(worker_assigned_resource(Reused("retained")), Some(("retained", true)));
    assert_eq!(worker_assigned_resource(Created("admitted")), Some(("admitted", false)));
    assert_eq!(worker_assigned_resource::<&str>(Pending), None);
}

#[test]
fn resource_creation_separates_initial_admission_and_replacement() {
    use WorkerResourceAssignment::{Created, Pending, Reused};
    assert_eq!(worker_new_resource::<&str>(Pending, false), Ok(None));
    assert_eq!(worker_new_resource::<&str>(Pending, true), Err(()));
    assert_eq!(worker_new_resource(Reused("retained"), false), Err(()));
    assert_eq!(worker_new_resource(Reused("retained"), true), Ok(Some("retained")));
    assert_eq!(worker_new_resource(Created("admitted"), false), Err(()));
    assert_eq!(worker_new_resource(Created("admitted"), true), Err(()));
}

#[test]
fn workspace_resolution_prioritizes_the_retained_effect() {
    use ResolveWorkspaceAction::{Create, ReadReused, Refuse};
    use WorkerResourceAssignment::{Created, Pending, Reused};
    assert_eq!(worker_resolve_workspace(None, Pending::<&str>), Create);
    assert_eq!(
        worker_resolve_workspace(None, Reused("original")),
        ReadReused("original")
    );
    assert_eq!(worker_resolve_workspace(None, Created("created")), Refuse);
    assert_eq!(
        worker_resolve_workspace(Some(WorkerEffectKind::CreateWorkspace), Reused("original")),
        Create
    );
    assert_eq!(
        worker_resolve_workspace(Some(WorkerEffectKind::CreateAgent), Pending::<&str>),
        Refuse
    );
}

#[test]
fn workspace_wait_reads_only_the_original_assignment() {
    use WaitWorkspaceTarget::{Read, Refuse, Replace};
    use WorkerResourceAssignment::{Created, Pending, Reused};
    assert_eq!(worker_wait_workspace_target(None, Pending::<&str>), Refuse);
    assert_eq!(
        worker_wait_workspace_target(None, Reused("retained")),
        Read {
            id: "retained",
            reused: true
        }
    );
    assert_eq!(
        worker_wait_workspace_target(None, Created("admitted")),
        Read {
            id: "admitted",
            reused: false
        }
    );
    assert_eq!(
        worker_wait_workspace_target(Some(WorkerEffectKind::CreateWorkspace), Created("admitted")),
        Replace
    );
    assert_eq!(
        worker_wait_workspace_target(Some(WorkerEffectKind::ReviveSandbox), Reused("retained")),
        Refuse
    );
}

#[test]
fn workspace_wait_replaces_only_terminal_reused_resources() {
    use cma_sandbox_domain::status::WorkspaceStatus::{
        Failed, Preparing, Ready, Removed, Removing,
    };
    use WaitWorkspaceAction::{Defer, Fail, Replace};
    for reused in [true, false] {
        assert_eq!(
            worker_wait_workspace_action(Ready, reused),
            WaitWorkspaceAction::Ready
        );
        assert_eq!(worker_wait_workspace_action(Preparing, reused), Defer);
    }
    for status in [Failed, Removing, Removed] {
        assert_eq!(worker_wait_workspace_action(status, true), Replace);
        assert_eq!(worker_wait_workspace_action(status, false), Fail);
    }
}

#[test]
fn workspace_origin_requires_the_original_launch_or_nested_profile() {
    use WorkspaceOriginView::{Lifecycle, Manual, Profile, Trigger};
    let profile = ("nested", 4);
    assert!(worker_workspace_origin(Manual, true, "launch", profile));
    assert!(!worker_workspace_origin(Manual, false, "launch", profile));
    assert!(worker_workspace_origin(
        Profile(Some(profile)),
        true,
        "launch",
        profile
    ));
    assert!(!worker_workspace_origin(
        Profile(Some(("nested", 3))),
        true,
        "launch",
        profile
    ));
    assert!(!worker_workspace_origin(
        Profile(Some(("other", 4))),
        true,
        "launch",
        profile
    ));
    assert!(!worker_workspace_origin(
        Profile(None),
        true,
        "launch",
        profile
    ));
    assert!(!worker_workspace_origin(
        Profile(Some(profile)),
        false,
        "launch",
        profile
    ));
    assert!(worker_workspace_origin(
        Trigger("previous"),
        true,
        "launch",
        profile
    ));
    assert!(!worker_workspace_origin(
        Trigger("previous"),
        false,
        "launch",
        profile
    ));
    assert!(worker_workspace_origin(
        Trigger("launch"),
        false,
        "launch",
        profile
    ));
    assert!(worker_workspace_origin(
        Lifecycle("resize"),
        true,
        "launch",
        profile
    ));
    assert!(!worker_workspace_origin(
        Lifecycle("resize"),
        false,
        "launch",
        profile
    ));
    assert!(!worker_workspace_origin(
        Lifecycle("\n"),
        true,
        "launch",
        profile
    ));
}

#[test]
fn workspace_profile_preserves_the_source_and_ordered_content() {
    use WorkspaceLocationView::{Directory, RepositorySnapshot};
    let profile = || WorkspaceProfileView {
        pin: LaunchProfilePin {
            id: "wkp_frozen",
            revision: 4,
            digest: "digest",
        },
        name: "workspace",
        location: Directory { name: "original" },
        setup_commands: vec!["prepare", "install"],
        agent_profiles: vec![("agp_first", 5), ("agp_second", 2)],
    };
    let expected = profile();
    let mut observed = profile();
    assert!(worker_workspace_profile_matches(&expected, &observed));
    observed.location = Directory { name: "foreign" };
    assert!(!worker_workspace_profile_matches(&expected, &observed));
    observed.location = RepositorySnapshot {
        url: "original",
        reference: None,
        connection_id: None,
    };
    assert!(!worker_workspace_profile_matches(&expected, &observed));
    observed.location = expected.location;
    observed.setup_commands.swap(0, 1);
    assert!(!worker_workspace_profile_matches(&expected, &observed));
    observed.setup_commands.swap(0, 1);
    observed.agent_profiles[1].1 += 1;
    assert!(!worker_workspace_profile_matches(&expected, &observed));
    observed.agent_profiles[1].1 -= 1;
    observed.agent_profiles.swap(0, 1);
    assert!(!worker_workspace_profile_matches(&expected, &observed));
}

#[test]
fn workspace_discovery_requires_the_matching_nested_revision() {
    use WorkerResourceAssignment::*;
    use WorkerWorkspaceReuse::*;
    let target = ("nested", 4);
    assert!(worker_discover_workspace(
        Pending::<&str>,
        AlwaysNew,
        Created("sandbox"),
        target,
        &[("other", 4), target]
    ));
    assert!(!worker_discover_workspace(
        Pending::<&str>,
        AlwaysNew,
        Created("sandbox"),
        target,
        &[("nested", 3)]
    ));
    assert!(!worker_discover_workspace(
        Pending::<&str>,
        AlwaysNew,
        Created("sandbox"),
        target,
        &[("other", 4)]
    ));
    assert!(worker_discover_workspace(Pending::<&str>, ReuseExisting, Pending::<&str>, target, &[]));
    assert!(!worker_discover_workspace(
        Created("workspace"),
        ReuseExisting,
        Created("sandbox"),
        target,
        &[target]
    ));
    assert!(!worker_discover_workspace(
        Pending::<&str>,
        AlwaysNew,
        Reused("sandbox"),
        target,
        &[target]
    ));
}

#[test]
fn sandbox_wait_repairs_only_the_exact_admitted_service_refusal() {
    use cma_sandbox_domain::status::SandboxStatus::{
        Active, Failed, Paused, Retired, Reviving, Rotating,
    };
    use WaitSandboxProgress::{
        BlockReviving, Defer, Fail, RecordReady, RepairGrant, Replace, Revive,
    };
    let detail = "source-control";
    let refusal = Some(("service_not_granted", detail));
    assert_eq!(
        worker_wait_sandbox_progress(Active, false, refusal),
        RecordReady
    );
    assert_eq!(worker_wait_sandbox_progress(Paused, false, refusal), Revive);
    assert_eq!(
        worker_wait_sandbox_progress(Reviving, false, refusal),
        BlockReviving
    );
    assert_eq!(
        worker_wait_sandbox_progress(Rotating, false, refusal),
        Defer
    );
    assert_eq!(worker_wait_sandbox_progress(Failed, true, refusal), Replace);
    assert_eq!(
        worker_wait_sandbox_progress(Failed, false, refusal),
        RepairGrant(detail)
    );
    assert_eq!(worker_wait_sandbox_progress(Retired, false, refusal), Fail);
    assert_eq!(
        worker_wait_sandbox_progress(Failed, false, Some(("other_error", detail))),
        Fail
    );
    assert_eq!(worker_wait_sandbox_progress(Failed, false, None), Fail);
    for invalid in [" ", "source\ncontrol", "source\u{85}control"] {
        assert_eq!(
            worker_wait_sandbox_progress(Failed, false, Some(("service_not_granted", invalid))),
            Fail
        );
    }
    let bytes_256 = "é".repeat(128);
    let bytes_258 = "é".repeat(129);
    assert_eq!(
        worker_wait_sandbox_progress(Failed, false, Some(("service_not_granted", &bytes_256))),
        RepairGrant(&bytes_256)
    );
    assert_eq!(
        worker_wait_sandbox_progress(Failed, false, Some(("service_not_granted", &bytes_258))),
        Fail
    );
}

#[test]
fn sandbox_service_repair_requires_one_exact_frozen_requirement() {
    let service = "source-control";
    assert!(worker_service_repair_allowed(service, &["other", service]));
    assert!(!worker_service_repair_allowed(service, &[]));
    assert!(!worker_service_repair_allowed(service, &["source_control"]));
    assert!(!worker_service_repair_allowed(
        service,
        &[service, "other", service]
    ));
}

#[test]
fn sandbox_service_repair_preserves_only_the_matching_observation() {
    use WorkerServiceRepair::{Block, Repair};
    use WorkerServiceStatus::{Satisfied, Unmet};
    let service = "source-control";
    assert_eq!(
        worker_service_repair_observation::<u32>(service, &[(service, Satisfied)]),
        Repair
    );
    assert_eq!(
        worker_service_repair_observation::<u32>(service, &[("other", Satisfied)]),
        Block(None)
    );
    assert_eq!(
        worker_service_repair_observation(service, &[(service, Unmet(23u32))]),
        Block(Some(23))
    );
    assert_eq!(
        worker_service_repair_observation(service, &[("other", Unmet(23u32))]),
        Block(None)
    );
    assert_eq!(
        worker_service_repair_observation::<u32>(service, &[]),
        Block(None)
    );
    assert_eq!(
        worker_service_repair_observation::<u32>(
            service,
            &[(service, Satisfied), (service, Satisfied)]
        ),
        Block(None)
    );
}

#[test]
fn sandbox_resolution_keeps_the_exact_retained_revival_target() {
    use ResolveSandboxAction::{Create, ReadReused, Refuse, Revive};
    use WorkerEffectKind::{CreateSandbox, RepairSandboxServiceGrant, ReviveSandbox};
    use WorkerResourceAssignment::{Created, Pending, Reused};
    assert_eq!(worker_resolve_sandbox(None, Pending::<&str>), Create);
    assert_eq!(
        worker_resolve_sandbox(None, Reused("original")),
        ReadReused("original")
    );
    assert_eq!(worker_resolve_sandbox(None, Created("new")), Refuse);
    assert_eq!(
        worker_resolve_sandbox(Some(CreateSandbox), Reused("original")),
        Create
    );
    assert_eq!(
        worker_resolve_sandbox(Some(ReviveSandbox), Reused("original")),
        Revive("original")
    );
    assert_eq!(
        worker_resolve_sandbox(Some(ReviveSandbox), Created("new")),
        Refuse
    );
    assert_eq!(
        worker_resolve_sandbox(Some(RepairSandboxServiceGrant), Reused("original")),
        Refuse
    );
}

#[test]
fn sandbox_read_waits_for_pausing_to_settle_before_revival() {
    use cma_sandbox_domain::status::SandboxStatus::{Active, Paused, Pausing, Reviving};
    assert!(worker_sandbox_read_deferred(Pausing));
    assert!(!worker_sandbox_read_deferred(Paused));
    assert!(!worker_sandbox_read_deferred(Active));
    assert!(!worker_sandbox_read_deferred(Reviving));
}

#[test]
fn sandbox_origin_requires_the_frozen_lane_and_original_launch() {
    use SandboxOriginView::{Lifecycle, Manual, Trigger};
    assert!(worker_sandbox_origin(
        Manual, true, "original", false, None, None
    ));
    assert!(!worker_sandbox_origin(
        Manual,
        true,
        "original",
        false,
        Some(true),
        None
    ));
    assert!(!worker_sandbox_origin(
        Manual,
        true,
        "original",
        false,
        Some(false),
        Some("image")
    ));
    assert!(worker_sandbox_origin(
        Manual,
        true,
        "original",
        true,
        Some(true),
        None
    ));
    assert!(worker_sandbox_origin(
        Trigger("original"),
        false,
        "original",
        false,
        Some(true),
        Some("image")
    ));
    assert!(!worker_sandbox_origin(
        Trigger("foreign"),
        false,
        "original",
        true,
        None,
        None
    ));
    assert!(worker_sandbox_origin(
        Trigger("earlier"),
        true,
        "original",
        false,
        None,
        None
    ));
    assert!(!worker_sandbox_origin(
        Lifecycle("\n"),
        true,
        "original",
        false,
        None,
        None
    ));
}

#[test]
fn sandbox_profile_preserves_model_access_and_all_ordered_fields() {
    let profile = || SandboxProfileView {
        pin: LaunchProfilePin {
            id: "sbp_original",
            revision: 3,
            digest: "digest",
        },
        cpu_millis: 1000,
        memory_mib: 512,
        runtime_image: None,
        service_scopes: vec!["source-control", "package-store"],
        managed_model_access: true,
        max_workspaces: 4,
        max_agents_per_workspace: 2,
        workspace_profiles: vec![("wkp_first", 1), ("wkp_second", 2)],
        software_install_commands: vec!["prepare", "install"],
        environment_variables: vec![("FEATURE", "first"), ("DESTINATION", "second")],
    };
    let frozen = profile();
    let mut observed = profile();
    assert!(worker_sandbox_profile_matches(&frozen, &observed));
    observed.managed_model_access = false;
    assert!(!worker_sandbox_profile_matches(&frozen, &observed));
    observed.managed_model_access = true;
    observed.service_scopes.swap(0, 1);
    assert!(!worker_sandbox_profile_matches(&frozen, &observed));
    observed.service_scopes.swap(0, 1);
    observed.workspace_profiles[1].1 += 1;
    assert!(!worker_sandbox_profile_matches(&frozen, &observed));
    observed.workspace_profiles[1].1 -= 1;
    observed.software_install_commands.swap(0, 1);
    assert!(!worker_sandbox_profile_matches(&frozen, &observed));
    observed.software_install_commands.swap(0, 1);
    observed.environment_variables[1].1 = "foreign";
    assert!(!worker_sandbox_profile_matches(&frozen, &observed));
    observed.environment_variables[1].1 = "second";
    observed.runtime_image = Some("other");
    assert!(!worker_sandbox_profile_matches(&frozen, &observed));
}

#[test]
fn reviving_sandbox_resumes_only_the_original_owner_and_id() {
    use cma_sandbox_domain::status::SandboxStatus::{
        Active, Failed, Paused, Retired, Retiring, Reviving,
    };
    for status in [Active, Failed, Retiring, Retired] {
        assert!(worker_reviving_sandbox_can_resume(
            "sandbox",
            "owner",
            Some(("sandbox", "owner", status))
        ));
    }
    for status in [Paused, Reviving] {
        assert!(!worker_reviving_sandbox_can_resume(
            "sandbox",
            "owner",
            Some(("sandbox", "owner", status))
        ));
    }
    assert!(!worker_reviving_sandbox_can_resume(
        "sandbox",
        "owner",
        Some(("other", "owner", Active))
    ));
    assert!(!worker_reviving_sandbox_can_resume(
        "sandbox",
        "owner",
        Some(("sandbox", "foreign", Active))
    ));
    assert!(!worker_reviving_sandbox_can_resume(
        "sandbox", "owner", None
    ));
}

#[test]
fn worker_caller_retains_owner_and_frozen_capability() {
    use cma_types::Capability::{CreateSandbox, LaunchTriggers};
    use WorkerLaunchAuthority::{SandboxCreator, Visitor};
    assert_eq!(
        worker_caller_authority("visitor_owner", Visitor),
        ("visitor_owner", LaunchTriggers)
    );
    assert_eq!(
        worker_caller_authority("sandbox_owner", SandboxCreator),
        ("sandbox_owner", CreateSandbox)
    );
}

#[test]
fn existing_conversation_requires_all_three_reused_resources() {
    use cma_sandbox_domain::first_message_shape::FirstMessageDelivery::{Completed, Queued};
    use WorkerResourceAssignment::{Created, Pending, Reused};
    let sandbox = Reused("sandbox");
    let workspace = Reused("workspace");
    let agent = Reused("agent");
    assert_eq!(
        worker_existing_conversation_slots(sandbox, workspace, agent, Completed),
        Some(("sandbox", "workspace", "agent"))
    );
    assert_eq!(
        worker_existing_conversation_slots(sandbox, workspace, agent, Queued),
        None
    );
    assert_eq!(
        worker_existing_conversation_slots(sandbox, Created("workspace"), agent, Completed),
        None
    );
    assert_eq!(
        worker_existing_conversation_slots(Pending::<&str>, workspace, agent, Completed),
        None
    );
}

#[test]
fn cached_context_requires_the_exact_launch_revision_and_conversation() {
    let original = || FrozenContextKeyView {
        launch: "launch",
        frozen_revision: "revision",
        existing: Some(("sandbox", "workspace", "agent")),
    };
    let mut observed = original();
    assert!(worker_frozen_context_key_matches(original(), observed));
    observed = original();
    observed.frozen_revision = "foreign";
    assert!(!worker_frozen_context_key_matches(original(), observed));
    observed = original();
    observed.launch = "foreign";
    assert!(!worker_frozen_context_key_matches(original(), observed));
    observed = original();
    observed.existing = Some(("sandbox", "workspace", "foreign"));
    assert!(!worker_frozen_context_key_matches(original(), observed));
    observed = original();
    observed.existing = None;
    assert!(!worker_frozen_context_key_matches(original(), observed));
}

#[test]
fn erased_publishers_only_use_retained_admission_profiles() {
    assert_eq!(
        worker_frozen_profile_source(true),
        FrozenProfileSource::RetainedAdmission
    );
    assert_eq!(
        worker_frozen_profile_source(false),
        FrozenProfileSource::ExistingOrCatalogue
    );
}

#[test]
fn only_a_missing_live_catalogue_profile_rechecks_erasure() {
    assert!(worker_catalogue_profile_recheck(
        true,
        false,
        "frozen_profile_missing"
    ));
    assert!(!worker_catalogue_profile_recheck(
        false,
        false,
        "frozen_profile_missing"
    ));
    assert!(!worker_catalogue_profile_recheck(
        true,
        true,
        "frozen_profile_missing"
    ));
    assert!(!worker_catalogue_profile_recheck(
        true,
        false,
        "profile_unavailable"
    ));
}

#[test]
fn frozen_revision_only_checks_erasure_on_an_absent_record() {
    use FrozenRevisionObservation::{CheckErasure, Found, Refuse};
    let found = worker_frozen_revision_observation(Ok::<_, &str>(Some("current-revision")));
    assert_eq!(found, Found("current-revision"));
    assert_eq!(
        worker_frozen_revision_observation(Ok::<Option<u32>, u32>(None)),
        CheckErasure
    );
    assert_eq!(
        worker_frozen_revision_observation(Err::<Option<u32>, _>("driver-refusal")),
        Refuse("driver-refusal")
    );
}

#[test]
fn ready_poll_delay_uses_the_exact_thirty_second_floor() {
    use WorkerLaunchState::{MessagePending, Ready};
    assert_eq!(worker_poll_delay_floor(MessagePending, 3), None);
    assert_eq!(worker_poll_delay_floor(MessagePending, 29), None);
    assert_eq!(worker_poll_delay_floor(Ready, 0), Some(30));
    assert_eq!(worker_poll_delay_floor(Ready, 29), Some(30));
    assert_eq!(worker_poll_delay_floor(Ready, 30), None);
    assert_eq!(worker_poll_delay_floor(Ready, 31), None);
}

#[test]
fn existing_source_launch_requires_the_original_trigger_and_hierarchy() {
    let original = || LaunchResourceIdentity {
        owner: "owner",
        sandbox: Some("sandbox"),
        workspace: Some("workspace"),
        agent: Some("agent"),
    };
    assert!(worker_source_launch_identity_matches(
        "trigger",
        "trigger",
        original(),
        original()
    ));
    assert!(!worker_source_launch_identity_matches(
        "trigger",
        "foreign",
        original(),
        original()
    ));
    let mut crossed = original();
    crossed.owner = "foreign-owner";
    assert!(!worker_source_launch_identity_matches(
        "trigger",
        "trigger",
        original(),
        crossed
    ));
    let mut crossed = original();
    crossed.agent = None;
    assert!(!worker_source_launch_identity_matches(
        "trigger",
        "trigger",
        crossed,
        original()
    ));
}

#[test]
fn existing_origin_fetches_a_source_only_for_a_warm_workspace_agent() {
    use ExistingAgentOrigin::{Other, Trigger, WorkspaceProfile};
    use ExistingAgentOriginAction::{ReadSource, Refuse, Skip, Validate};
    assert_eq!(
        worker_existing_agent_origin(WorkspaceProfile { warm: true }, "trigger"),
        ReadSource
    );
    assert_eq!(
        worker_existing_agent_origin(WorkspaceProfile { warm: false }, "trigger"),
        Skip
    );
    assert_eq!(worker_existing_agent_origin(Other, "trigger"), Skip);
    assert_eq!(
        worker_existing_agent_origin(
            Trigger {
                trigger: "trigger",
                launch: "prior"
            },
            "trigger"
        ),
        Validate
    );
    assert_eq!(
        worker_existing_agent_origin(
            Trigger {
                trigger: "foreign",
                launch: "prior"
            },
            "trigger"
        ),
        Refuse
    );
    assert_eq!(
        worker_existing_agent_origin(
            Trigger {
                trigger: "trigger",
                launch: " "
            },
            "trigger"
        ),
        Refuse
    );
}

#[test]
fn only_nonready_launches_read_the_orchestration_pause_switch() {
    use WorkerLaunchState::{MessagePending, Ready};
    assert!(!worker_should_read_pause_state(Ready));
    assert!(worker_should_read_pause_state(MessagePending));
}

#[test]
fn control_read_failure_preserves_the_original_block() {
    use ControlReadFailure::{Reblock, RefreshAndReblock, Settle};
    use RetainedControlBlock::{Connection, Other};
    assert_eq!(worker_control_failure::<&str, &str>(None), Settle);
    assert_eq!(
        worker_control_failure(Some(Connection::<_, &str>("source-control"))),
        RefreshAndReblock("source-control")
    );
    assert_eq!(
        worker_control_failure(Some(Other::<&str, _>("sandbox-reviving"))),
        Reblock("sandbox-reviving")
    );
}

#[test]
fn launch_gates_and_replay_preserve_typed_refusals() {
    use cma_trigger::rules::*;
    use layer2_core::trigger_domain::LaunchServiceError as E;
    assert_eq!(require_launch_enabled(false, E::Disabled), Err(E::Disabled));
    assert_eq!(require_launch_enabled(true, E::Disabled), Ok(()));
    assert_eq!(
        require_launch_machine(true, false, E::Forbidden),
        Err(E::Forbidden)
    );
    assert_eq!(require_launch_machine(false, false, E::Forbidden), Ok(()));
    assert_eq!(require_launch_machine(true, true, E::Forbidden), Ok(()));
    assert_eq!(
        require_launch_published(false, E::TriggerRetired),
        Err(E::TriggerRetired)
    );
    assert_eq!(require_launch_published(true, E::TriggerRetired), Ok(()));
    assert_eq!(
        launch_replay_created("a", "a", E::IdempotencyKeyReused),
        Ok(false)
    );
    assert_eq!(
        launch_replay_created("a", "b", E::IdempotencyKeyReused),
        Err(E::IdempotencyKeyReused)
    );
    assert_eq!(launch_lookup(None::<u16>, E::NotFound), Err(E::NotFound));
    assert_eq!(launch_lookup(Some(12u16), E::NotFound), Ok(12));
    assert_eq!(
        require_launch_draft(false, E::NotStartable),
        Err(E::NotStartable)
    );
    assert_eq!(require_launch_draft(true, E::NotStartable), Ok(()));
    let missing = E::Corrupt("Publisher-required review was not completed".into());
    let replacement =
        E::InvalidRequest("Start cannot replace the recorded landing confirmation".into());
    assert_eq!(
        launch_start_consent_mapping(
            StartConsent::RefuseReplacement,
            missing.clone(),
            replacement.clone()
        ),
        Err(replacement.clone())
    );
    assert_eq!(
        launch_start_consent_mapping(
            StartConsent::RefuseMissingPublisherReview,
            missing.clone(),
            replacement.clone()
        ),
        Err(missing.clone())
    );
    assert_eq!(
        launch_start_consent_mapping(
            StartConsent::RequireReview,
            missing.clone(),
            replacement.clone()
        ),
        Ok(false)
    );
    assert_eq!(
        launch_start_consent_mapping(StartConsent::UseRecorded, missing, replacement),
        Ok(true)
    );
}

#[test]
fn worker_frozen_inputs_require_order_and_digest() {
    use cma_trigger::rules::{frozen_launch_inputs, FrozenProfileObservation};
    let expected = [("sandbox", 2), ("workspace", 1)];
    let sandbox = || FrozenProfileObservation {
        id: "sandbox",
        revision: 2,
        digest: "s",
        computed_digest: Some("s"),
    };
    let workspace = || FrozenProfileObservation {
        id: "workspace",
        revision: 1,
        digest: "w",
        computed_digest: Some("w"),
    };
    assert_eq!(
        frozen_launch_inputs("r1", "r2", &expected, &[sandbox(), workspace()], 9),
        Err(9)
    );
    assert_eq!(
        frozen_launch_inputs("r1", "r1", &expected, &[sandbox(), workspace()], 9),
        Ok(())
    );
    assert_eq!(
        frozen_launch_inputs("r1", "r1", &expected, &[workspace(), sandbox()], 9),
        Err(9)
    );
    let mut bad = workspace();
    bad.computed_digest = Some("different");
    assert_eq!(
        frozen_launch_inputs("r1", "r1", &expected, &[sandbox(), bad], 9),
        Err(9)
    );
    assert_eq!(
        frozen_launch_inputs("r1", "r1", &expected, &[sandbox()], 9),
        Err(9)
    );
}

#[test]
fn worker_origins_preserve_created_and_reused_boundaries() {
    use cma_trigger::rules::{
        worker_agent_origin, worker_ready_agent_origin, worker_resource_origin,
        WorkerResourceOrigin::*,
    };
    assert!(!worker_resource_origin(
        Trigger {
            launch: "another",
            valid: true
        },
        false,
        "this"
    ));
    assert!(worker_resource_origin(
        Trigger {
            launch: "this",
            valid: true
        },
        false,
        "this"
    ));
    assert!(worker_resource_origin(Manual, true, "this"));
    assert!(!worker_resource_origin(Manual, false, "this"));
    assert!(!worker_resource_origin(
        Profile { matches: false },
        true,
        "this"
    ));
    assert!(worker_resource_origin(
        Profile { matches: true },
        true,
        "this"
    ));
    assert!(!worker_resource_origin(
        Lifecycle { valid: false },
        true,
        "this"
    ));
    assert!(worker_resource_origin(
        Lifecycle { valid: true },
        true,
        "this"
    ));
    assert!(!worker_agent_origin(
        Some(("another", "this")),
        false,
        "trigger",
        "this"
    ));
    assert!(worker_agent_origin(
        Some(("trigger", "this")),
        false,
        "trigger",
        "this"
    ));
    assert!(worker_agent_origin(None, true, "trigger", "this"));
    assert!(!worker_agent_origin(None, false, "trigger", "this"));
    assert!(!worker_ready_agent_origin(
        false,
        Some(("another", "this")),
        "trigger"
    ));
    assert!(worker_ready_agent_origin(
        false,
        Some(("trigger", "this")),
        "trigger"
    ));
    assert!(worker_ready_agent_origin(true, None, "trigger"));
}

#[test]
fn guild_stops_and_exhaustion_preserve_begun_turns() {
    use cma_trigger::rules::{
        guild_exhaustion_settlement, guild_marked_turn_action, guild_standing_refusal,
        GuildMarkedTurnAction::*,
    };
    assert_eq!(guild_marked_turn_action(false, Some(false)), LiftAndTime);
    assert_eq!(guild_marked_turn_action(true, Some(false)), RefuseWaiting);
    assert_eq!(guild_marked_turn_action(true, Some(true)), RefuseWaiting);
    assert_eq!(guild_marked_turn_action(false, Some(true)), Interrupt);
    assert_eq!(guild_marked_turn_action(true, None), Wait);
    assert_eq!(guild_marked_turn_action(false, None), Time);
    assert_eq!(guild_exhaustion_settlement(12, true), None);
    assert_eq!(guild_exhaustion_settlement(12, false), Some(12));
    assert_eq!(guild_standing_refusal(true, true, 1, 2), Err(1));
    assert_eq!(guild_standing_refusal(false, true, 1, 2), Err(2));
    assert_eq!(guild_standing_refusal(false, false, 1, 2), Ok(()));
}

#[test]
fn worker_creation_key_preserves_origin_namespaces() {
    use cma_trigger::rules::{
        agent_creation_key_matches, agent_creation_namespace, launch_key_has_prefix,
        AgentCreationKind::*,
    };
    assert!(launch_key_has_prefix(b"key", b""));
    assert!(!launch_key_has_prefix(b"a", b"ab"));
    assert!(launch_key_has_prefix(b"abc", b"ab"));
    assert_eq!(
        agent_creation_namespace(Lifecycle(""), b"lifecycle:abc"),
        None
    );
    assert_eq!(
        agent_creation_namespace(Lifecycle("abc"), b"lifecycle:abc"),
        Some("lifecycle:")
    );
    assert_eq!(
        agent_creation_namespace(Manual, b"trigger:abc"),
        Some("manual:")
    );
    assert_eq!(
        agent_creation_namespace(WorkspaceProfile, b"trigger:abc"),
        Some("workspace-profile:")
    );
    assert_eq!(
        agent_creation_namespace(Trigger, b"trigger-profile:abc"),
        Some("trigger-profile:")
    );
    assert_eq!(
        agent_creation_namespace(Trigger, b"trigger-profiles:abc"),
        Some("trigger:")
    );
    assert!(!agent_creation_key_matches(None, "manual:agt_a"));
    assert!(agent_creation_key_matches(
        Some("manual:agt_a"),
        "manual:agt_a"
    ));
    assert!(!agent_creation_key_matches(
        Some("manual:agt_a"),
        "manual:agt_b"
    ));
}

#[test]
fn worker_first_message_is_bound_to_origin_and_receipt() {
    use cma_trigger::rules::{
        worker_first_message, worker_message_binding_matches, FirstMessageCommandEvidence,
        FirstMessageObservation,
    };
    let binding = || FirstMessageCommandEvidence {
        launch: Some("l"),
        agent: "a",
        command: "c",
        response: Some("r"),
    };
    let mut crossed = binding();
    crossed.response = Some("other");
    assert!(!worker_message_binding_matches(binding(), crossed));
    assert!(worker_message_binding_matches(binding(), binding()));
    use cma_sandbox_domain::first_message_shape::{
        FirstMessageDelivery, FirstMessageRecordView, FirstMessageShape,
    };

    let record = |origin_key, text| FirstMessageRecordView {
        text,
        origin_key,
        payload_sha256: "fixture-digest",
        queued_at: "1970-01-01T00:00:00Z",
        delivery: FirstMessageShape {
            state: FirstMessageDelivery::Queued,
            attempt: 0,
            recovery_generation: 0,
            fence_sequence: 0,
            dispatch_generation: 0,
            turn_sequence: None,
            dispatch_fenced_at: None,
            write_confirmed_at: None,
            execution_observed_at: None,
            completed_at: None,
            failed_at: None,
            failure: None,
        },
    };
    let exact = record("key", "expected");
    let foreign = record("foreign", "expected");
    let historical = record("key", "historical");
    let evidence = |record| FirstMessageObservation {
        record,
        computed_digest: Some("fixture-digest"),
    };
    for (erased, prompt, observed, expected) in [
        (false, "expected", Some(evidence(&foreign)), Err(9)),
        (false, "expected", Some(evidence(&exact)), Ok(())),
        (false, "different", Some(evidence(&exact)), Err(9)),
        (true, "", Some(evidence(&historical)), Ok(())),
        (false, "", Some(evidence(&exact)), Err(9)),
        (false, "", None, Ok(())),
        (false, "expected", None, Err(9)),
    ] {
        assert_eq!(
            worker_first_message(erased, prompt, "key", observed, 9),
            expected
        );
    }
    let bad_digest = FirstMessageObservation {
        record: &historical,
        computed_digest: Some("other-digest"),
    };
    assert_eq!(
        worker_first_message(true, "", "key", Some(bad_digest), 9),
        Err(9)
    );
    let mut bad_time = record("key", "expected");
    bad_time.queued_at = "not an instant";
    assert_eq!(
        worker_first_message(false, "expected", "key", Some(evidence(&bad_time)), 9),
        Err(9)
    );
}

#[test]
fn guild_ending_checks_exact_grant_turn_and_timeout() {
    assert!(!guild_open_use_binding("ggr_own", Some("ggr_other")));
    assert!(guild_open_use_binding("ggr_own", Some("ggr_own")));
    assert!(!guild_open_use_binding("ggr_own", None));
    assert_eq!(
        guild_approval_wait(None, None, None),
        GuildApprovalWait::Ignore
    );
    assert_eq!(
        guild_approval_wait(Some(2), Some(3), Some("prior")),
        GuildApprovalWait::Resume("prior")
    );
    assert_eq!(
        guild_approval_wait(Some(2), Some(2), None),
        GuildApprovalWait::Record
    );
    assert_eq!(
        guild_approval_wait(Some(2), Some(2), Some("prior")),
        GuildApprovalWait::Check("prior")
    );
    assert!(guild_approval_overdue(44, 40, 4));
    assert!(!guild_approval_overdue(43, 40, 4));
    assert!(!guild_approval_overdue(39, 40, 1));
    assert!(guild_approval_overdue(39, 40, 0));
    assert!(!guild_approval_overdue(u64::MAX, u64::MAX - 1, 2));
}

#[test]
fn statistics_key_groups_preserve_stored_row_order() {
    use cma_trigger::rules::statistics_key_observations;
    let entries = [
        (None, Some(1)),
        (None, Some(4)),
        (Some("plc_one"), None),
        (Some("plc_one"), Some(2)),
        (Some("plc_one"), Some(5)),
        (Some("plc_two"), None),
        (Some("plc_two"), None),
        (Some("plc_unknown"), Some(0)),
        (Some("plc_unknown"), Some(3)),
    ];
    assert_eq!(
        statistics_key_observations(&entries),
        vec![
            (false, false),
            (true, false),
            (false, false),
            (false, true),
            (true, true),
            (false, false),
            (false, true),
            (false, false),
            (true, false),
        ]
    );
}

#[test]
fn statistics_rows_and_totals_preserve_refusal_order() {
    use cma_trigger::rules::{
        statistics_reconcile_counts, statistics_row_refusal, LaunchCounts, StatisticsRowRefusal,
        StatisticsTotalRefusal,
    };
    let counts = |launches, ready| LaunchCounts { launches, ready };
    assert_eq!(
        statistics_row_refusal(Some("foreign"), counts(2, 1), false, false),
        Some(StatisticsRowRefusal::UnknownPlacement("foreign"))
    );
    assert_eq!(
        statistics_row_refusal(Some("foreign"), counts(2, 1), true, false),
        Some(StatisticsRowRefusal::DuplicatePlacement)
    );
    assert_eq!(
        statistics_row_refusal(None, counts(0, 1), true, false),
        Some(StatisticsRowRefusal::ReadyExceedsLaunches)
    );
    assert_eq!(
        statistics_row_refusal(None, counts(1, 0), true, false),
        Some(StatisticsRowRefusal::DuplicateUnattributed)
    );
    assert_eq!(
        statistics_row_refusal(None, counts(1, 0), false, false),
        None
    );
    assert_eq!(
        statistics_reconcile_counts(counts(1, 1), &[counts(1, 0)]),
        Err(StatisticsTotalRefusal::CounterDrift)
    );
    assert_eq!(
        statistics_reconcile_counts(counts(2, 1), &[counts(1, 0), counts(1, 1)]),
        Ok(())
    );
    assert_eq!(
        statistics_reconcile_counts(counts(0, 0), &[counts(u64::MAX, u64::MAX), counts(1, 1)]),
        Err(StatisticsTotalRefusal::LaunchOverflow)
    );
}

#[test]
fn connection_metadata_and_provider_preserve_scope() {
    use cma_trigger::rules::{
        connection_metadata_rows_valid, handoff_provider_state, HandoffProviderObservation,
    };
    assert!(!connection_metadata_rows_valid(
        &["github"],
        &[("other", true)]
    ));
    assert!(!connection_metadata_rows_valid(
        &["github", "gitlab"],
        &[("github", true), ("github", true)]
    ));
    assert!(!connection_metadata_rows_valid(
        &["github"],
        &[("github", false)]
    ));
    assert!(!connection_metadata_rows_valid(
        &["github"],
        &[("github", true), ("gitlab", true)]
    ));
    assert!(connection_metadata_rows_valid(
        &["github"],
        &[("github", true)]
    ));
    assert!(connection_metadata_rows_valid(&["github"], &[]));
    assert_eq!(
        handoff_provider_state::<u16, u16>(HandoffProviderObservation::Dependency(503), 4),
        Err(503)
    );
    assert_eq!(
        handoff_provider_state::<u16, u16>(HandoffProviderObservation::Missing, 4),
        Ok(4)
    );
    assert_eq!(
        handoff_provider_state::<u16, u16>(HandoffProviderObservation::Refused, 4),
        Ok(4)
    );
    assert_eq!(
        handoff_provider_state::<u16, u16>(HandoffProviderObservation::State(2), 4),
        Ok(2)
    );
}

#[test]
fn guild_run_start_preserves_refusal_and_retry() {
    use cma_trigger::rules::{guild_run_start, GuildRunStart};
    assert_eq!(
        guild_run_start(GuildRunStart::<u16>::NotCovered),
        Err("guild_launch_grant_mismatch")
    );
    assert_eq!(
        guild_run_start(GuildRunStart::<u16>::Expired),
        Err("guild_launch_grant_expired")
    );
    assert_eq!(
        guild_run_start(GuildRunStart::<u16>::TotalLimit),
        Err("guild_launch_total_limit_reached")
    );
    assert_eq!(
        guild_run_start(GuildRunStart::DailyLimit(2400u16)),
        Ok(Some(2400))
    );
    assert_eq!(guild_run_start(GuildRunStart::<u16>::Allowed), Ok(None));
}

#[test]
fn owner_launch_snapshot_requires_exact_id_and_owner() {
    use cma_trigger::rules::owned_launch_snapshot;
    assert!(owned_launch_snapshot("lch_a", "owner", "lch_a", "owner"));
    assert!(!owned_launch_snapshot(
        "lch_a", "owner", "lch_a", "stranger"
    ));
    assert!(!owned_launch_snapshot("lch_a", "owner", "lch_b", "owner"));
}

#[test]
fn guild_stop_causes_preserve_workspace_visibility() {
    use cma_trigger::rules::{guild_stopped_run, GuildStoppedCause::*, GuildStoppedRun::*};
    assert_eq!(guild_stopped_run(Withdrawn, false, true), Silent);
    assert_eq!(
        guild_stopped_run(Withdrawn, true, true),
        GiveBack("workspace_stopped")
    );
    assert_eq!(guild_stopped_run(ApprovalOverdue, false, true), Waiting);
    assert_eq!(
        guild_stopped_run(Unreachable, false, true),
        GiveBack("unreachable")
    );
    assert_eq!(
        guild_stopped_run(Other, false, true),
        GiveBack("grant_ended")
    );
    assert_eq!(guild_stopped_run(Other, false, false), Interrupted);
}

#[test]
fn discovered_workspace_requires_owner_target_and_presence() {
    use cma_sandbox_domain::status::WorkspaceStatus;
    use cma_trigger::rules::{discovered_workspace_target, DiscoveredWorkspaceTarget};
    let target = || DiscoveredWorkspaceTarget {
        owner: "owner",
        sandbox: Some("sbx_a"),
        profile_id: "profile",
        revision: 1,
    };
    let mut foreign = target();
    foreign.owner = "foreign";
    assert!(!discovered_workspace_target(target(), foreign, WorkspaceStatus::Ready));
    assert!(!discovered_workspace_target(target(), target(), WorkspaceStatus::Removed));
    let mut crossed = target();
    crossed.revision = 2;
    assert!(!discovered_workspace_target(target(), crossed, WorkspaceStatus::Ready));
    assert!(discovered_workspace_target(target(), target(), WorkspaceStatus::Ready));
    assert!(discovered_workspace_target(target(), target(), WorkspaceStatus::Removing));
}

#[test]
fn guild_turn_settlement_pins_refusal_and_retry() {
    use cma_trigger::rules::{
        guild_ended_run, guild_refused_run, GuildEndedOutcome, GuildTurnSettlement,
    };
    assert_eq!(
        guild_refused_run("guild_launch_task_rejected", true, true, ("other", true)),
        GuildTurnSettlement::Failed {
            code: "task_rejected",
            again: false
        }
    );
    assert_eq!(
        guild_refused_run("other", true, true, ("other", true)),
        GuildTurnSettlement::GivenBack {
            why: "workspace_stopped",
            counts: false
        }
    );
    assert_eq!(
        guild_refused_run("other", false, true, ("other", true)),
        GuildTurnSettlement::GivenBack {
            why: "not_started",
            counts: false
        }
    );
    assert_eq!(
        guild_refused_run("other", false, false, ("other", true)),
        GuildTurnSettlement::GivenBack {
            why: "other",
            counts: true
        }
    );
    assert_eq!(
        guild_ended_run(GuildEndedOutcome::Completed {
            answer_usable: true
        }),
        GuildTurnSettlement::Finished
    );
    assert_eq!(
        guild_ended_run(GuildEndedOutcome::Completed {
            answer_usable: false
        }),
        GuildTurnSettlement::Failed {
            code: "output_incomplete",
            again: false
        }
    );
    assert_eq!(
        guild_ended_run(GuildEndedOutcome::Failed {
            needs_person: false,
            revoked: true,
            budget_unavailable: false,
            word: Some("authority_revoked")
        }),
        GuildTurnSettlement::Failed {
            code: "authority_revoked",
            again: false
        }
    );
    assert_eq!(
        guild_ended_run(GuildEndedOutcome::Failed {
            needs_person: false,
            revoked: false,
            budget_unavailable: true,
            word: Some("budget_unavailable")
        }),
        GuildTurnSettlement::Failed {
            code: "turn_failed",
            again: true
        }
    );
}

#[test]
fn worker_agent_wait_needs_an_assignment_without_a_retained_effect() {
    assert_eq!(
        worker_agent_wait_target(true, Some(("agt_here", true))),
        None
    );
    assert_eq!(worker_agent_wait_target(false, None::<(&str, bool)>), None);
    assert_eq!(
        worker_agent_wait_target(false, Some(("agt_here", true))),
        Some(("agt_here", true))
    );
    assert_eq!(
        worker_agent_wait_target(false, Some(("agt_new", false))),
        Some(("agt_new", false))
    );
}

#[test]
fn worker_agent_wait_preserves_readiness_and_terminal_order() {
    use cma_sandbox_domain::status::AgentStatus::*;
    use AgentWaitAction::*;

    for (status, before_ready, after_ready) in [
        (Starting, Defer, Defer),
        (Ready, RecordReady, RecordReady),
        (Working, RecordReady, RecordReady),
        (WaitingApproval, RecordReady, RecordReady),
        (Paused, Defer, Defer),
        (Stopping, Defer, Defer),
        (Stopped, FailTerminal, RecordReady),
        (Restarting, Defer, Defer),
        (Deleting, Defer, Defer),
        (Deleted, FailTerminal, RecordReady),
        (Failed, FailTerminal, FailTerminal),
    ] {
        assert_eq!(worker_agent_wait_action(status, None), before_ready);
        assert_eq!(
            worker_agent_wait_action(status, Some("2026-09-05T00:00:00Z")),
            after_ready
        );
    }
}

#[test]
fn worker_agent_effect_requires_the_exact_origin_launch() {
    assert!(!worker_agent_effect_reused(Some("lch_here"), "lch_here"));
    assert!(worker_agent_effect_reused(
        Some("lch_here-more"),
        "lch_here"
    ));
    assert!(worker_agent_effect_reused(Some("lch_other"), "lch_here"));
    assert!(worker_agent_effect_reused(None, "lch_here"));
}

#[test]
fn worker_previous_message_requires_unbound_custody() {
    use cma_sandbox_domain::first_message_shape::FirstMessageDelivery::{Completed, Queued};

    assert!(worker_agent_existing_conversation(true, false, false));
    assert!(!worker_agent_existing_conversation(false, false, false));
    assert!(!worker_agent_existing_conversation(true, true, false));
    assert!(!worker_agent_existing_conversation(true, false, true));

    assert!(worker_agent_previous_message(Queued, false));
    assert!(!worker_agent_previous_message(Queued, true));
    assert!(!worker_agent_previous_message(Completed, false));
}

#[test]
fn worker_previous_message_requires_another_known_launch() {
    assert!(!worker_agent_previous_origin(None, "lch_here"));
    assert!(!worker_agent_previous_origin(Some("lch_here"), "lch_here"));
    assert!(worker_agent_previous_origin(Some("lch_before"), "lch_here"));
}

#[test]
fn worker_agent_readiness_requires_retained_evidence() {
    use cma_sandbox_domain::status::AgentStatus::*;

    for (status, needs_stamp) in [
        (Starting, false),
        (Ready, true),
        (Working, true),
        (WaitingApproval, true),
        (Paused, true),
        (Stopping, false),
        (Stopped, false),
        (Restarting, false),
        (Deleting, false),
        (Deleted, false),
        (Failed, false),
    ] {
        assert_eq!(worker_agent_readiness_evidence(status, None), !needs_stamp);
        assert!(worker_agent_readiness_evidence(status, Some("retained")));
    }
}

#[test]
fn worker_legacy_refusal_requires_a_failed_zero_attempt_record() {
    use cma_sandbox_domain::first_message_shape::FirstMessageDelivery::{
        Completed, Failed, Queued,
    };

    assert!(worker_legacy_pre_dispatch_failure(false, Queued, Failed, 0));
    assert!(!worker_legacy_pre_dispatch_failure(
        false, Queued, Failed, 1
    ));
    assert!(!worker_legacy_pre_dispatch_failure(true, Queued, Failed, 0));
    assert!(!worker_legacy_pre_dispatch_failure(
        false, Completed, Failed, 0
    ));
    assert!(!worker_legacy_pre_dispatch_failure(
        false, Queued, Completed, 0
    ));
}

#[test]
fn worker_origin_text_uses_utf8_width_and_rejects_blank_or_control_text() {
    let last = "é".repeat(64);
    let first_too_long = format!("{last}a");
    assert!(worker_origin_text_allowed(&last));
    assert!(worker_origin_text_allowed(" retained "));
    for invalid in [
        "",
        "\u{2000}",
        "key\u{0080}",
        "\tkey",
        first_too_long.as_str(),
    ] {
        assert!(!worker_origin_text_allowed(invalid), "{invalid:?}");
        assert!(!worker_agent_origin(
            Some(("trigger", invalid)),
            true,
            "trigger",
            "this"
        ));
        assert!(!worker_ready_agent_origin(
            false,
            Some(("trigger", invalid)),
            "trigger"
        ));
        assert!(worker_ready_agent_origin(
            true,
            Some(("trigger", invalid)),
            "trigger"
        ));
        assert_eq!(
            agent_creation_namespace(AgentCreationKind::Lifecycle(invalid), b"lifecycle:key"),
            None
        );
    }
    assert!(worker_agent_origin(
        Some(("trigger", &last)),
        true,
        "trigger",
        "this"
    ));
    assert!(worker_ready_agent_origin(
        false,
        Some(("trigger", &last)),
        "trigger"
    ));
    assert!(
        worker_agent_origin(Some(("trigger", "")), false, "trigger", ""),
        "created Agents retain the exact matching-ID decision"
    );
}

#[test]
fn worker_agent_readback_preserves_each_outcome() {
    assert_eq!(
        worker_agent_readback(Ok(Some("agt_here")), "missing"),
        Ok("agt_here")
    );
    assert_eq!(
        worker_agent_readback(Ok(None::<&str>), "missing"),
        Err("missing")
    );
    assert_eq!(
        worker_agent_readback(Err::<Option<&str>, _>("driver"), "missing"),
        Err("driver")
    );
}

#[test]
fn worker_completion_requires_stopped_or_deleted_agent() {
    use cma_sandbox_domain::status::AgentStatus::*;

    assert!(worker_agent_completion(Stopped));
    assert!(worker_agent_completion(Deleted));
    for status in [
        Starting,
        Ready,
        Working,
        WaitingApproval,
        Paused,
        Stopping,
        Restarting,
        Deleting,
        Failed,
    ] {
        assert!(!worker_agent_completion(status));
    }
}

#[test]
fn worker_ready_message_keeps_valid_observations_unless_existing() {
    use cma_sandbox_domain::first_message_shape::FirstMessageDelivery::{Completed, Queued};

    assert_eq!(
        worker_ready_message(true, Completed, Ok::<_, u8>(Some(8))),
        Ok(None)
    );
    assert_eq!(
        worker_ready_message(true, Queued, Ok::<_, u8>(Some(8))),
        Ok(Some(8))
    );
    assert_eq!(
        worker_ready_message(true, Queued, Err::<Option<u32>, _>(93)),
        Ok(None)
    );
    assert_eq!(
        worker_ready_message(false, Completed, Err::<Option<u32>, _>(93)),
        Err(93)
    );
    assert_eq!(
        worker_ready_message(false, Completed, Ok::<_, u8>(Some(8))),
        Ok(Some(8))
    );
}

#[test]
fn worker_creation_key_matches_the_entire_namespace_and_suffix() {
    assert!(agent_creation_key_parts_match(
        b"manual:agt_a",
        b"manual:",
        Some(b"agt_a")
    ));
    assert!(agent_creation_key_parts_match(
        b"workspace-profile:wks_a:3",
        b"workspace-profile:",
        Some(b"wks_a:3")
    ));
    assert!(!agent_creation_key_parts_match(
        b"manual:agt_a.more",
        b"manual:",
        Some(b"agt_a")
    ));
    assert!(!agent_creation_key_parts_match(
        b"manual:agt_b",
        b"manual:",
        Some(b"agt_a")
    ));
    assert!(!agent_creation_key_parts_match(
        b"trigger:agt_a",
        b"manual:",
        Some(b"agt_a")
    ));
    assert!(!agent_creation_key_parts_match(
        b"m",
        b"manual:",
        Some(b"agt_a")
    ));
    assert!(!agent_creation_key_parts_match(
        b"manual:agt_a",
        b"manual:",
        None
    ));
}

#[test]
fn worker_message_command_needs_the_exact_recorded_binding() {
    let expected = || FirstMessageCommandEvidence {
        launch: Some("lch_here"),
        agent: "agt_here",
        command: "cmd_here",
        response: Some("rsp_here"),
    };
    assert!(!worker_required_message_binding(expected(), None));
    assert!(worker_required_message_binding(
        expected(),
        Some(expected())
    ));
    assert!(!worker_required_message_binding(
        expected(),
        Some(FirstMessageCommandEvidence {
            response: None,
            ..expected()
        }),
    ));
    assert!(!worker_required_message_binding(
        expected(),
        Some(FirstMessageCommandEvidence {
            launch: Some("lch_previous"),
            ..expected()
        }),
    ));
}

#[test]
fn worker_agent_creation_route_requires_recovery_only_after_erasure() {
    use cma_trigger::rules::AgentCreationRoute::{Ordinary, RecoverRetained};

    assert_eq!(worker_agent_creation_route(true), RecoverRetained);
    assert_eq!(worker_agent_creation_route(false), Ordinary);
}

#[test]
fn worker_agent_creation_requires_the_resolved_workspace() {
    assert_eq!(worker_agent_creation_target(true, Some("wks_here")), None);
    assert_eq!(
        worker_agent_creation_target(false, Some("wks_here")),
        Some("wks_here")
    );
    assert_eq!(worker_agent_creation_target(false, None::<&str>), None);
}

#[test]
fn worker_agent_creation_preserves_message_and_reuse_policy() {
    assert_eq!(
        worker_agent_creation_inputs(RepeatPolicy::Ask, "send this"),
        (Some("send this"), false)
    );
    assert_eq!(
        worker_agent_creation_inputs(RepeatPolicy::ResumeExisting, ""),
        (None, true)
    );
    assert_eq!(
        worker_agent_creation_inputs(RepeatPolicy::AlwaysNew, " "),
        (Some(" "), false)
    );
}

#[test]
fn worker_agent_profile_preserves_settings_and_ordered_skills() {
    let mut expected = AgentProfileContentView {
        pin: LaunchProfilePin {
            id: "agp_worker",
            revision: 4,
            digest: "profile-digest",
        },
        isolated_agent: false,
        model: Some("codex"),
        thinking_effort: 2,
        permission_level: 0,
        skills: vec![(0, "skill_1", None), (0, "skill_2", Some("1"))],
        system_prompt: "inspect",
    };
    let mut observed = AgentProfileContentView {
        pin: LaunchProfilePin {
            id: "agp_worker",
            revision: 4,
            digest: "profile-digest",
        },
        isolated_agent: false,
        model: Some("codex"),
        thinking_effort: 2,
        permission_level: 0,
        skills: vec![(0, "skill_1", None), (0, "skill_2", Some("1"))],
        system_prompt: "inspect",
    };
    assert!(worker_agent_profile_matches(&expected, &observed));
    observed.pin.revision = 5;
    assert!(!worker_agent_profile_matches(&expected, &observed));
    observed.pin.revision = 4;
    observed.permission_level = 1;
    assert!(!worker_agent_profile_matches(&expected, &observed));
    observed.permission_level = 0;
    observed.skills.swap(0, 1);
    assert!(!worker_agent_profile_matches(&expected, &observed));
    observed.skills.swap(0, 1);
    observed.skills[0].2 = Some("");
    assert!(!worker_agent_profile_matches(&expected, &observed));
    expected.skills[0].2 = Some("");
    assert!(worker_agent_profile_matches(&expected, &observed));
}

#[test]
fn worker_agent_finish_uses_the_original_state_and_agent() {
    assert_eq!(
        worker_agent_finish_action(AgentFinishState::Ready, Some("agt_here")),
        AgentFinishAction::Observe("agt_here")
    );
    assert_eq!(
        worker_agent_finish_action(AgentFinishState::Ready, None::<&str>),
        AgentFinishAction::Defer
    );
    assert_eq!(
        worker_agent_finish_action(AgentFinishState::Other, Some("agt_here")),
        AgentFinishAction::Refuse
    );
    assert_eq!(
        worker_agent_finish_action(AgentFinishState::MessagePending, Some("agt_here")),
        AgentFinishAction::FinishMessage
    );
}

#[test]
fn worker_existing_ready_requires_no_record() {
    assert!(worker_record_existing_ready(true, &None::<u64>));
    assert!(!worker_record_existing_ready(true, &Some(44u64)));
    assert!(!worker_record_existing_ready(false, &None::<u64>));
}

#[test]
fn worker_message_observation_requires_a_successful_record() {
    assert_eq!(
        worker_message_observation(Ok::<_, u8>(Some("receipt-23"))),
        Some("receipt-23")
    );
    assert_eq!(
        worker_message_observation(Ok::<Option<&str>, u8>(None)),
        None
    );
    assert_eq!(worker_message_observation(Err::<Option<&str>, _>(38)), None);
}

#[test]
fn worker_legacy_refusal_keeps_binding_validation() {
    assert_eq!(
        worker_legacy_message_refusal(
            Some(Ok::<(), u8>(())),
            "first_message_failed",
            "launch_first_message_invalid"
        ),
        (true, "first_message_failed")
    );
    assert_eq!(
        worker_legacy_message_refusal(
            Some(Err(2u8)),
            "first_message_failed",
            "launch_first_message_invalid"
        ),
        (false, "launch_first_message_invalid")
    );
    assert_eq!(
        worker_legacy_message_refusal(
            None::<Result<(), u8>>,
            "first_message_failed",
            "launch_first_message_invalid"
        ),
        (false, "launch_first_message_invalid")
    );
}

#[tokio::test]
async fn quiet_access_grant_requires_active_sandbox_and_ready_connections() {
    use cma_sandbox_domain::status::SandboxStatus;
    use cma_trigger::waiting_quiet::schedule;
    use layer2_core::sandbox::agent_access::AgentAccessError;
    use std::cell::RefCell;

    let lease = 61u64;
    let trace = RefCell::new(Vec::new());
    let cases = [
        (
            None,
            SandboxStatus::Paused,
            Ok(true),
            Err(AgentAccessError::Conflict),
            0,
        ),
        (
            None,
            SandboxStatus::Active,
            Ok(true),
            Err(AgentAccessError::Conflict),
            0,
        ),
        (Some(&lease), SandboxStatus::Paused, Ok(true), Ok(()), 0),
        (Some(&lease), SandboxStatus::Pausing, Ok(true), Ok(()), 0),
        (Some(&lease), SandboxStatus::Reviving, Ok(true), Ok(()), 0),
        (Some(&lease), SandboxStatus::Active, Ok(false), Ok(()), 1),
        (
            Some(&lease),
            SandboxStatus::Active,
            Err(AgentAccessError::CatalogChanged),
            Err(AgentAccessError::CatalogChanged),
            1,
        ),
        (
            Some(&lease),
            SandboxStatus::Active,
            Ok(true),
            Err(AgentAccessError::Forbidden),
            2,
        ),
    ];
    for (retained, status, readiness, expected, calls) in cases {
        trace.borrow_mut().clear();
        let result = schedule(
            retained,
            status,
            async {
                trace.borrow_mut().push("readiness");
                readiness
            },
            async |observed| {
                assert!(std::ptr::eq(observed, &lease));
                trace.borrow_mut().push("grant");
                Err::<(), _>(AgentAccessError::Forbidden)
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(trace.borrow().as_slice(), &["readiness", "grant"][..calls]);
    }
}
