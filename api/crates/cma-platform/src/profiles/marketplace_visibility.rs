use super::{
    MarketplaceError, MarketplaceLocator, MarketplaceRevision, ProfileCapacityBounds, ProfileError,
    ProfileVisibility, PublicValueScanner,
};
use cma_types::SubjectId;
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Document};

use super::default_profiles::SYSTEM_OWNER;
use super::marketplace_support::{
    collections_for_locator, decode_profile, decode_revision, driver_error, publication_metadata,
    MarketplaceReadBackend, ProfileCollections, StoredProfile,
};
use cma_kit_mongo::record_bson;

use crate::rules::{
    marketplace_publication_matches, marketplace_publication_scan_allowed,
    marketplace_revision_step, marketplace_visibility_plan, operator_retirable_profile,
    retirement_write_matched, MarketplaceRevisionRefusal, MarketplaceVisibilityPlan,
};

const VISIBILITY_ATTEMPTS: usize = 5;

fn validation_error(error: ProfileError) -> MarketplaceError {
    MarketplaceError::Validation(error.code.into())
}

// formal: core — Scan the published revisions in order and apply the exact announcement and continuity checks. | rules::marketplace_revision_step
async fn validate_revisions<B: MarketplaceReadBackend>(
    target: ProfileCollections<'_>,
    id: &str,
    expected_revision: u32,
    expected_published_at: Option<&str>,
    bounds: ProfileCapacityBounds,
    scanner: &dyn PublicValueScanner,
) -> Result<(), MarketplaceError> {
    if !marketplace_publication_scan_allowed(expected_revision) {
        return Err(MarketplaceError::Unpublished);
    }
    let mut documents = target
        .revisions
        .find(doc! { "profile_id": id })
        .sort(doc! { "revision": 1 })
        .await
        .map_err(driver_error)?;
    let mut seen = 0_u32;
    let mut latest_published_at = None;
    while let Some(document) = documents.try_next().await.map_err(driver_error)? {
        let revision = decode_revision::<B>(target.kind, &document)?;
        let next = marketplace_revision_step(seen, revision.address().2).map_err(|error| {
            let message = match error {
                MarketplaceRevisionRefusal::Overflow => "profile revision sequence overflowed",
                MarketplaceRevisionRefusal::Discontinuity => {
                    "published profile revisions are not contiguous"
                }
            };
            MarketplaceError::Corrupt(message.into())
        })?;
        match &revision {
            MarketplaceRevision::Agent(revision) => {
                revision.content.validate().map_err(validation_error)?;
            }
            MarketplaceRevision::Workspace(revision) => {
                revision.content.validate().map_err(validation_error)?;
            }
            MarketplaceRevision::Sandbox(revision) => {
                revision
                    .content
                    .validate(bounds)
                    .map_err(validation_error)?;
                revision
                    .content
                    .validate_public_values(scanner)
                    .await
                    .map_err(MarketplaceError::PublicValues)?;
            }
        }
        seen = next;
        latest_published_at = Some(revision.address().3.to_string());
    }
    if !marketplace_publication_matches(
        expected_revision,
        seen,
        expected_published_at,
        latest_published_at.as_deref(),
    ) {
        return Err(MarketplaceError::Corrupt(
            "profile publication metadata disagrees with its revisions".into(),
        ));
    }
    Ok(())
}

// formal: core — Read exactly the requested owner and Profile coordinates before invoking the selected codec. | rules::marketplace_owned_lookup_values
async fn owned_profile<B: MarketplaceReadBackend>(
    target: ProfileCollections<'_>,
    id: &str,
    owner: &SubjectId,
) -> Result<(Document, StoredProfile), MarketplaceError> {
    let document = target
        .profiles
        .find_one(super::lookup::marketplace_owned_filter(id, owner.as_str()))
        .await
        .map_err(driver_error)?
        .ok_or(MarketplaceError::NotFound)?;
    let profile = decode_profile::<B>(target.kind, &document)?;
    Ok((document, profile))
}

// formal: core — Check the protected owner before reading, apply the verified scan and warmup actions, and require one matched update. | rules::marketplace_visibility_plan
pub(super) async fn set_profile_visibility<B: MarketplaceReadBackend>(
    store: &B,
    owner: &SubjectId,
    locator: &MarketplaceLocator,
    visibility: ProfileVisibility,
    updated_at: String,
    bounds: ProfileCapacityBounds,
    scanner: &dyn PublicValueScanner,
) -> Result<(), MarketplaceError> {
    operator_retirable_profile(owner.as_str(), SYSTEM_OWNER, MarketplaceError::Forbidden)?;
    let target = collections_for_locator(store, locator);
    for attempt in 0..VISIBILITY_ATTEMPTS {
        if attempt > 0 {
            tokio::task::yield_now().await;
        }
        let (document, profile) = owned_profile::<B>(target, locator.as_str(), owner).await?;
        let plan =
            marketplace_visibility_plan(profile.internal(), locator.kind(), visibility.as_str());
        if matches!(plan, MarketplaceVisibilityPlan::Refuse) {
            return Err(MarketplaceError::NotFound);
        }
        let publication = publication_metadata::<B>(&document)?;
        if matches!(plan, MarketplaceVisibilityPlan::ScanBeforeWrite) {
            validate_revisions::<B>(
                target,
                locator.as_str(),
                publication.revision,
                publication.published_at.as_deref(),
                bounds,
                scanner,
            )
            .await?;
        }
        let current_visibility =
            record_bson(&profile.visibility()).map_err(MarketplaceError::Corrupt)?;
        let next_visibility = record_bson(&visibility).map_err(MarketplaceError::Corrupt)?;
        let mut changed = doc! {
            "visibility": next_visibility.clone(),
            "record.visibility": next_visibility,
            "updated_at": &updated_at,
            "record.updated_at": &updated_at,
        };
        if matches!(plan, MarketplaceVisibilityPlan::WriteWithWarmupDisabled) {
            changed.insert("record.availability.warmup_enabled", false);
            // Older Profiles have no policy object; materialize all defaults.
            if let StoredProfile::Sandbox(profile) = &profile {
                changed.insert(
                    "record.availability.warmup_count",
                    i32::from(profile.availability.warmup_count),
                );
                changed.insert(
                    "record.availability.always_keep_alive",
                    profile.availability.always_keep_alive,
                );
            }
        }
        let result = target
            .profiles
            .update_one(
                doc! {
                    "_id": locator.as_str(),
                    "owner": owner.as_str(),
                    "document_schema_version": B::SCHEMA_VERSION,
                    "last_revision": i64::from(publication.revision),
                    "visibility": current_visibility.clone(),
                    "record.visibility": current_visibility,
                    "draft_version": document.get_i64("draft_version").map_err(|error| MarketplaceError::Corrupt(error.to_string()))?,
                },
                doc! { "$set": changed },
            )
            .await
            .map_err(driver_error)?;
        if retirement_write_matched(result.matched_count) {
            return Ok(());
        }
    }
    Err(MarketplaceError::Unavailable(
        "profile kept changing while visibility was updated".into(),
    ))
}
