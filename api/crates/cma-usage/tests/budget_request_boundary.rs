use cma_sandbox_domain::status::AgentStatus;
use cma_usage::{budget::RequestModelPolicy, budget_request_rules::*};

#[test]
fn request_identity_and_keys_use_original_coordinates() {
    assert!(request_id_admitted(7, b"request-7:key_2"));
    assert!(request_id_admitted(7, &[b'a'; 160]));
    assert!(!request_id_admitted(7, &[b'a'; 161]));
    assert!(!request_id_admitted(0, b"request"));
    assert!(!request_id_admitted(7, b""));
    assert!(!request_id_admitted(7, b"request/other"));
    assert!(!request_id_admitted(7, "request-é".as_bytes()));
    assert!(request_hold_available::<u8>(None));
    assert!(!request_hold_available(Some(&7)));
    assert_eq!(
        request_budget_key(RequestKeyKind::Hold, "agent", "7:key"),
        "request:agent:7:key"
    );
    assert_eq!(
        request_budget_key(RequestKeyKind::Turn, "agent", "7"),
        "request-turn:agent:7"
    );
}

#[test]
fn request_authority_requires_the_original_agent_and_parent() {
    assert!(request_source_allowed(AgentStatus::Deleting, 7, 7));
    assert!(!request_source_allowed(AgentStatus::Deleted, 7, 7));
    assert!(!request_source_allowed(AgentStatus::Ready, 8, 7));
    let models = ["model-a", "model-b", "model-b"].map(|model| RequestModelPolicy {
        model: model.into(),
        input_overhead_tokens: 11,
    });
    assert_eq!(request_model_index(&models, "model-b"), Some(1));
    assert_eq!(request_model_index(&models, "model-c"), None);
    let authority = || RequestParentAuthority {
        agent: "agent",
        owner: "owner",
        turn: 7,
        input_units: 3,
        output_units: 5,
        timezone: "UTC",
    };
    let parent = || RequestParentEvidence {
        agent: "agent",
        owner: "owner",
        turn: Some(7),
        settled: true,
        input_units: 3,
        output_units: 5,
        timezone: "UTC",
    };
    assert!(request_parent_allowed(parent(), authority()));
    assert!(!request_parent_allowed(
        RequestParentEvidence {
            settled: false,
            ..parent()
        },
        authority()
    ));
    assert!(!request_parent_allowed(
        RequestParentEvidence {
            timezone: "EST",
            ..parent()
        },
        authority()
    ));
    assert!(!request_parent_allowed(
        RequestParentEvidence {
            owner: "other",
            ..parent()
        },
        authority()
    ));
    assert!(matches!(
        request_owner_plan::<u8>(None),
        RequestOwnerPlan::Unbudgeted
    ));
    assert!(matches!(
        request_owner_plan(Some(29)),
        RequestOwnerPlan::Budgeted(29)
    ));
}

#[test]
fn request_admission_preserves_spend_and_call_precedence() {
    let spend = || RequestSpendEvidence {
        bound_violated: false,
        final_usage_known: false,
        parent_observed: 1,
        parent_reserved: 20,
        spent: 7,
        reserved: 2,
        current_limit: 31,
        parent_limit: 100,
        liability: 3,
    };
    assert!(matches!(
        request_spend_plan(spend()),
        RequestBudgetPlan::Exhausted
    ));
    assert!(matches!(
        request_spend_plan(RequestSpendEvidence {
            final_usage_known: true,
            ..spend()
        }),
        RequestBudgetPlan::Allow(5)
    ));
    assert!(matches!(
        request_spend_plan(RequestSpendEvidence {
            reserved: u64::MAX,
            ..spend()
        }),
        RequestBudgetPlan::Unavailable
    ));
    assert!(matches!(
        request_call_plan(None, 0, 9, 9),
        RequestBudgetPlan::Unavailable
    ));
    assert!(matches!(
        request_call_plan(Some(7), 1, 9, 10),
        RequestBudgetPlan::Allow(2)
    ));
    assert!(matches!(
        request_call_plan(Some(7), 1, 9, 8),
        RequestBudgetPlan::Exhausted
    ));
    assert_eq!(request_input_bound(13, 29), Some(42));
    assert_eq!(request_input_bound(u64::MAX, 1), None);
}

