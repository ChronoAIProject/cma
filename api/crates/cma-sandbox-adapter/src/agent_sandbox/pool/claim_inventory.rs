//! Claim discovery retains pages; malformed pages never advance the cursor.

use std::collections::BTreeSet;

use kube::{
    api::{DynamicObject, ListParams, ObjectList},
    Resource, ResourceExt,
};
use serde::de::DeserializeOwned;

use super::{
    claim_inventory_policy::{
        claim_inventory_annotation, claim_inventory_label, inventory_continuation,
        inventory_identity, inventory_next_page, inventory_registered_identity,
        inventory_snapshot_version, inventory_token_length, InventoryPageError,
    },
    OWNER_LABEL,
};

pub enum ClaimInventoryError<E> {
    MissingRequest,
    InvalidRequest,
    Authority(E),
    Page(InventoryPageError),
}

// formal: blocked — Read the exact deployment claim and preserve the original receipt validation. | Kubernetes DynamicObject and Serde JSON decode | Check the observed deployment and annotation byte count, decode the actual request, and pass the same copied object with its deletion timestamp cleared. | native_claim_inventory::claim_fixture_checks_original_request_and_deployment
pub fn parse_claim<R, T, E>(
    deployment: &str,
    claim: &DynamicObject,
    validate: impl FnOnce(R, &DynamicObject) -> Result<T, E>,
) -> Result<Option<T>, ClaimInventoryError<E>>
where
    R: DeserializeOwned,
{
    if !claim_inventory_label(
        claim.labels().get(OWNER_LABEL).map(String::as_str),
        deployment,
    ) {
        return Ok(None);
    }
    let encoded = claim
        .annotations()
        .get("cma/pool-claim-request")
        .filter(|value| claim_inventory_annotation(value.len()))
        .ok_or(ClaimInventoryError::MissingRequest)?;
    let request = serde_json::from_str(encoded).map_err(|_| ClaimInventoryError::InvalidRequest)?;
    let mut claim = claim.clone();
    claim.metadata.deletion_timestamp = None;
    validate(request, &claim)
        .map(Some)
        .map_err(ClaimInventoryError::Authority)
}

pub struct ClaimInventory<T> {
    pages: PageCursor,
    items: Vec<T>,
}

impl<T> Default for ClaimInventory<T> {
    // formal: no decision — Construct an empty claim inventory.
    fn default() -> Self {
        Self {
            pages: PageCursor::default(),
            items: Vec::new(),
        }
    }
}

impl<T> ClaimInventory<T> {
    // formal: no decision — Use the page cursor's current Kubernetes request.
    pub fn params(&self) -> ListParams {
        self.pages.params()
    }

    // formal: blocked — Decode a page completely before recording its checkpoint and release claims only on the terminal page. | Kubernetes ObjectList and collection checkpoint | Keep the page and accumulated claims unchanged on a parse or checkpoint refusal and retain the original record order. | native_claim_inventory::claim_cursor_retries_bad_later_page_without_advancing
    pub fn accept<E>(
        &mut self,
        page: &ObjectList<DynamicObject>,
        mut parse: impl FnMut(&DynamicObject) -> Result<Option<T>, E>,
    ) -> Result<Option<Vec<T>>, ClaimInventoryError<E>> {
        let mut items = Vec::new();
        for claim in &page.items {
            if let Some(receipt) = parse(claim).map_err(ClaimInventoryError::Authority)? {
                items.push(receipt);
            }
        }
        let complete = self.pages.accept(page).map_err(ClaimInventoryError::Page)?;
        self.items.extend(items);
        Ok(complete.then(|| std::mem::take(&mut self.items)))
    }
}

#[derive(Clone, Default)]
pub struct PageCursor {
    cursor: Option<String>,
    cursors: BTreeSet<String>,
    identities: BTreeSet<String>,
    version: Option<String>,
    pages: usize,
}

impl PageCursor {
    // formal: blocked — Issue the same bounded page size with the exact optional retained token. | Kubernetes ListParams | Forward the already qualified token unchanged. | native_claim_inventory::claim_cursor_retries_bad_later_page_without_advancing
    pub fn params(&self) -> ListParams {
        let params = ListParams::default().limit(200);
        self.cursor
            .as_ref()
            .map_or(params.clone(), |cursor| params.continue_token(cursor))
    }

    // formal: no decision — Move the observed inventory snapshot version to the successful caller.
    pub fn into_version(self) -> Option<String> {
        self.version
    }

    // formal: blocked — Validate snapshot version, UID set and token limits before replacing the saved checkpoint. | Kubernetes ObjectList and BTreeSet | Use the exact projected version, each raw UID and post-insertion count, and the continued page number. Leave the previous checkpoint intact on all refusal paths. | native_claim_inventory::claim_cursor_retries_bad_later_page_without_advancing
    pub fn accept<K>(&mut self, page: &ObjectList<K>) -> Result<bool, InventoryPageError>
    where
        K: Resource + Clone,
    {
        let mut next = self.clone();
        let version = inventory_snapshot_version(
            next.version.as_deref(),
            page.metadata.resource_version.as_deref(),
        )?;
        next.version = Some(version.to_owned());
        for object in &page.items {
            let uid = inventory_identity(object.meta().uid.as_deref())?;
            let inserted = next.identities.insert(uid.to_owned());
            inventory_registered_identity(inserted, next.identities.len())?;
        }
        next.pages += 1;
        next.cursor = inventory_continuation(page.metadata.continue_.as_deref()).map(str::to_owned);
        if let Some(cursor) = &next.cursor {
            if !inventory_token_length(cursor.len()) {
                return Err(InventoryPageError::ContinuationDidNotAdvance);
            }
            inventory_next_page(next.cursors.insert(cursor.clone()), next.pages)?;
        }
        let complete = next.cursor.is_none();
        *self = next;
        Ok(complete)
    }
}
