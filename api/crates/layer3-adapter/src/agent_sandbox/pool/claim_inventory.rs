//! Claim discovery retains pages; malformed pages never advance the cursor.
use super::{
    claims, cleanup_inventory::PageCursor, model, rejected, AgentSandboxConfig, AgentSandboxPools,
    NativePoolClaim, NativePoolClaimRequest, Result, OWNER_LABEL,
};
use crate::InventoryCursor;
use cma_sandbox_adapter::{inventory_claim_record, InventoryClaimRecord};
use kube::{api::DynamicObject, ResourceExt};

pub(super) fn parse_claim(
    config: &AgentSandboxConfig,
    claim: &DynamicObject,
) -> Result<Option<NativePoolClaim>> {
    let encoded = match inventory_claim_record(
        claim.labels().get(OWNER_LABEL).map(String::as_str),
        &config.deployment,
        claim
            .annotations()
            .get("cma/pool-claim-request")
            .map(String::as_str),
    ) {
        InventoryClaimRecord::Foreign => return Ok(None),
        InventoryClaimRecord::Missing => {
            return Err(rejected("native claim has no allocation request"))
        }
        InventoryClaimRecord::Decode(encoded) => encoded,
    };
    let request: NativePoolClaimRequest = serde_json::from_str(encoded)
        .map_err(|_| rejected("native claim allocation request is invalid"))?;
    let mut claim = claim.clone();
    claim.metadata.deletion_timestamp = None;
    let receipt = claims::receipt(&request, &claim)?;
    claims::verify_claim(&claim, &model::claim_for_receipt(config, &receipt)?)?;
    Ok(Some(receipt))
}

pub(super) struct Cursor {
    pools: AgentSandboxPools,
    pages: PageCursor,
    items: Vec<NativePoolClaim>,
}

impl Cursor {
    pub(super) fn new(pools: AgentSandboxPools) -> Self {
        Self {
            pools,
            pages: PageCursor::default(),
            items: vec![],
        }
    }
}

#[async_trait::async_trait]
impl InventoryCursor<NativePoolClaim> for Cursor {
    async fn advance(&mut self) -> Result<Option<Vec<NativePoolClaim>>> {
        if self.pools.zero_list_enabled() {
            return Err(super::unavailable(
                "native SandboxClaim LIST is disabled under Warm Pool v2 zero-LIST mode",
            ));
        }
        let page =
            crate::inventory_cursor::request(crate::inventory_cursor::Child::RouteList, async {
                self.pools
                    .claims
                    .list(&self.pages.params())
                    .await
                    .map_err(super::api_error)
            })
            .await?;
        let mut items = Vec::new();
        for claim in &page.items {
            if let Some(receipt) = parse_claim(&self.pools.config, claim)? {
                items.push(receipt);
            }
        }
        let complete = self.pages.accept(&page)?;
        self.items.extend(items);
        Ok(complete.then(|| std::mem::take(&mut self.items)))
    }
}