#[test]
fn settlement_matches_the_hold_and_original_usage() {
    let hold = || RequestHoldEvidence {
        agent: "agent",
        turn: 7,
        request_id: "r",
        model: "m",
        input_bytes: 11,
        max_output_tokens: 17,
        fingerprint: "original",
        input_tokens_bound: 13,
    };
    assert!(matches!(
        request_settlement_plan(hold(), hold(), None, (3, 7)),
        RequestSettlementPlan::Apply
    ));
    assert!(matches!(
        request_settlement_plan(hold(), hold(), Some((3, 7)), (3, 7)),
        RequestSettlementPlan::Replay
    ));
    assert!(matches!(
        request_settlement_plan(hold(), hold(), Some((3, 7)), (3, 8)),
        RequestSettlementPlan::Unavailable
    ));
    assert!(matches!(
        request_settlement_plan(
            hold(),
            RequestHoldEvidence {
                fingerprint: "different",
                ..hold()
            },
            Some((3, 7)),
            (3, 7)
        ),
        RequestSettlementPlan::Unavailable
    ));
    assert!(request_owner_prices_match(Some([3, 5]), 3, 5));
    assert!(!request_owner_prices_match(Some([3, 5]), 3, 7));
    assert!(!request_owner_prices_match(None, 3, 5));
}

#[test]
fn settlement_balances_keep_the_original_debit_and_signed_bounds() {
    let before = || RequestSettlementBalances {
        owner_reserved: 50,
        owner_spent: 51,
        turn_reserved: 20,
        turn_spent: 19,
        bound_violated: false,
    };
    let amount = || RequestSettlementAmount {
        release: 17,
        debit: 13,
        observed_input: 4,
        observed_output: 11,
        input_bound: 4,
        output_bound: 10,
    };
    let exact = request_settlement_balances(before(), amount()).unwrap();
    assert_eq!((exact.owner_reserved, exact.owner_spent), (33, 64));
    assert_eq!((exact.turn_reserved, exact.turn_spent), (3, 32));
    assert!(exact.bound_violated);
    assert!(request_settlement_balances(
        RequestSettlementBalances {
            turn_reserved: 16,
            ..before()
        },
        amount(),
    )
    .is_none());
    assert!(request_settlement_balances(
        RequestSettlementBalances {
            owner_spent: i64::MAX as u64 - 12,
            ..before()
        },
        amount(),
    )
    .is_none());
    let at_limit = request_settlement_balances(
        RequestSettlementBalances {
            owner_spent: i64::MAX as u64 - 13,
            ..before()
        },
        amount(),
    )
    .unwrap();
    assert_eq!(at_limit.owner_spent, i64::MAX as u64);
}

#[cfg(feature = "reporting")]
mod mongo {
    use cma_types::{AgentId, SubjectId};
    use cma_usage::budget::{
        BudgetError, BudgetPolicy, ModelRequest, OwnerBudget, RequestHold, RequestScope,
        RequestUsage, TurnReservation,
    };
    use cma_usage::budget_counter_accounting::Charge;
    use cma_usage::budget_counter_rules::BudgetCounterChange;
    use cma_usage::budget_parent::{self, TurnRecord};
    use cma_usage::budget_requests::{
        request_transaction, reserve, settle, RequestAgentEvidence, RequestBudgetCodec,
        RequestBudgetRow, RequestBudgetTransaction, RequestReserveCollections, RequestReservePorts,
        RequestSettlementPorts, RequestTransactionFailure,
    };
    use cma_usage::budget_transition_rules::BudgetTransitionCommit;
    use mongodb::{
        bson::{doc, Document},
        Client, ClientSession, Collection,
    };
    use serde::de::DeserializeOwned;

    use super::{AgentStatus, RequestModelPolicy};

