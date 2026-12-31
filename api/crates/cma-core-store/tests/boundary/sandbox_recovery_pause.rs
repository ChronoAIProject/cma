use super::operation_phase::Unanswered;
use super::sandbox_operation_completion::{fenced, handoff, update};
use cma_core_store::sandbox_transactions::recovery_pause::{
    literal_kind, recovery_pause_identity, recovery_pause_key, recovery_pause_lookup,
    recovery_pause_successor, RecoveryPauseHandoff,
};
use cma_core_store::sandbox_transactions::recovery_pause_rules::literal_needs_integer;
use cma_core_store::sandbox_transactions::ApplyError;
use cma_operation_runner::fenced_timeout::{OperationContext, RollbackCause};
use cma_sandbox_domain::OpExecPhase;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::SandboxRecoveryPause;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::spec::BinarySubtype;
use mongodb::bson::{self, doc, Binary, Bson, Document, JavaScriptCodeWithScope, Regex, Timestamp};
use std::collections::HashSet;

/// Read one dotted path of a row.
fn stored(row: &Document, path: &str) -> Option<Bson> {
    let mut parts = path.split('.');
    let mut value = row.get(parts.next()?)?;
    for part in parts {
        value = value.as_document()?.get(part)?;
    }
    Some(value.clone())
}

fn number(value: &Bson) -> Option<f64> {
    match value {
        Bson::Int32(value) => Some(f64::from(*value)),
        Bson::Int64(value) => Some(*value as f64),
        Bson::Double(value) => Some(*value),
        _ => None,
    }
}

/// MongoDB compares numbers by value and every other type exactly.
fn equal(left: &Bson, right: &Bson) -> bool {
    match (number(left), number(right)) {
        (Some(left), Some(right)) => left == right,
        _ => left == right,
    }
}

fn type_name(value: Option<Bson>) -> &'static str {
    match value {
        None => "missing",
        Some(Bson::Null) => "null",
        Some(Bson::Int32(_)) => "int",
        Some(Bson::Int64(_)) => "long",
        Some(Bson::Double(_)) => "double",
        Some(Bson::String(_)) => "string",
        Some(Bson::Document(_)) => "object",
        Some(Bson::Array(_)) => "array",
        Some(other) => panic!("no test stores {other:?}"),
    }
}

/// Evaluate the few aggregation operators that the receipt uses.
fn evaluated(row: &Document, term: &Bson) -> Option<Bson> {
    let term = match term {
        Bson::String(path) if path.starts_with('$') => return stored(row, &path[1..]),
        Bson::Document(term) => term,
        value => return Some(value.clone()),
    };
    let (operator, argument) = term.iter().next().unwrap();
    let pair = |index: usize| evaluated(row, &argument.as_array().unwrap()[index]);
    Some(match operator.as_str() {
        "$literal" => argument.clone(),
        "$type" => type_name(evaluated(row, argument)).into(),
        "$ifNull" => match pair(0) {
            None | Some(Bson::Null) => pair(1)?,
            Some(value) => value,
        },
        "$eq" => match (pair(0), pair(1)) {
            (Some(left), Some(right)) => equal(&left, &right).into(),
            (left, right) => (left.is_none() && right.is_none()).into(),
        },
        "$gte" => (number(&pair(0)?)? >= number(&pair(1)?)?).into(),
        "$in" => {
            let (value, list) = (pair(0)?, pair(1)?);
            let list = list.as_array().unwrap();
            list.iter().any(|entry| equal(entry, &value)).into()
        }
        "$and" => {
            let terms = argument.as_array().unwrap();
            let holds = |term| evaluated(row, term) == Some(Bson::Boolean(true));
            terms.iter().all(holds).into()
        }
        other => panic!("the receipt uses {other}"),
    })
}

fn selects(filter: &Document, row: &Document) -> bool {
    filter.iter().all(|(field, value)| {
        if field == "$expr" {
            return evaluated(row, value) == Some(Bson::Boolean(true));
        }
        stored(row, field).is_some_and(|stored| equal(&stored, value))
    })
}

fn pause(notice: Option<&str>) -> SandboxRecoveryPause {
    SandboxRecoveryPause {
        notice: notice.map(str::to_owned),
    }
}

