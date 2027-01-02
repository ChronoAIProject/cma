use cma_usage::budget::parent_certification::{debit_correction, pending_liability};
use cma_types::{AgentId, SubjectId};
use cma_usage::{
    budget::{BudgetError, BudgetPolicy, TurnReservation},
    budget_parent::{self, TurnRecord},
};
use mongodb::bson::{doc, Bson, Document};

fn read_canonical_parent(document: &Document) -> Result<TurnRecord, BudgetError> {
    budget_parent::read_canonical_parent(document, |document| {
        match document.get("document_schema_version") {
            Some(Bson::Int32(1) | Bson::Int64(1)) => {}
            _ => return Err("unexpected schema".into()),
        }
        let record = document.get("record").cloned().ok_or("missing record")?;
        mongodb::bson::deserialize_from_bson(record).map_err(|error| error.to_string())
    })
}

fn parent(version: i64, extra_receipt: Document) -> Document {
    let mut receipt = doc! {
        "producer": "fixture-producer",
        "id": "fixture-receipt",
        "digest": "a".repeat(64),
        "owner": "fixture-owner",
        "agent_id": "fixture-agent",
        "turn_sequence": 2_i64,
        "runtime_generation": 3_i64,
        "input_tokens": 7_i64,
        "output_tokens": 4_i64,
        "model_calls": 1_i64,
    };
    receipt.extend(extra_receipt);
    let certification = if version == 1 {
        doc! {"version": version, "receipt": receipt, "outcome": {"state": "pending_terminal"}}
    } else {
        doc! {
            "version": version, "cohort": "fixture-cohort", "scope": "main_execution",
            "outcome": {"state": "pending_terminal", "receipt": receipt},
        }
    };
    let owner = SubjectId::new("fixture-owner");
    let agent_id = AgentId("fixture-agent".into());
    let parent = TurnRecord {
        owner,
        agent_id,
        turn_sequence: Some(2),
        runtime_generation: Some(3),
        reservation: TurnReservation::new(
            BudgetPolicy {
                owner_day_limit: 1000,
                turn_limit: 100,
                max_calls_per_turn: 4,
                day_timezone: "UTC".into(),
                input_token_units: 2,
                output_token_units: 3,
                max_unobserved_units: 1,
                usage_timeout_seconds: 30,
            },
            0,
        ),
        period_start: None,
        period_shard: None,
        certification: None,
    };
    let mut encoded = mongodb::bson::serialize_to_document(&parent).unwrap();
    encoded.insert("certification", certification);
    doc! {
        "_id": "turn:fixture-agent:2",
        "document_schema_version": 1_i64,
        "record": encoded,
    }
}

#[test]
fn stored_certification_checks_receipt_scope_and_signed_value() {
    for version in [1, 2] {
        let valid = parent(version, doc! {});
        let decoded = read_canonical_parent(&valid).unwrap();
        assert_eq!(decoded.reservation.reserved_units, 100);
        assert_eq!(
            mongodb::bson::serialize_to_document(&decoded).unwrap(),
            *valid.get_document("record").unwrap()
        );
        let mut narrow_version = valid;
        narrow_version
            .get_document_mut("record")
            .unwrap()
            .get_document_mut("certification")
            .unwrap()
            .insert("version", version as i32);
        assert!(read_canonical_parent(&narrow_version).is_ok());

        for invalid in [
            doc! {"producer": " producer"},
            doc! {"id": "invalid\u{0085}"},
            doc! {"digest": "A".repeat(64)},
            doc! {"owner": "other-owner"},
            doc! {"agent_id": "other-agent"},
            doc! {"turn_sequence": 3_i64},
            doc! {"runtime_generation": 0_i64},
            doc! {"runtime_generation": 4_i64},
            doc! {"input_tokens": i64::MAX},
        ] {
            assert!(read_canonical_parent(&parent(version, invalid)).is_err());
        }
    }
}

#[test]
fn stored_booking_uses_debit_amount_and_calendar_day() {
    for version in [1, 2] {
        for (source, units, at, owner_day, accepted) in [
            ("certified", 26_i64, 86_399_i64, 0_i64, true),
            ("certified", 26, 86_400, 1, true),
            ("certified", 26, 86_400, 0, false),
            ("certified", 26, 86_398, 0, false),
            ("certified", 26, i64::MAX, 1, false),
            ("certified", 100, 86_400, 1, false),
            ("conservative", 100, 86_400, 1, true),
            ("conservative", 26, 86_400, 1, false),
        ] {
            let mut row = parent(version, doc! {});
            let record = row.get_document_mut("record").unwrap();
            record
                .get_document_mut("reservation")
                .unwrap()
                .extend(doc! {
                    "settled": true,
                    "final_usage_known": true,
                    "final_model_calls": 1_i64,
                    "observed": 26_i64,
                    "last_usage_at": 86_399_i64,
                });
            record
                .get_document_mut("certification")
                .unwrap()
                .get_document_mut("outcome")
                .unwrap()
                .extend(doc! {
                    "state": "applied",
                    "debit": {"source": source, "units": units, "at": at, "owner_day": owner_day},
                    "correction": 26 - units,
                });
            assert_eq!(read_canonical_parent(&row).is_ok(), accepted, "{row:?}");
        }
    }
}

