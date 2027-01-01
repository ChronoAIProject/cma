//! Retain complete provider prefixes without exposing a partial routed set.
use super::*;
use crate::InventoryCursor;
use cma_sandbox_contract::home_inventory::{
    classify_home_inventory_row, HomeInventoryRoute, HomeInventoryRowDisposition,
};
use std::collections::BTreeSet;

pub(super) struct Cursor {
    router: RoutedHomeVolumes,
    route: Option<HomeInventoryRoute>,
    child: Option<Box<dyn InventoryCursor<HomeVolumeAttachment>>>,
    items: Vec<HomeVolumeAttachment>,
    volumes: BTreeSet<String>,
}

impl Cursor {
    // formal: no decision — Initialize the original router, Local route, unset child and empty retained prefix.
    pub(super) fn new(router: RoutedHomeVolumes) -> Self {
        Self {
            router,
            route: Some(HomeInventoryRoute::Local),
            child: None,
            items: vec![],
            volumes: BTreeSet::new(),
        }
    }
}

#[async_trait::async_trait]
impl InventoryCursor<HomeVolumeAttachment> for Cursor {
    // formal: core — Advance after an unconfigured or accepted route and publish after both routes are handled. | Provider cursor and awaited inventory | Keep the original pending reads, retries and accepted prefix while advancing by the checked route order. | cma_sandbox_contract::home_inventory::HomeInventoryRoute::next
    async fn advance(&mut self) -> Result<Option<Vec<HomeVolumeAttachment>>> {
        let Some(current) = self.route else {
            return Ok(Some(std::mem::take(&mut self.items)));
        };
        let route = match current {
            HomeInventoryRoute::Local => &self.router.local,
            HomeInventoryRoute::Native => &self.router.native,
        };
        let Some(route) = route else {
            self.route = current.next();
            return Ok(None);
        };
        if self.child.is_none() {
            self.child = route.store.inventory_cursor();
        }
        let items = match &mut self.child {
            Some(child) => child.advance().await?,
            None => Some(route.store.inventory().await?),
        };
        let Some(items) = items else { return Ok(None) };
        // The child returned its complete set; a rejected route must start
        // again, never reuse a drained child or expose its invalid result.
        self.child = None;
        self.accept_route(&items, current)?;
        self.route = current.next();
        Ok(None)
    }
}

impl Cursor {
    // formal: core — Validate each attachment before selecting its route and rejecting repeated volumes. | Provider-scoped attachment validation and staged row collection | Feed the original classification, prior row comparison and tentative volume insertion into the checked rule, and publish the accepted prefix only after all rows succeed. | cma_sandbox_contract::home_inventory::classify_home_inventory_row
    fn accept_route(
        &mut self,
        items: &[HomeVolumeAttachment],
        current: HomeInventoryRoute,
    ) -> Result<()> {
        // Validate a complete route atomically before retaining its prefix.
        let mut volumes = self.volumes.clone();
        let mut accepted = Vec::new();
        for attachment in items {
            attachment.validate_for(&attachment.request.sandbox_id)?;
            let disposition = classify_home_inventory_row(
                current,
                self.router.is_native(&attachment.request)?,
                || self.items.iter().any(|prior| prior == attachment),
                || volumes.insert(attachment.request.volume_id.clone()),
            );
            match disposition {
                HomeInventoryRowDisposition::Accept => accepted.push(attachment.clone()),
                HomeInventoryRowDisposition::SkipOverlap => {}
                HomeInventoryRowDisposition::OutsideRoute => {
                    return Err(rejected("home inventory is outside its recorded cluster"));
                }
                HomeInventoryRowDisposition::DuplicateVolume => {
                    return Err(rejected(
                        "home inventory repeats an allocation across providers",
                    ));
                }
            }
        }
        self.items.extend(accepted);
        self.volumes = volumes;
        Ok(())
    }
}