    const NOW: u64 = 1_780_000_000;
    const OWNER_KEY: &str = "owner:synthetic-owner";
    const HOLD_KEY: &str = "request:synthetic-agent:one";
    const TURN_KEY: &str = "request-turn:synthetic-agent:7";
    const PLATFORM_KEY: &str = "synthetic-platform";

    struct AgentFixture {
        id: AgentId,
        owner: SubjectId,
    }

    struct Fixture {
        rows: Collection<Document>,
        agents: Collection<Document>,
        settings: Collection<Document>,
        policy: BudgetPolicy,
    }

    fn policy() -> BudgetPolicy {
        BudgetPolicy {
            owner_day_limit: 1000,
            turn_limit: 200,
            max_calls_per_turn: 8,
            day_timezone: "UTC".into(),
            input_token_units: 3,
            output_token_units: 5,
            max_unobserved_units: 10,
            usage_timeout_seconds: 60,
        }
    }

    fn decode<T: DeserializeOwned>(row: &Document) -> Result<T, BudgetError> {
        let content = row.get_document("record").unwrap().clone();
        Ok(mongodb::bson::deserialize_from_document(content).unwrap())
    }

    fn codec() -> RequestBudgetCodec<BudgetError> {
        RequestBudgetCodec {
            decode_hold: decode,
            decode_turn: decode,
            decode_owner: decode,
            owner_key: |owner| format!("owner:{owner}"),
            budget_error: |error| error,
            driver_error: |error| panic!("unexpected test database error: {error}"),
        }
    }

    async fn save(
        rows: &Collection<Document>,
        key: &str,
        row: RequestBudgetRow<'_>,
        session: &mut ClientSession,
    ) -> Result<(), BudgetError> {
        let record = match row {
            RequestBudgetRow::Owner(value) => mongodb::bson::serialize_to_bson(value),
            RequestBudgetRow::Turn(value) => mongodb::bson::serialize_to_bson(value),
            RequestBudgetRow::Hold(value) => mongodb::bson::serialize_to_bson(value),
        }
        .unwrap();
        rows.replace_one(doc! {"_id": key}, doc! {"_id": key, "record": record})
            .upsert(true)
            .session(session)
            .await
            .unwrap();
        Ok(())
    }

    async fn reserve_in(
        fixture: &Fixture,
        scope: &RequestScope,
        request: &ModelRequest,
        session: &mut ClientSession,
    ) -> Result<Option<RequestHold>, RequestTransactionFailure> {
        reserve(
            RequestReserveCollections {
                rows: &fixture.rows,
                agents: &fixture.agents,
                settings: &fixture.settings,
            },
            scope,
            request,
            session,
            RequestReservePorts {
                context: fixture,
                decode_agent: |row| {
                    Ok(AgentFixture {
                        id: AgentId(row.get_str("_id").unwrap().into()),
                        owner: SubjectId::new(row.get_str("owner").unwrap()),
                    })
                },
                agent_evidence: |agent: &AgentFixture| RequestAgentEvidence {
                    id: &agent.id,
                    owner: &agent.owner,
                    status: AgentStatus::Ready,
                    last_sequence: 7,
                },
                decode_models: |row| Ok(vec![decode::<RequestModelPolicy>(row)?]),
                decode_parent: decode,
                snapshot: |fixture, _, _| Box::pin(async move { Ok(Some(fixture.policy.clone())) }),
                unbudgeted: |_, _, _, _| {
                    Box::pin(async { panic!("the fixture has an owner budget") })
                },
                read_owner: |fixture, _, _, _, session| {
                    Box::pin(async move {
                        Ok(fixture
                            .rows
                            .find_one(doc! {"_id": OWNER_KEY})
                            .session(session)
                            .await
                            .unwrap()
                            .as_ref()
                            .map(decode)
                            .transpose()?
                            .unwrap_or_default())
                    })
                },
                admit_liability: |fixture, _, _, held, _, session| {
                    Box::pin(async move {
                        fixture
                            .rows
                            .update_one(
                                doc! {"_id": PLATFORM_KEY},
                                doc! {"$inc": {"held": i64::try_from(held).unwrap()}},
                            )
                            .session(session)
                            .await
                            .unwrap();
                        Ok(Some(Charge {
                            start: 1230,
                            shard: Some(7),
                        }))
                    })
                },
                save: |fixture, key, row, session| Box::pin(save(&fixture.rows, key, row, session)),
                now: |_| Ok(NOW),
                codec: codec(),
                policy: |snapshot: &Option<BudgetPolicy>| snapshot.as_ref(),
            },
        )
        .await
        .map_err(RequestTransactionFailure::Refused)
    }