#[test]
fn stored_v2_certification_checks_cohort_generation_and_shard() {
    for (cohort, generation, shard, accepted) in [
        ("cohort", Some(3_i64), Some(15_i32), true),
        ("cohort", Some(3), Some(16), false),
        ("cohort", Some(3), None, true),
        (" cohort", Some(3), Some(15), false),
        ("cohort", Some(0), Some(15), false),
        ("cohort", None, Some(15), false),
    ] {
        let mut row = parent(2, doc! {});
        let record = row.get_document_mut("record").unwrap();
        record.insert("period_start", 0_i64);
        if let Some(shard) = shard {
            record.insert("period_shard", shard);
        }
        match generation {
            Some(generation) => {
                record.insert("runtime_generation", generation);
            }
            None => {
                record.remove("runtime_generation");
            }
        }
        record
            .get_document_mut("certification")
            .unwrap()
            .extend(doc! {
                "cohort": cohort,
                "outcome": {"state": "enrolled_uncertified"},
            });
        assert_eq!(read_canonical_parent(&row).is_ok(), accepted, "{row:?}");
    }
}

#[test]
fn stored_certification_keeps_terminal_states() {
    for version in [1, 2] {
        for (observed, reserved, final_known, calls, settled, accepted) in [
            (26_i64, 100_i64, false, None, false, true),
            (27, 100, false, None, false, false),
            (0, 25, false, None, false, false),
            (0, 100, true, None, false, false),
            (0, 100, false, Some(0_i64), false, false),
            (0, 100, false, None, true, false),
        ] {
            let mut row = parent(version, doc! {});
            let reservation = row
                .get_document_mut("record")
                .unwrap()
                .get_document_mut("reservation")
                .unwrap();
            reservation.extend(doc! {
                "observed": observed, "reserved_units": reserved,
                "final_usage_known": final_known, "settled": settled,
            });
            if let Some(calls) = calls {
                reservation.insert("final_model_calls", calls);
            }
            assert_eq!(read_canonical_parent(&row).is_ok(), accepted, "{row:?}");
        }

        for (settled, observed, debit, accepted) in [
            (false, 28_i64, None, true),
            (false, 101, None, version == 1),
            (false, 28, Some(mongodb::bson::Bson::Null), version == 1),
            (true, 28, None, false),
            (true, 28, Some(doc! {"source": "conservative", "units": 100_i64, "at": 0_i64, "owner_day": 0_i64}.into()), true),
            (true, 28, Some(doc! {"source": "certified", "units": 100_i64, "at": 0_i64, "owner_day": 0_i64}.into()), false),
        ] {
            let mut row = parent(version, doc! {});
            let record = row.get_document_mut("record").unwrap();
            record.get_document_mut("reservation").unwrap()
                .extend(doc! {"observed": observed, "settled": settled});
            let outcome = record.get_document_mut("certification").unwrap()
                .get_document_mut("outcome").unwrap();
            outcome.insert("state", "refused_conflict");
            if let Some(debit) = debit {
                outcome.insert("debit", debit);
            }
            assert_eq!(read_canonical_parent(&row).is_ok(), accepted, "{row:?}");
        }

        for (units, correction, calls, accepted) in [
            (100_i64, -74_i64, 1_i64, true),
            (100, 74, 1, false),
            (100, -74, 2, false),
        ] {
            let mut row = parent(version, doc! {});
            let record = row.get_document_mut("record").unwrap();
            record
                .get_document_mut("reservation")
                .unwrap()
                .extend(doc! {
                    "observed": 26_i64, "settled": true,
                    "final_usage_known": true, "final_model_calls": calls,
                });
            record.get_document_mut("certification").unwrap()
                .get_document_mut("outcome").unwrap().extend(doc! {
                    "state": "applied", "correction": correction,
                    "debit": {"source":"conservative", "at":0_i64, "owner_day":0_i64, "units":units},
                });
            assert_eq!(read_canonical_parent(&row).is_ok(), accepted, "{row:?}");
        }
    }

    for (settled, observed, source, units, accepted) in [
        (false, 100_i64, None, 0_i64, true),
        (false, 101, None, 0, false),
        (true, 100, None, 0, false),
        (true, 100, Some("conservative"), 100, true),
        (true, 101, Some("conservative"), 100, false),
        (true, 100, Some("conservative"), 99, false),
        (true, 99, Some("certified"), 100, false),
        (false, 100, Some("conservative"), 100, false),
    ] {
        let mut row = parent(2, doc! {});
        let record = row.get_document_mut("record").unwrap();
        record
            .get_document_mut("reservation")
            .unwrap()
            .extend(doc! {"observed": observed, "settled": settled});
        let outcome = match source {
            None => doc! {"state": "enrolled_uncertified"},
            Some(source) => doc! {
                "state": "settled_awaiting_receipt",
                "debit": {"source": source, "units": units, "at": 0_i64, "owner_day": 0_i64},
            },
        };
        record
            .get_document_mut("certification")
            .unwrap()
            .insert("outcome", outcome);
        assert_eq!(read_canonical_parent(&row).is_ok(), accepted, "{row:?}");
    }
}

