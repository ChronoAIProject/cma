//! Same-snapshot readback of a maintenance commit.

use futures_util::future::BoxFuture;
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxStoreError};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession, Collection,
};

pub mod rules;
use rules::{maintenance_readback_event, maintenance_readback_query};

/// Confirms one event on the snapshot session. The future is boxed, so it can move between worker threads.
pub type ConfirmEvent<C> =
    for<'a> fn(
        &'a C,
        &'a SandboxEvent,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<SandboxEvent>, SandboxStoreError>>;

// formal: core — Read the receipt's Sandbox and qualify its event on the same snapshot session. | sandbox_storage::maintenance_reconciliation::rules::maintenance_readback_event
pub async fn reconcile<C>(
    context: &C,
    sandboxes: &Collection<Document>,
    session: &mut ClientSession,
    expected: &Sandbox,
    event: Option<&SandboxEvent>,
    decode: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    confirm_event: ConfirmEvent<C>,
) -> Result<bool, SandboxStoreError> {
    let (field, value) = maintenance_readback_query(expected.id.as_str());
    let actual = sandboxes
        .find_one(doc! { field: value })
        .read_concern(ReadConcern::snapshot())
        .session(&mut *session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .as_ref()
        .map(decode)
        .transpose()?;
    let Some(event) =
        maintenance_readback_event(expected, actual.as_ref(), event, |actual, expected| {
            actual == expected
        })
    else {
        return Ok(false);
    };
    Ok(confirm_event(context, event, session).await?.is_some())
}
