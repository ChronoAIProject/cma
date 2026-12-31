//! Daily visitor quota commits with Launch admission, including replay recovery.

use std::time::{Duration, UNIX_EPOCH};

use cma_kit_mongo::require_version;
use layer2_core::{
    trigger_domain::{Launch, LaunchAuthorityClass, LaunchStoreError},
    SubjectId,
};
use mongodb::{
    bson::{doc, DateTime, Document},
    options::{IndexOptions, ReadPreference, SelectionCriteria},
    ClientSession, Collection, IndexModel,
};

use crate::rules::WorkerLaunchAuthority;
use crate::visitor_quota_rules::{
    visitor_charge_result, visitor_quota_counter, visitor_quota_day, visitor_quota_required,
    VisitorChargeDecision,
};

pub const COLLECTION: &str = "visitor_launch_days";
// The retained counter corruption uses the original TryFromIntError display text.
const INTEGER_RANGE_ERROR: &str = "out of range integral type conversion attempted";

// formal: no decision — Construct the fixed quota expiry index for the startup registry.
pub fn expiry_index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! { "expires_at": 1 })
        .options(IndexOptions::builder().expire_after(Duration::ZERO).build())
        .build()
}

#[derive(Debug)]
pub enum QuotaError {
    Domain(LaunchStoreError),
    Driver(mongodb::error::Error),
}

// formal: blocked — MongoDB owner/day lookup and BSON schema decoder | blocked | visitor_quota_counter | visitor_quota_preserves_counter_bounds_and_daily_limit
pub async fn admitted(
    visitor_days: &Collection<Document>,
    owner: &SubjectId,
    day: u64,
    schema_version: i64,
) -> Result<u32, LaunchStoreError> {
    let row = visitor_days
        .find_one(doc! { "_id": format!("{day}:{}", owner.as_str()) })
        .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
        .await
        .map_err(|error| LaunchStoreError::Unavailable(error.to_string()))?;
    let observed = row
        .map(|row| {
            require_version(&row, schema_version).map_err(LaunchStoreError::Corrupt)?;
            row.get_i64("used")
                .map_err(|error| LaunchStoreError::Corrupt(error.to_string()))
        })
        .transpose()?;
    visitor_quota_counter(observed)
        .ok_or_else(|| LaunchStoreError::Corrupt(INTEGER_RANGE_ERROR.into()))
}

pub struct Charge {
    key: String,
    document: Document,
    exists: bool,
}

/// A refusal-only optimization. A successful precheck leaves the counter untouched.
// formal: blocked — MongoDB session settings lookup with the existing policy decoder | blocked | visitor_quota_required and visitor_charge_result | visitor_quota_preserves_counter_bounds_and_daily_limit
pub async fn precheck(
    settings: &Collection<Document>,
    visitor_days: &Collection<Document>,
    launches: &Collection<Document>,
    launch: &Launch,
    decode_limit: impl FnOnce(Option<Document>) -> Result<u32, LaunchStoreError>,
    session: &mut ClientSession,
) -> Result<(), QuotaError> {
    if !requires_quota(launch.authority) {
        return Ok(());
    }
    let settings = settings
        .find_one(doc! {"_id": "platform"})
        .session(&mut *session)
        .await
        .map_err(QuotaError::Driver)?;
    let limit = decode_limit(settings).map_err(QuotaError::Domain)?;
    prepare_with_limit(visitor_days, launches, launch, limit, session).await?;
    Ok(())
}

// formal: blocked — Read the exact day and retained count with the caller's MongoDB session, converting the checked UTC window to SystemTime | blocked | visitor_quota_required, visitor_quota_day and visitor_charge_result | visitor_quota_preserves_counter_bounds_and_daily_limit
pub async fn prepare_with_limit(
    visitor_days: &Collection<Document>,
    launches: &Collection<Document>,
    launch: &Launch,
    limit: u32,
    session: &mut ClientSession,
) -> Result<Option<Charge>, QuotaError> {
    if !requires_quota(launch.authority) {
        return Ok(None);
    }
    let timestamp = layer2_core::seconds_from_rfc3339(&launch.created_at).ok_or_else(|| {
        QuotaError::Domain(LaunchStoreError::Corrupt("invalid Launch time".into()))
    })?;
    // The four-digit service timestamp is far below the maximum complete UTC window.
    let window = visitor_quota_day(timestamp).ok_or_else(|| {
        QuotaError::Domain(LaunchStoreError::Corrupt("invalid Launch time".into()))
    })?;
    let start = UNIX_EPOCH + Duration::from_secs(window.start);
    let reset_at = UNIX_EPOCH + Duration::from_secs(window.reset);
    let key = format!("{}:{}", window.day, launch.owner.as_str());
    let previous = visitor_days
        .find_one(doc! { "_id": &key })
        .session(&mut *session)
        .await
        .map_err(QuotaError::Driver)?;
    // Seed existing admissions during the first rollout; no quota reset on restart.
    let existing = launches.count_documents(doc! {
        "owner": launch.owner.as_str(), "record.authority": "visitor",
        "created_at": { "$gte": layer2_core::rfc3339_at(start), "$lt": layer2_core::rfc3339_at(reset_at) },
    }).session(&mut *session).await.map_err(QuotaError::Driver)?;
    let stored = previous
        .as_ref()
        .map(|row| {
            row.get_i64("used")
                .map_err(|error| QuotaError::Domain(LaunchStoreError::Corrupt(error.to_string())))
        })
        .transpose()?;
    let (next, exists) = match visitor_charge_result(stored, existing, limit) {
        VisitorChargeDecision::Charge { next, exists } => (next, exists),
        VisitorChargeDecision::Corrupt => {
            return Err(QuotaError::Domain(LaunchStoreError::Corrupt(
                INTEGER_RANGE_ERROR.into(),
            )));
        }
        VisitorChargeDecision::AtLimit => {
            return Err(QuotaError::Domain(LaunchStoreError::VisitorQuota {
                limit,
                reset_at,
            }));
        }
    };
    let document = doc! { "_id": &key, "document_schema_version": 1_i64, "used": i64::from(next),
    "expires_at": DateTime::from_system_time(UNIX_EPOCH + Duration::from_secs(window.expires)) };
    Ok(Some(Charge {
        key,
        document,
        exists,
    }))
}

// formal: core — Preserve the original authority tag and apply the exact visitor quota guard. | visitor_quota_rules::visitor_quota_required
fn requires_quota(authority: LaunchAuthorityClass) -> bool {
    visitor_quota_required(match authority {
        LaunchAuthorityClass::Visitor => WorkerLaunchAuthority::Visitor,
        LaunchAuthorityClass::SandboxCreator => WorkerLaunchAuthority::SandboxCreator,
    })
}

// formal: blocked — Persist the selected quota document in the same MongoDB session | blocked | visitor_charge_result selects the retained row or insert | visitor_quota_preserves_counter_bounds_and_daily_limit
pub async fn charge(
    visitor_days: &Collection<Document>,
    charge: Option<Charge>,
    session: &mut ClientSession,
) -> Result<(), QuotaError> {
    let Some(charge) = charge else {
        return Ok(());
    };
    if charge.exists {
        visitor_days
            .replace_one(doc! { "_id": charge.key }, charge.document)
            .session(&mut *session)
            .await
            .map_err(QuotaError::Driver)?;
    } else {
        visitor_days
            .insert_one(charge.document)
            .session(&mut *session)
            .await
            .map_err(QuotaError::Driver)?;
    }
    Ok(())
}
