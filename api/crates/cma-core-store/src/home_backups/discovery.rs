//! Bounded discovery is independent of catalog completeness and never writes Sandbox.
use cma_sandbox_domain::home_backup::{
    HomeBackupCoverage, HomeBackupError, HomeBackupHome, HomeBackupRetirementStore,
    HomeBackupSchedule, HomeBackupScheduleState, HomeBackupState, HomeBackupStore,
};
use cma_types::seconds_from_rfc3339;
use futures_util::TryStreamExt;
use layer2_core::sandbox::store::{Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::{Sandbox, SandboxHome};
use layer3_adapter::{HomeVolumeAttachment, HomeVolumeMode};
use mongodb::{
    bson::{doc, Document},
    Collection,
};

use super::codec::read_backup;
use super::codec_rules::backup_state_name;
use super::discovery_rules::{
    home_backup_discovery_page_allowed, home_backup_discovery_read_limit,
    home_backup_discovery_rows, home_backup_home_covered, home_backup_retained,
    home_backup_schedule_step, home_backup_stored_schedule, HomeBackupScheduleStep,
    HomeBackupStoredSchedule,
};
use super::expiry_rules::HomeBackupTimeTest;
use super::retirement::retirement_home;
use super::{failed, malformed};

/// Read one stored Sandbox and refuse a row that fails its checks.
pub type SandboxReader = fn(&Document) -> Result<Sandbox, SandboxStoreError>;

/// The stored rows that discovery reads.
pub struct DiscoverySources<'a> {
    pub sandboxes: &'a Collection<Document>,
    pub backups: &'a Collection<Document>,
    pub read_sandbox: SandboxReader,
}

// formal: core — Refuse an unbounded page or a noncanonical time, then cover each kept home of the page. | home_backups::discovery_rules::home_backup_home_covered
pub async fn backfill_schedules<S>(
    store: &S,
    sources: DiscoverySources<'_>,
    page: &PageRequest,
    now: &str,
) -> Result<Page<HomeBackupCoverage>, HomeBackupError>
where
    S: HomeBackupStore + HomeBackupRetirementStore,
{
    if !home_backup_discovery_page_allowed(page.limit, MAX_PAGE_SIZE) {
        return Err(HomeBackupError::Invalid("invalid discovery page"));
    }
    if seconds_from_rfc3339(now).is_none() {
        return Err(HomeBackupError::Invalid("noncanonical discovery time"));
    }
    let sandboxes = read_page(&sources, page).await?;
    let mut items = Vec::new();
    for sandbox in &sandboxes.items {
        let home = sandbox.lifecycle.home.as_deref();
        if !home_backup_home_covered(home.map(|home| home.released)) {
            continue;
        }
        items.push(cover(store, sources.backups, sandbox, home, now).await?);
    }
    Ok(Page {
        items,
        next: sandboxes.next,
    })
}

// formal: blocked — Start after the cursor in the order of the Sandbox identity. | MongoDB query | The query names no version, so every stored row is read and checked. | home_backup_discovery::the_queries_keep_their_exact_documents
pub fn page_filter(cursor: Option<&str>) -> Document {
    match cursor {
        Some(cursor) => doc! {"_id": {"$gt": cursor}},
        None => doc! {},
    }
}

// formal: core — Read one row more than the page and refuse the page when any row fails its checks. | home_backups::discovery_rules::home_backup_discovery_rows
async fn read_page(
    sources: &DiscoverySources<'_>,
    page: &PageRequest,
) -> Result<Page<Sandbox>, HomeBackupError> {
    let mut cursor = sources
        .sandboxes
        .find(page_filter(page.cursor.as_deref()))
        .sort(doc! {"_id": 1})
        .limit(home_backup_discovery_read_limit(page.limit))
        .await
        .map_err(failed)?;
    let mut items = Vec::new();
    while let Some(row) = cursor.try_next().await.map_err(failed)? {
        items.push(
            (sources.read_sandbox)(&row)
                .map_err(|_| HomeBackupError::Invalid("invalid retained home authority"))?,
        );
    }
    let rows = home_backup_discovery_rows(items.len(), page.limit);
    items.truncate(rows.kept);
    let next = items
        .last()
        .filter(|_| rows.continues)
        .map(|sandbox| sandbox.id.to_string());
    Ok(Page { items, next })
}