#[test]
fn stored_parent_key_and_certification_presence_are_exact() {
    let agent = AgentId("fixture:agent".into());
    assert_eq!(budget_parent::turn_key(&agent, 0), "turn:fixture:agent:0");
    assert_eq!(
        budget_parent::turn_key(&agent, u64::MAX),
        "turn:fixture:agent:18446744073709551615",
    );
    let mut row = parent(2, doc! {});
    let record = row.get_document_mut("record").unwrap();
    record.remove("certification");
    record.insert("agent_id", "fixture:agent");
    record.insert("turn_sequence", i64::MAX);
    row.insert("_id", "turn:fixture:agent:9223372036854775807");
    assert!(read_canonical_parent(&row).is_ok());

    for wrong_key in [
        "turn:fixture:agent:9223372036854775806",
        "turn:fixture:agent:09223372036854775807",
        "command:fixture:agent:9223372036854775807",
    ] {
        let mut invalid = row.clone();
        invalid.insert("_id", wrong_key);
        assert!(read_canonical_parent(&invalid).is_err());
    }

    for invalid_record in [
        doc! {"owner": " fixture-owner"},
        doc! {"turn_sequence": 0_i64},
        doc! {"turn_sequence": mongodb::bson::Bson::Null},
        doc! {"period_shard": 0_i32},
        doc! {"certification": mongodb::bson::Bson::Null},
    ] {
        let mut invalid = row.clone();
        invalid
            .get_document_mut("record")
            .unwrap()
            .extend(invalid_record);
        assert!(read_canonical_parent(&invalid).is_err());
    }

    for valid_record in [
        doc! {"period_start": 1_i64},
        doc! {"period_start": 1_i64, "period_shard": 0_i32},
    ] {
        let mut valid = row.clone();
        valid
            .get_document_mut("record")
            .unwrap()
            .extend(valid_record);
        assert!(read_canonical_parent(&valid).is_ok());
    }

    let mut required_schema = row.clone();
    required_schema.remove("document_schema_version");
    assert!(read_canonical_parent(&required_schema).is_err());
}

#[test]
fn stored_certification_rejects_other_wire_versions() {
    for (layout, wrong_version) in [(1, 2_i64), (2, 1_i64), (1, 3_i64), (2, 0_i64)] {
        let mut row = parent(layout, doc! {});
        let certification = row
            .get_document_mut("record")
            .unwrap()
            .get_document_mut("certification")
            .unwrap();
        certification.insert("version", wrong_version);
        assert!(read_canonical_parent(&row).is_err());
    }
}

fn reservation() -> TurnReservation {
    let mut reservation = TurnReservation::new(
        BudgetPolicy {
            owner_day_limit: 1000,
            turn_limit: 100,
            max_calls_per_turn: 4,
            day_timezone: "UTC".into(),
            input_token_units: 1,
            output_token_units: 1,
            max_unobserved_units: 1,
            usage_timeout_seconds: 30,
        },
        86400,
    );
    reservation.observe(7, 3, 86401).unwrap();
    reservation
}

#[test]
fn retained_certification_amounts_keep_signed_boundaries() {
    let mut reservation = reservation();
    reservation.observed = 30;
    assert_eq!(pending_liability(&reservation, 30), Ok(100));
    assert_eq!(pending_liability(&reservation, 101), Ok(101));
    assert_eq!(
        pending_liability(&reservation, 29),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(
        pending_liability(&reservation, i64::MAX as u64),
        Ok(i64::MAX as u64)
    );
    assert_eq!(
        pending_liability(&reservation, i64::MAX as u64 + 1),
        Err(BudgetError::Unavailable)
    );

    assert_eq!(debit_correction(9, 12), Ok(-3));
    assert_eq!(debit_correction(12, 9), Ok(3));
    assert_eq!(debit_correction(0, i64::MAX as u64), Ok(-i64::MAX));
    assert_eq!(debit_correction(i64::MAX as u64, 0), Ok(i64::MAX));
    assert_eq!(
        debit_correction(0, i64::MAX as u64 + 1),
        Err(BudgetError::Unavailable)
    );
}