/// The result that the update stores beside the Pause it hands over to.
fn result(ctx: &OperationContext, notice: Option<&str>) -> Document {
    doc! {
        "operation_id": &ctx.lease.op_id, "origin_fence": ctx.lease.originating_fence() as i64,
        "write_fence": ctx.lease.op_fence as i64, "owner_epoch": ctx.owner_epoch as i64,
        "target_deadline_at_ms": ctx.lease.deadline_at_ms, "generation": 7_i64,
        "runtime_id": "runtime-a", "boot_id": "boot-a", "dispatch_sha256": "dispatch",
        "receipt_sha256": "receipt", "rollback": false,
        "recovery_pause": recovery_pause_identity(ctx, &pause(notice)).unwrap(),
    }
}

/// The row after the Pause took the next fence of the update.
fn paused(ctx: &OperationContext, dispatch: &Document) -> Document {
    doc! {
        "_id": ctx.resource_id(), "status": "pausing",
        "op_image_update_target_dispatch": dispatch,
        "op_image_update_result": result(ctx, Some("later")),
        "op_lease": {
            "op_id": recovery_pause_key(ctx), "op_kind": "pause_sandbox", "op_fence": 2_i64,
        },
    }
}

#[test]
fn only_a_stored_integer_equals_a_fence() {
    let pointer = serde_json::json!({
        "$dbPointer": { "$ref": "db.rows", "$id": { "$oid": "000000000000000000000000" } }
    });
    let kinds = [
        Bson::Int64(3),
        Bson::Int32(3),
        Bson::Double(3.0),
        Bson::Decimal128("3".parse().unwrap()),
        Bson::String("3".into()),
        Bson::Array(vec![]),
        Bson::Document(doc! {}),
        Bson::Boolean(true),
        Bson::Null,
        Bson::RegularExpression(Regex {
            pattern: "3".into(),
            options: String::new(),
        }),
        Bson::JavaScriptCode("3".into()),
        Bson::JavaScriptCodeWithScope(JavaScriptCodeWithScope {
            code: "3".into(),
            scope: doc! {},
        }),
        Bson::Timestamp(Timestamp {
            time: 3,
            increment: 0,
        }),
        Bson::Binary(Binary {
            subtype: BinarySubtype::Generic,
            bytes: vec![3],
        }),
        Bson::ObjectId(ObjectId::from_bytes([3; 12])),
        Bson::DateTime(bson::DateTime::from_millis(3)),
        Bson::Symbol("3".into()),
        Bson::Undefined,
        Bson::MaxKey,
        Bson::MinKey,
        Bson::try_from(pointer).unwrap(),
    ];
    let names: HashSet<_> = kinds
        .iter()
        .map(|value| format!("{:?}", literal_kind(value)))
        .collect();
    assert_eq!(names.len(), 21);
    for value in &kinds {
        let needed = literal_needs_integer(literal_kind(value));
        assert_eq!(needed, matches!(value, Bson::Int64(_)), "{value:?}");
    }

    let ctx = update(OpExecPhase::Executing);
    let dispatch = doc! {"runtime_id": "runtime-a"};
    let lookup = recovery_pause_lookup(&ctx, handoff(&dispatch, None)).unwrap();
    for field in ["write_fence", "generation", "owner_epoch"] {
        let mut row = paused(&ctx, &dispatch);
        let result = row.get_document_mut("op_image_update_result").unwrap();
        let exact = result.get_i64(field).unwrap();
        result.insert(field, i32::try_from(exact).unwrap());
        assert!(selects(&lookup, &row), "{field}");
        let result = row.get_document_mut("op_image_update_result").unwrap();
        result.insert(field, exact as f64);
        assert!(!selects(&lookup, &row), "{field}");
    }
}

