//! A majority erasure barrier drains older snapshots before reference discovery.
use super::barrier_rules::{
    drain_deadline, drain_observation, drain_reinstall, drain_start, erasure_fence_plan,
    DrainStart, ErasureFencePlan,
};
use super::drain_qualification::{
    admit_configured_drain, allow_unobserved_lifetime, MAX_LIFETIME_SECONDS,
};
use super::{Batch, CohortBlock, Cursor, Error, Options, Target, TransactionDrainQualification};
use crate::store::durability::majority_collection;
use mongodb::{
    bson::{doc, DateTime, Document},
    error::ErrorKind,
    options::Collation,
    Database,
};

// formal: core — Require an in-range drain minimum and a supplied qualification. | Account diagnostics | Pass the actual deployment minimum and qualification through the checked admission and preserve its refusal. | store::account_erasure::drain_qualification::admit_configured_drain
pub(super) fn validate(options: Options<'_>) -> Result<TransactionDrainQualification, Error> {
    Ok(admit_configured_drain(
        options.drain_qualification,
        options.transaction_drain_minimum_secs,
    )?)
}

// formal: core — Apply the checked administrative-denial exception to the lifetime command. | MongoDB and BSON | The successful reply supplies its positive integer for the qualified bound check. Only the driver's command code is sent to the refusal rule. | store::account_erasure::drain_qualification::allow_unobserved_lifetime
async fn observed_lifetime(db: &Database) -> Result<Option<u64>, Error> {
    match db
        .client()
        .database("admin")
        .run_command(doc! {"getParameter":1,"transactionLifetimeLimitSeconds":1})
        .await
    {
        Ok(row) => integer(&row, "transactionLifetimeLimitSeconds")
            .map(Some)
            .ok_or_else(|| {
                Error::cohort(CohortBlock::InvalidTransactionDrain {
                    parameter: "transactionLifetimeLimitSeconds",
                    maximum_seconds: MAX_LIFETIME_SECONDS,
                })
            }),
        // A qualified bound can support least-privilege credentials. Other
        // command and transport failures do not establish permission absence.
        Err(error) => {
            let code = match error.kind.as_ref() {
                ErrorKind::Command(command) => Some(command.code),
                _ => None,
            };
            if allow_unobserved_lifetime(code) {
                Ok(None)
            } else {
                Err(error.into())
            }
        }
    }
}