    async fn settle_in(
        fixture: &Fixture,
        hold: &RequestHold,
        usage: RequestUsage,
        session: &mut ClientSession,
    ) -> Result<(), RequestTransactionFailure> {
        settle(
            &fixture.rows,
            hold,
            usage,
            session,
            RequestSettlementPorts {
                context: fixture,
                mirror: |fixture, period, shard, change: BudgetCounterChange, session| {
                    Box::pin(async move {
                        assert_eq!((period, shard, change.retained), (Some(1230), Some(7), 0));
                        fixture
                            .rows
                            .update_one(
                                doc! {"_id": PLATFORM_KEY},
                                doc! {"$inc": {
                                    "held": -i64::try_from(change.released).unwrap(),
                                    "spent": i64::try_from(change.debit).unwrap(),
                                    "settlements": 1_i64,
                                }},
                            )
                            .session(session)
                            .await
                            .unwrap();
                        Ok(())
                    })
                },
                save: |fixture, key, row, session| Box::pin(save(&fixture.rows, key, row, session)),
                now: |_| Ok(NOW),
                codec: codec(),
            },
        )
        .await
        .map_err(RequestTransactionFailure::Refused)
    }

    async fn reserve_request(
        client: &Client,
        fixture: &Fixture,
        scope: &RequestScope,
        request: &ModelRequest,
        lose_reply: bool,
    ) -> Result<Option<RequestHold>, BudgetError> {
        request_transaction(
            client,
            &(fixture, scope, request),
            2,
            RequestBudgetTransaction {
                backoff: async |_| {},
                start: async |session: &mut ClientSession| session.start_transaction().await,
                commit: async |session: &mut ClientSession| {
                    session.commit_transaction().await.unwrap();
                    if lose_reply {
                        BudgetTransitionCommit::Unknown
                    } else {
                        BudgetTransitionCommit::Committed
                    }
                },
                abort: async |session: &mut ClientSession| session.abort_transaction().await,
            },
            |&(fixture, scope, request), session| {
                Box::pin(reserve_in(fixture, scope, request, session))
            },
        )
        .await
    }

