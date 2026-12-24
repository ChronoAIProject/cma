//! Read-only capacity checks may refuse, but never authorize a home.
use super::*;
use layer2_core::{admission::CapacityKind, SubjectId};

mod to_cma_core_store;
pub(in crate::store) use to_cma_core_store::check;
pub(in crate::store) use to_cma_core_store::Room;

/// A retry that can already see a full cap need not contend on settings again.
/// None always continues through settings protection and authoritative admission.
pub(in crate::store) async fn precheck_fresh_home(
    settings: &Collection<Document>,
    admissions: &Collection<Document>,
    sandboxes: &Collection<Document>,
    deployment_limit: u16,
    owner: &SubjectId,
    session: &mut ClientSession,
) -> Result<Option<CapacityKind>, mongodb::error::Error> {
    let Some(document) = settings
        .find_one(doc! {"_id": "platform"})
        .session(&mut *session)
        .await?
    else {
        return Ok(None);
    };
    if crate::store::settings::read_settings(document.clone()).is_err() {
        return Ok(None);
    }
    let Ok(policy) = crate::store::admission_ceilings::from_document(&document) else {
        return Ok(None);
    };
    let Some(limit) = policy.ceilings.effective_retained_homes(deployment_limit) else {
        return Ok(None);
    };
    match crate::store::registration_capacity::activation::read(admissions, Some(&mut *session))
        .await
    {
        Ok(true) => {}
        Ok(false) | Err(crate::store::registration_capacity::activation::Error::Unreadable(_)) => {
            return Ok(None)
        }
        Err(crate::store::registration_capacity::activation::Error::Driver(error)) => {
            return Err(error)
        }
    }
    let room = check(
        admissions,
        sandboxes,
        limit,
        policy.ceilings.existing_reserve.retained_homes.unwrap_or(0),
        owner,
        session,
    )
    .await?;
    Ok(matches!(room, Room::Full).then_some(CapacityKind::RetainedHomes))
}