#[test]
fn a_later_holder_still_continues_the_update() {
    let ctx = update(OpExecPhase::Executing);
    let dispatch = doc! {"runtime_id": "runtime-a"};
    let named = recovery_pause_successor(&ctx, handoff(&dispatch, None), &pause(Some("later")));
    let named = named.unwrap().into_predicate();
    let any = recovery_pause_lookup(&ctx, handoff(&dispatch, None)).unwrap();
    let row = |status: &str, fence: Bson, admitted: Option<Bson>, notice: Bson| {
        let mut row = paused(&ctx, &dispatch);
        row.insert("status", status);
        let lease = row.get_document_mut("op_lease").unwrap();
        lease.insert("op_fence", fence);
        if let Some(admitted) = admitted {
            lease.insert("admitted_fence", admitted);
        }
        let result = row.get_document_mut("op_image_update_result").unwrap();
        let pause = result.get_document_mut("recovery_pause").unwrap();
        pause.insert("notice", notice);
        row
    };
    let later = || Bson::from("later");
    let long = Bson::Int64;
    for (status, fence, admitted) in [
        ("pausing", long(2), None),
        ("paused", Bson::Int32(2), Some(Bson::Null)),
        ("active", long(5), Some(long(2))),
        ("paused", long(2), Some(Bson::Int32(2))),
    ] {
        let row = row(status, fence, admitted, later());
        assert!(selects(&named, &row) && selects(&any, &row), "{row}");
    }
    for (status, fence, admitted) in [
        ("failed", long(2), None),
        ("rotating", long(2), None),
        ("paused", Bson::Double(2.0), None),
        ("paused", long(5), Some(Bson::Double(2.0))),
        ("paused", long(5), Some(long(3))),
        ("paused", long(3), None),
        ("paused", long(1), Some(long(2))),
    ] {
        let row = row(status, fence, admitted, later());
        assert!(!selects(&named, &row) && !selects(&any, &row), "{row}");
    }
    for notice in [Bson::Null, "earlier".into()] {
        let row = row("paused", long(2), None, notice);
        assert!(!selects(&named, &row) && selects(&any, &row), "{row}");
    }
    let untyped = row("paused", long(2), None, Bson::Int64(1));
    assert!(!selects(&named, &untyped) && !selects(&any, &untyped));
    let mut leaseless = paused(&ctx, &dispatch);
    leaseless.remove("op_lease");
    assert!(!selects(&named, &leaseless) && !selects(&any, &leaseless));
}

#[tokio::test]
async fn a_pause_follows_only_its_own_update() {
    let store = Unanswered::new(None).await;
    let ctx = update(OpExecPhase::Executing);
    let dispatch = doc! {"runtime_id": "runtime-a"};
    let mut write = store
        .phases()
        .prepare_phase_c(
            &ctx,
            doc! {"$set": {"status": "active", "op_image_update_result": result(&ctx, Some("later"))}},
            doc! {},
        )
        .unwrap();
    let ordinary = write.replay().clone();
    let later = pause(Some("later"));

    let mut other_fence = ctx.clone();
    other_fence.lease.op_fence += 1;
    let mut other_sandbox = ctx.clone();
    other_sandbox.sandbox_id = "sbx_other".into();
    let mut other_operation = ctx.clone();
    other_operation.lease.op_id = "update-b".into();
    let mut other_epoch = ctx.clone();
    other_epoch.owner_epoch += 1;
    let own = || handoff(&dispatch, None);
    let mut other_boot = own();
    other_boot.boot_id = "boot-b";
    let mut other_receipt = own();
    other_receipt.receipt_sha256 = "receipt-b";
    let mut other_dispatch = own();
    other_dispatch.dispatch_sha256 = "dispatch-b";
    let mut other_generation = own();
    other_generation.generation = 8;
    let late = update(OpExecPhase::FencingRollback);
    let proof = fenced(&late);
    let rolled_back = handoff(&dispatch, Some((&proof, RollbackCause::Deadline)));
    let foreign: [(&OperationContext, RecoveryPauseHandoff<'_, Document>, _); 10] = [
        (&other_fence, own(), &later),
        (&other_sandbox, own(), &later),
        (&other_operation, own(), &later),
        (&other_epoch, own(), &later),
        (&ctx, other_boot, &later),
        (&ctx, other_receipt, &later),
        (&ctx, other_dispatch, &later),
        (&ctx, other_generation, &later),
        (&late, rolled_back, &later),
        (&ctx, own(), &pause(None)),
    ];
    for (index, (ctx, update, pause)) in foreign.into_iter().enumerate() {
        let successor = recovery_pause_successor(ctx, update, pause).unwrap();
        assert!(
            matches!(
                write.hand_to_pause(successor),
                Err(ApplyError::Domain(SandboxStoreError::Conflict))
            ),
            "{index}"
        );
        assert_eq!(write.replay(), &ordinary);
    }

    let exact = || recovery_pause_successor(&ctx, own(), &later).unwrap();
    write.hand_to_pause(exact()).unwrap();
    assert_eq!(write.replay(), &exact().into_predicate());
    assert!(selects(write.replay(), &paused(&ctx, &dispatch)));

    // A write that stores no update result hands over to no Pause.
    let mut plain = store
        .phases()
        .prepare_phase_c(&ctx, doc! {"$set": {"status": "active"}}, doc! {})
        .unwrap();
    assert!(plain.hand_to_pause(exact()).is_err());
}
