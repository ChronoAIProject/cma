use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::api::{ListParams, ObjectList};
use std::collections::BTreeSet;

use super::home_inventory_policy::{durable_home_cursor, durable_home_volume_identity};

pub struct HomeInventory<T> {
    params: ListParams,
    cursors: BTreeSet<String>,
    volumes: BTreeSet<String>,
    items: Vec<T>,
}

#[derive(Debug)]
pub enum HomeInventoryError<E> {
    Claim(E),
    Rejected(&'static str),
}

impl<T> HomeInventory<T> {
    // formal: no decision — Construct the original controller-scoped Kubernetes query and empty checkpoint.
    pub fn new(controller: &str) -> Self {
        let params = ListParams::default()
            .labels(&format!("cma/home-managed-by={controller}"))
            .limit(200);
        Self {
            params,
            cursors: BTreeSet::new(),
            volumes: BTreeSet::new(),
            items: Vec::new(),
        }
    }

    // formal: no decision — Borrow the next query without changing the checkpoint.
    pub fn list_params(&self) -> &ListParams {
        &self.params
    }

    // formal: core — Apply typed claim validation and the two inventory rules before committing the page. | provider::home_inventory_policy::durable_home_cursor
    pub fn accept_page<E>(
        &mut self,
        page: ObjectList<PersistentVolumeClaim>,
        mut attachment: impl FnMut(&PersistentVolumeClaim) -> Result<(String, T), E>,
    ) -> Result<Option<Vec<T>>, HomeInventoryError<E>> {
        let mut volumes = self.volumes.clone();
        let mut items = Vec::new();
        for claim in page.items {
            let (volume_id, item) = attachment(&claim).map_err(HomeInventoryError::Claim)?;
            let prior = volumes.get(&volume_id).map(String::as_str);
            durable_home_volume_identity(&volume_id, prior)
                .map_err(HomeInventoryError::Rejected)?;
            volumes.insert(volume_id);
            items.push(item);
        }
        let observed = page.metadata.continue_.as_deref();
        let prior = observed
            .and_then(|token| self.cursors.get(token))
            .map(String::as_str);
        let next = durable_home_cursor(observed, prior).map_err(HomeInventoryError::Rejected)?;

        // No checkpoint changes until the whole page has validated.
        self.items.extend(items);
        self.volumes = volumes;
        if let Some(cursor) = next {
            self.params = self.params.clone().continue_token(cursor);
            self.cursors.insert(cursor.to_owned());
            Ok(None)
        } else {
            Ok(Some(std::mem::take(&mut self.items)))
        }
    }
}
