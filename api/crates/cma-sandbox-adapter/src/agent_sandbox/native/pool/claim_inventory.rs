//! Native provider binding for Claim discovery.

use super::{
    claims, model, rejected, unavailable, AgentSandboxConfig, AgentSandboxPools, NativePoolClaim,
    NativePoolClaimRequest, Result,
};
use cma_sandbox_contract::error::AdapterError;
use cma_sandbox_contract::inventory_cursor::{request, Child, InventoryCursor};
use crate::{
    claim_inventory_policy::{claim_inventory_list_allowed, InventoryPageError},
    native_claim_inventory::{self, ClaimInventory, ClaimInventoryError},
};
use kube::api::DynamicObject;

// formal: blocked — Validate the original decoded Claim receipt before accepting it in the page. | Kubernetes DynamicObject and retained Claim model | The original deployment and decoded request go through the exact receipt and authority validators. | agent_sandbox::native::pool::home_inventory_tests::claim_inventory_retries_a_deadline_or_invalid_later_page_atomically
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
    // formal: no decision — Pair the original pool with a fresh inventory checkpoint.
    pub(super) fn new(pools: AgentSandboxPools) -> Self {
        Self {
            pools,
            inventory: ClaimInventory::default(),
        }
    }
}

#[async_trait::async_trait]
impl InventoryCursor<NativePoolClaim> for Cursor {
    // formal: core — Apply the observed zero-LIST mode before reaching Kubernetes, then feed the original page into the retained checkpoint. | agent_sandbox::pool::claim_inventory_policy::claim_inventory_list_allowed
    async fn advance(&mut self) -> Result<Option<Vec<NativePoolClaim>>> {
        if !claim_inventory_list_allowed(self.pools.zero_list_enabled()) {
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

// formal: blocked — Map the exact Claim inventory variant and pass the original authority error through. | ClaimInventoryError with AdapterError payload | Keep missing and malformed requests distinct and preserve provider and page failure details. | agent_sandbox::native::pool::claim_inventory::tests::native_claim_inventory_error_mapping_keeps_original_details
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

// formal: blocked — Keep the original failure class and message for each inventory checkpoint error. | AdapterError conversion | Preserve all seven page refusals and their exact details. | agent_sandbox::native::pool::claim_inventory::tests::native_claim_inventory_error_mapping_keeps_original_details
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_claim_inventory_error_mapping_keeps_original_details() {
        let missing = claim_error(ClaimInventoryError::MissingRequest);
        assert!(matches!(
            missing,
            AdapterError::Rejected(detail) if detail == "native claim has no allocation request"
        ));
        let malformed = claim_error(ClaimInventoryError::InvalidRequest);
        assert!(matches!(
            malformed,
            AdapterError::Rejected(detail) if detail == "native claim allocation request is invalid"
        ));
        let authority = claim_error(ClaimInventoryError::Authority(
            AdapterError::AtCapacity("synthetic authority error".into()),
        ));
        assert!(matches!(
            authority,
            AdapterError::AtCapacity(detail) if detail == "synthetic authority error"
        ));
        for (page, expected) in [
            (
                InventoryPageError::MissingVersion,
                unavailable("native cleanup inventory has no version"),
            ),
            (
                InventoryPageError::VersionChanged,
                unavailable("native cleanup inventory changed between pages"),
            ),
            (
                InventoryPageError::MissingIdentity,
                rejected("native cleanup object has no UID"),
            ),
            (
                InventoryPageError::RepeatedIdentity,
                rejected("native cleanup inventory repeats an identity"),
            ),
            (
                InventoryPageError::IdentityLimit,
                unavailable("native cleanup inventory exceeds its bound"),
            ),
            (
                InventoryPageError::ContinuationDidNotAdvance,
                unavailable("native cleanup inventory did not advance"),
            ),
            (
                InventoryPageError::PageLimit,
                unavailable("native cleanup inventory exceeds its page bound"),
            ),
        ] {
            let actual = claim_error(ClaimInventoryError::Page(page));
            assert_eq!(std::mem::discriminant(&actual), std::mem::discriminant(&expected));
            assert_eq!(actual.to_string(), expected.to_string());
        }
    }
}
