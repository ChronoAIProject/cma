//! Definitions that move to `cma-core-store`.

use super::*;

pub(in crate::store) enum Room {
    Available,
    Full,
    Unreadable,
}

pub(in crate::store) async fn check(
    admissions: &Collection<Document>,
    sandboxes: &Collection<Document>,
    mut limit: u32,
    reserve: u32,
    owner: &SubjectId,
    session: &mut ClientSession,
) -> Result<Room, mongodb::error::Error> {
    if reserve > 0
        && super::super::super::registration_capacity::is_public(admissions, owner, Some(session))
            .await?
    {
        limit = limit.saturating_sub(reserve);
    }
    if limit == 0 {
        return Ok(Room::Full);
    }
    let row = admissions
        .find_one(fence_key())
        .session(&mut *session)
        .await?;
    let pending = match pending_homes(row.as_ref()) {
        Ok(pending) => pending,
        Err(_) => return Ok(Room::Unreadable),
    };
    let available = u64::from(limit).saturating_sub(pending);
    if available == 0 {
        return Ok(Room::Full);
    }
    let live = sandboxes
        .count_documents(doc! {"retired_at": Bson::Null})
        .hint(mongodb::options::Hint::Name("sandboxes_global_live".into()))
        .limit(available)
        .max_time(Duration::from_secs(3))
        .session(session)
        .await?;
    Ok(if live >= available {
        Room::Full
    } else {
        Room::Available
    })
}