// formal: core — Retire, ensure or only observe the schedule of the attached home, then read its evidence. | home_backups::discovery_rules::home_backup_schedule_step
async fn cover<S>(
    store: &S,
    backups: &Collection<Document>,
    sandbox: &Sandbox,
    home: Option<&SandboxHome>,
    now: &str,
) -> Result<HomeBackupCoverage, HomeBackupError>
where
    S: HomeBackupStore + HomeBackupRetirementStore,
{
    let mut coverage = HomeBackupCoverage {
        sandbox_id: sandbox.id.to_string(),
        schedule_present: false,
        latest_ready_at: None,
    };
    let Some(attachment) = home.and_then(SandboxHome::attachment) else {
        return Ok(coverage);
    };
    let native = attachment.request.policy.is_native_vct();
    let seed = first_schedule(sandbox.id.as_str(), attachment, now)?;
    match home_backup_schedule_step(native, sandbox.status) {
        HomeBackupScheduleStep::Retire => {
            store.retire_schedule(&seed).await?;
        }
        HomeBackupScheduleStep::Ensure => store.ensure_schedule(&seed).await?,
        // Unsupported legacy homes stay visible in the denominator;
        // discovery does not implement or touch their provider path.
        HomeBackupScheduleStep::Observe => {}
    }
    coverage.schedule_present = schedule_present(store, &seed).await?;
    coverage.latest_ready_at = latest_ready(backups, &seed, now).await?;
    Ok(coverage)
}

// formal: core — Refuse a stored schedule that belongs to another home. | home_backups::discovery_rules::home_backup_stored_schedule
async fn schedule_present<S: HomeBackupStore>(
    store: &S,
    seed: &HomeBackupSchedule,
) -> Result<bool, HomeBackupError> {
    let stored = store.get_schedule(&seed.id).await?;
    match home_backup_stored_schedule(
        stored.as_ref().map(|value| retirement_home(&value.home)),
        retirement_home(&seed.home),
    ) {
        HomeBackupStoredSchedule::Missing => Ok(false),
        HomeBackupStoredSchedule::Present => Ok(true),
        HomeBackupStoredSchedule::Foreign => Err(HomeBackupError::Conflict),
    }
}

// formal: core — Read the newest ready backup of exactly this home that is still retained. | home_backups::discovery_rules::home_backup_retained
async fn latest_ready(
    backups: &Collection<Document>,
    seed: &HomeBackupSchedule,
    now: &str,
) -> Result<Option<String>, HomeBackupError> {
    let row = backups
        .find_one(ready_filter(seed, home_backup_retained(now)))
        .sort(doc! {"cut.ready_at": -1, "_id": -1})
        .await
        .map_err(failed)?;
    Ok(row
        .map(read_backup)
        .transpose()
        .map_err(malformed)?
        .and_then(|value| value.cut.ready_at))
}

// formal: blocked — Select the ready backups of one exact home by one proved time comparison. | MongoDB aggregation | A stored expiry that is no timestamp yields null and never matches. | home_backup_discovery::the_queries_keep_their_exact_documents
pub fn ready_filter(seed: &HomeBackupSchedule, retained: HomeBackupTimeTest<'_>) -> Document {
    let mut comparison = Document::new();
    comparison.insert(
        retained.operator,
        vec![
            doc! {"$dateFromString": {"dateString": retained.time, "onError": null, "onNull": null}},
            doc! {"$dateFromString": {"dateString": retained.clock}},
        ],
    );
    doc! {
        "sandbox_id": &seed.id,
        "state": backup_state_name(HomeBackupState::Ready),
        "source.pvc_uid": &seed.home.home_source_id,
        "source.home_identity": &seed.home.home_identity,
        "$expr": comparison,
    }
}

// formal: blocked — Give each home mode its own stored name. | cma_runtime_wire HomeVolumeMode | The proof cannot read the wire type. | home_backup_discovery::every_home_mode_keeps_its_stored_name
pub fn home_mode_name(mode: HomeVolumeMode) -> &'static str {
    match mode {
        HomeVolumeMode::LegacySnapshot => "legacy_snapshot",
        HomeVolumeMode::NativeVctEmptyV1 => "native_vct_empty_v1",
        HomeVolumeMode::NativeVctFullHomeV2 => "native_vct_full_home_v2",
    }
}

// formal: blocked — Fill the first schedule of an attached home with its identity. | cma_runtime_wire home attachment | The attachment checks its own identity; an unusable one is refused before the schedule is filled. | store::home_backups::tests::discovery_tests::keyset_backfill_keeps_legacy_in_denominator_and_never_mutates_sandbox
fn first_schedule(
    sandbox: &str,
    attachment: HomeVolumeAttachment,
    now: &str,
) -> Result<HomeBackupSchedule, HomeBackupError> {
    let identity = attachment
        .identity()
        .map_err(|_| HomeBackupError::Invalid("invalid retained home identity"))?;
    Ok(HomeBackupSchedule {
        id: sandbox.into(),
        home: HomeBackupHome {
            mode: home_mode_name(attachment.request.policy.mode).into(),
            home_source_id: attachment.receipt.storage_generation,
            home_identity: identity,
            source_reference: Some(attachment.receipt.storage_reference),
        },
        state: HomeBackupScheduleState::Active,
        next_due_at: now.into(),
        last_ready_at: None,
        last_ready_backup_id: None,
        lease: None,
        next_fence: 1,
        in_flight: None,
        revision: 1,
    })
}
