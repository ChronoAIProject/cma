//! Upgrade and renew per-key upload authority within the quota reservation transaction.
use super::{
    object_authority::{self, Authority},
    quota::QuotaError,
    source_commit::source_marker,
};
use crate::document_artifacts::DocumentSourceReservation;
use mongodb::{
    bson::{doc, DateTime, Document},
    ClientSession, Collection,
};

// formal: blocked — MongoDB find_one, replace_one and insert_one supply the authority snapshot and matched_count. reclamation_marker and legacy_condition bind the source and upgrade selector. reservation_choice, renew_authority, recreate_authority, legacy_reservation and reservation_written cover the decoded source, reservation transitions and CAS result.
pub(super) async fn reserve(
    ledger: &Collection<Document>,
    source: &DocumentSourceReservation,
    charged: bool,
    generation_writes: bool,
    session: &mut ClientSession,
) -> Result<Option<Authority>, QuotaError> {
    let key = object_authority::key(source);
    let existing = ledger
        .find_one(doc! { "_id": &key })
        .session(&mut *session)
        .await?;
    let now = DateTime::now();
    use crate::rules::ReclamationMarker;
    let row = crate::rules::reclamation_marker(existing.map(|row| {
        let versioned = row.contains_key("authority_version");
        (row, versioned)
    }));
    let next = match row {
        ReclamationMarker::Current(row) => {
            let mut authority = Authority::decode(&row)?;
            let recreate = crate::rules::reservation_choice(&authority, source, charged)?;
            let expected = authority.condition();
            if recreate {
                authority.recreate(now)?;
            } else {
                authority.renew(now)?;
            }
            let updated = ledger
                .replace_one(expected, authority.encoded())
                .session(&mut *session)
                .await?;
            crate::rules::reservation_written(authority, updated.matched_count)?
        }
        ReclamationMarker::Legacy(row) => {
            let marker = Some(row == source_marker(source));
            let Some(published) =
                crate::rules::legacy_reservation(marker, charged, generation_writes)?
            else {
                return Ok(None);
            };
            let authority = Authority::initial(source, published, now);
            let upgraded = ledger
                .replace_one(
                    object_authority::legacy_filter(source),
                    authority.encoded(),
                )
                .session(&mut *session)
                .await?;
            crate::rules::reservation_written(authority, upgraded.matched_count)?
        }
        ReclamationMarker::Missing => {
            let Some(published) =
                crate::rules::legacy_reservation(None, charged, generation_writes)?
            else {
                return Ok(None);
            };
            let authority = Authority::initial(source, published, now);
            ledger
                .insert_one(authority.encoded())
                .session(session)
                .await?;
            authority
        }
    };
    Ok(Some(next))
}