    async fn settle_request(
        client: &Client,
        fixture: &Fixture,
        hold: &RequestHold,
        usage: RequestUsage,
    ) -> Result<(), BudgetError> {
        request_transaction(
            client,
            &(fixture, hold, usage),
            2,
            RequestBudgetTransaction {
                backoff: async |_| {},
                start: async |session: &mut ClientSession| session.start_transaction().await,
                commit: async |session: &mut ClientSession| {
                    session.commit_transaction().await.unwrap();
                    BudgetTransitionCommit::Committed
                },
                abort: async |session: &mut ClientSession| session.abort_transaction().await,
            },
            |&(fixture, hold, usage), session| Box::pin(settle_in(fixture, hold, usage, session)),
        )
        .await
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
    async fn lost_request_commit_reply_and_settlement_replay_keep_single_liability() {
        let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let database =
            client.database(&format!("budget_request_{}", uuid::Uuid::new_v4().simple()));
        let fixture = Fixture {
            rows: database.collection("budget"),
            agents: database.collection("agents"),
            settings: database.collection("settings"),
            policy: policy(),
        };
        let agent = AgentId("synthetic-agent".into());
        let owner = SubjectId::new("synthetic-owner");
        fixture
            .agents
            .insert_one(doc! {"_id": agent.as_str(), "owner": owner.as_str()})
            .await
            .unwrap();
        fixture
            .settings
            .insert_one(doc! {
                "_id": "platform",
                "record": mongodb::bson::serialize_to_bson(&RequestModelPolicy {
                    model: "synthetic-model".into(),
                    input_overhead_tokens: 2,
                }).unwrap(),
            })
            .await
            .unwrap();
        let mut reservation = TurnReservation::new(fixture.policy.clone(), NOW);
        reservation.settled = true;
        reservation.final_usage_known = true;
        reservation.observed = 2;
        reservation.final_model_calls = Some(1);
        let parent = TurnRecord {
            owner,
            agent_id: agent.clone(),
            turn_sequence: Some(7),
            runtime_generation: None,
            reservation,
            period_start: None,
            period_shard: None,
            certification: None,
        };
        fixture
            .rows
            .insert_many([
                doc! {"_id": budget_parent::turn_key(&agent, 7),
                "record": mongodb::bson::serialize_to_bson(&parent).unwrap()},
                doc! {"_id": PLATFORM_KEY, "held": 0_i64, "spent": 0_i64, "settlements": 0_i64},
            ])
            .await
            .unwrap();

        let scope = RequestScope {
            agent_id: agent,
            turn_sequence: 7,
            request_id: "one".into(),
        };
        let request = ModelRequest {
            model: "synthetic-model".into(),
            input_bytes: 8,
            max_output_tokens: 3,
            fingerprint: "0".repeat(64),
        };
        let unavailable = Err(BudgetError::Unavailable);
        assert_eq!(
            reserve_request(&client, &fixture, &scope, &request, true).await,
            unavailable
        );
        assert_eq!(
            reserve_request(&client, &fixture, &scope, &request, false).await,
            unavailable
        );

        let pending = fixture
            .rows
            .find_one(doc! {"_id": HOLD_KEY})
            .await
            .unwrap()
            .unwrap();
        let hold: RequestHold = mongodb::bson::deserialize_from_document(
            pending
                .get_document("record")
                .unwrap()
                .get_document("hold")
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert_eq!(hold.input_tokens_bound, 10);
        let mut changed = hold.clone();
        changed.request.max_output_tokens += 1;
        let usage = RequestUsage {
            input_tokens: 7,
            output_tokens: 2,
        };
        assert_eq!(
            settle_request(&client, &fixture, &changed, usage).await,
            Err(BudgetError::Unavailable)
        );
        let pending_owner = fixture
            .rows
            .find_one(doc! {"_id": OWNER_KEY})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(decode::<OwnerBudget>(&pending_owner).unwrap().reserved, 45);

        assert_eq!(
            settle_request(&client, &fixture, &hold, usage).await,
            Ok(())
        );
        let first = fixture
            .rows
            .find_one(doc! {"_id": HOLD_KEY})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            settle_request(&client, &fixture, &hold, usage).await,
            Ok(())
        );
        let second = fixture
            .rows
            .find_one(doc! {"_id": HOLD_KEY})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            settle_request(
                &client,
                &fixture,
                &hold,
                RequestUsage {
                    output_tokens: 3,
                    ..usage
                }
            )
            .await,
            Err(BudgetError::Unavailable)
        );
        let platform = fixture
            .rows
            .find_one(doc! {"_id": PLATFORM_KEY})
            .await
            .unwrap()
            .unwrap();
        let turn = fixture
            .rows
            .find_one(doc! {"_id": TURN_KEY})
            .await
            .unwrap()
            .unwrap();
        let owner = fixture
            .rows
            .find_one(doc! {"_id": OWNER_KEY})
            .await
            .unwrap()
            .unwrap();
        database.drop().await.unwrap();

        assert_eq!(first, second);
        assert_eq!(platform.get_i64("held").unwrap(), 0);
        assert_eq!(platform.get_i64("spent").unwrap(), 31);
        assert_eq!(platform.get_i64("settlements").unwrap(), 1);
        let owner = decode::<OwnerBudget>(&owner).unwrap();
        assert_eq!((owner.reserved, owner.spent), (0, 31));
        let turn = turn.get_document("record").unwrap();
        assert_eq!(turn.get_i64("calls").unwrap(), 1);
        assert_eq!(turn.get_i64("reserved").unwrap(), 0);
        assert_eq!(turn.get_i64("spent").unwrap(), 31);
    }
}
