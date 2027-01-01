//! Layer 3 binding for native claim discovery.

use super::{
    claims, model, rejected, unavailable, AgentSandboxConfig, AgentSandboxPools, NativePoolClaim,
    NativePoolClaimRequest, Result,
};
use cma_sandbox_contract::error::AdapterError;
use cma_sandbox_contract::inventory_cursor::{request, Child, InventoryCursor};
use crate::{
    claim_inventory_policy::InventoryPageError,
    native_claim_inventory::{self, ClaimInventory, ClaimInventoryError},
};
use kube::api::DynamicObject;

pub(super) fn parse_claim(
    config: &AgentSandboxConfig,
    claim: &DynamicObject,
) -> Result<Option<NativePoolClaim>> {
    native_claim_inventory::parse_claim(
        &config.deployment,
        claim,
        |request: NativePoolClaimRequest, observed| {
            let receipt = claims::receipt(&request, observed)?;
            claims::verify_claim(observed, &model::claim_for_receipt(config, &receipt)?)?;
            Ok(receipt)
        },
    )
    .map_err(claim_error)
}

pub(super) struct Cursor {
    pools: AgentSandboxPools,
    inventory: ClaimInventory<NativePoolClaim>,
}

impl Cursor {
    pub(super) fn new(pools: AgentSandboxPools) -> Self {
        Self {
            pools,
            inventory: ClaimInventory::default(),
        }
    }
}

#[async_trait::async_trait]
impl InventoryCursor<NativePoolClaim> for Cursor {
    async fn advance(&mut self) -> Result<Option<Vec<NativePoolClaim>>> {
        if self.pools.zero_list_enabled() {
            return Err(unavailable(
                "native SandboxClaim LIST is disabled under Warm Pool v2 zero-LIST mode",
            ));
        }
        let page =
            request(Child::RouteList, async {
                self.pools
                    .claims
                    .list(&self.inventory.params())
                    .await
                    .map_err(super::api_error)
            })
            .await?;
        self.inventory
            .accept(&page, |claim| parse_claim(&self.pools.config, claim))
            .map_err(claim_error)
    }
}

fn claim_error(error: ClaimInventoryError<AdapterError>) -> AdapterError {
    match error {
        ClaimInventoryError::MissingRequest => rejected("native claim has no allocation request"),
        ClaimInventoryError::InvalidRequest => {
            rejected("native claim allocation request is invalid")
        }
        ClaimInventoryError::Authority(error) => error,
        ClaimInventoryError::Page(error) => page_error(error),
    }
}

pub(super) fn page_error(error: InventoryPageError) -> AdapterError {
    match error {
        InventoryPageError::MissingVersion => {
            unavailable("native cleanup inventory has no version")
        }
        InventoryPageError::VersionChanged => {
            unavailable("native cleanup inventory changed between pages")
        }
        InventoryPageError::MissingIdentity => rejected("native cleanup object has no UID"),
        InventoryPageError::RepeatedIdentity => {
            rejected("native cleanup inventory repeats an identity")
        }
        InventoryPageError::IdentityLimit => {
            unavailable("native cleanup inventory exceeds its bound")
        }
        InventoryPageError::ContinuationDidNotAdvance => {
            unavailable("native cleanup inventory did not advance")
        }
        InventoryPageError::PageLimit => {
            unavailable("native cleanup inventory exceeds its page bound")
        }
    }
}