// formal: core — Require current drain authority, an elapsed server deadline and an unchanged reinstall before completing. | MongoDB and retained cursor | Apply the checked cursor state and server deadline in order. Pass the acknowledged reinstall count and the elapsed observation to the completion rule. | store::account_erasure::barrier_rules::drain_reinstall
pub(super) async fn ready(
    db: &Database,
    targets: &[Target<'_>],
    cursor: &mut Cursor,
    options: Options<'_>,
    batch: &mut Batch,
) -> Result<bool, Error> {
    let qualification = validate(options)?;
    let seconds = qualification.seconds(
        observed_lifetime(db).await?,
        options.transaction_drain_minimum_secs,
    )?;
    match drain_start(cursor.drain_complete, cursor.drain_until.is_some()) {
        DrainStart::Complete => return Ok(true),
        DrainStart::Observe => {}
        DrainStart::Install => {
            install(db, targets).await?;
            // Start the qualified window after every fence is majority-acknowledged.
            // Its external qualification must include clock uncertainty.
            let server = db.run_command(doc! {"hello":1}).await?;
            let now = *server
                .get_datetime("localTime")
                .map_err(|_| Error::Store("server clock is unavailable".into()))?;
            #[cfg(test)]
            let seconds = cursor.test_drain_seconds.unwrap_or(seconds);
            let millis = drain_deadline(now.timestamp_millis(), seconds)
                .ok_or_else(|| Error::Store("transaction drain deadline is out of range".into()))?;
            cursor.drain_until = Some(DateTime::from_millis(millis));
            cursor.drain_started = Some(now);
            cursor.drain_seconds = Some(seconds);
            cursor.drain_reached = None;
        }
    }
    let server = db.run_command(doc! {"hello":1}).await?;
    let now = server
        .get_datetime("localTime")
        .map_err(|_| Error::Store("server clock is unavailable".into()))?;
    let deadline = cursor.drain_until.map(|until| until.timestamp_millis());
    let Some(observed) = drain_observation(deadline, now.timestamp_millis()) else {
        batch.waiting = true;
        batch.has_more = true;
        return Ok(false);
    };
    let modified = install(db, targets).await?;
    let Some(reached) = drain_reinstall(observed, modified) else {
        cursor.drain_until = None;
        batch.waiting = true;
        batch.has_more = true;
        return Ok(false);
    };
    cursor.drain_reached = Some(DateTime::from_millis(reached));
    cursor.drain_complete = true;
    Ok(true)
}

#[cfg(test)]
#[test]
fn drain_cursor_checks_exact_deadline_and_reinstall() {
    assert_eq!(drain_start(true, false), DrainStart::Complete);
    assert_eq!(drain_start(true, true), DrainStart::Complete);
    assert_eq!(drain_start(false, false), DrainStart::Install);
    assert_eq!(drain_start(false, true), DrainStart::Observe);
    let deadline = drain_deadline(5, 2);
    assert_eq!(deadline, Some(2_005));
    assert_eq!(drain_deadline(-1, 0), Some(-1));
    assert_eq!(drain_deadline(i64::MAX - 999, 1), None);
    assert_eq!(drain_deadline(i64::MIN, (i64::MAX / 1000) as u64 + 1), None);
    assert_eq!(drain_observation(deadline, 2_004), None);
    assert_eq!(drain_observation(deadline, 2_005), Some(2_005));
    assert_eq!(drain_observation(deadline, 2_006), Some(2_006));
    assert_eq!(drain_observation(None, 2_005), Some(2_005));
    assert_eq!(drain_reinstall(2_005, 0), Some(2_005));
    assert_eq!(drain_reinstall(2_005, 1), None);
}
fn integer(row: &Document, field: &str) -> Option<u64> {
    row.get_i64(field)
        .or_else(|_| row.get_i32(field).map(i64::from))
        .ok()
        .filter(|value| *value > 0)
        .and_then(|value| u64::try_from(value).ok())
}

// formal: core — Install or refresh the barrier on the planned catalogues for the exact scalar cohort. | MongoDB | Use both the indexed candidate condition and the whole stored string and literal cohort comparison, with simple collation. | store::account_erasure::barrier_rules::erasure_fence_plan
async fn install(db: &Database, targets: &[Target<'_>]) -> Result<u64, Error> {
    let owners: Vec<_> = targets
        .iter()
        .map(|target| target.subject.as_str())
        .collect();
    let plan = erasure_fence_plan(&owners);
    let filter = fence_filter(&plan);
    let update = doc! {
        "$set": {"account_erasure_fenced":true},
        "$currentDate": {"account_erasure_fenced_at":true},
    };
    let mut modified = 0;
    for name in plan.collections {
        modified += majority_collection::<Document>(db, name)
            .update_many(filter.clone(), update.clone())
            .collation(Collation::builder().locale(plan.collation).build())
            .await?
            .modified_count;
    }
    Ok(modified)
}

// formal: core — Encode the checked fence owner plan as whole scalar membership at the write. | MongoDB and BSON | Use an aggregation type comparison and keep the cohort operands literal. | store::account_erasure::barrier_rules::erasure_fence_plan
fn fence_filter(plan: &ErasureFencePlan<'_>) -> Document {
    doc! {
        (plan.owner_field): {"$in":plan.cohort},
        "$expr": {"$and":[
            {"$eq":[{"$type":plan.owner_expression},plan.owner_type]},
            {"$in":[plan.owner_expression,{"$literal":plan.cohort}]},
        ]},
        "$or": [
            {"account_erasure_fenced":{"$ne":true}},
            {"account_erasure_fenced_at":{"$not":{"$type":"date"}}},
        ],
    }
}

#[cfg(test)]
#[test]
fn fence_filter_requires_a_whole_string_in_the_literal_cohort() {
    let cohort = ["first", "$owner", "last"];
    let plan = erasure_fence_plan(&cohort);
    assert_eq!(
        fence_filter(&plan),
        doc! {
            "owner":{"$in":["first","$owner","last"]},
            "$expr":{"$and":[
                {"$eq":[{"$type":"$owner"},"string"]},
                {"$in":["$owner",{"$literal":["first","$owner","last"]}]},
            ]},
            "$or":[{"account_erasure_fenced":{"$ne":true}},
                {"account_erasure_fenced_at":{"$not":{"$type":"date"}}}],
        },
    );
    assert_eq!(plan.collation, "simple");
}
