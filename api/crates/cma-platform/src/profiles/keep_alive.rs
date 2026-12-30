//! Preserve legacy Profile keep-alive precedence in the caller's transaction.

use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::rules::{
    binding_keeps_alive, catalogue_keep_alive, settings_fence_matched, CatalogueKeepAlive,
};
use crate::settings_storage::inactivity_fence::FenceError;

/// Bind the existing runtime and retained availability observations for one Sandbox.
#[async_trait::async_trait]
pub trait HistoricalKeepAlive {
    type Error: From<FenceError>;

    async fn binding(&self, session: &mut ClientSession) -> Result<Option<bool>, Self::Error>;

    fn decode_profile(&self, row: &Document) -> Result<bool, Self::Error>;

    async fn retained(&self, session: &mut ClientSession) -> Result<bool, Self::Error>;
}

// formal: blocked — The async availability port and MongoDB supply the binding, Profile and fence receipts. | rules::binding_keeps_alive, rules::catalogue_keep_alive, rules::settings_fence_matched
pub async fn legacy_keep_alive<P: HistoricalKeepAlive>(
    profiles: &Collection<Document>,
    profile_id: &str,
    port: &P,
    session: &mut ClientSession,
) -> Result<bool, P::Error> {
    if binding_keeps_alive(port.binding(session).await?) {
        return Ok(true);
    }
    let profile = profiles
        .find_one(doc! {"_id": profile_id})
        .session(&mut *session)
        .await
        .map_err(FenceError::Driver)?;
    let stored = profile
        .as_ref()
        .map(|row| port.decode_profile(row))
        .transpose()?;
    match catalogue_keep_alive(stored) {
        CatalogueKeepAlive::KeepAlive => return Ok(true),
        CatalogueKeepAlive::ReadRetained => return port.retained(session).await,
        CatalogueKeepAlive::Fence => {}
    }
    let result = profiles
        .update_one(
            doc! {"_id": profile_id},
            doc! {"$inc": {"inactivity_fence": 1_i64}},
        )
        .session(session)
        .await
        .map_err(FenceError::Driver)?;
    if !settings_fence_matched(result.matched_count) {
        return Err(FenceError::Conflict.into());
    }
    Ok(false)
}
