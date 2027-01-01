//! Resumable native Home discovery through the Claim, Sandbox and PVC.

use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::api::DynamicObject;
use std::{collections::VecDeque, ops::AsyncFnOnce};

use super::home_inventory_policy::{
    home_inventory_attachment_refusal, home_inventory_reads_child, AttachmentRefusal,
};

pub struct NativeHomeInventory<C, O, H> {
    pending: VecDeque<C>,
    origin: Option<O>,
    member: Option<Option<DynamicObject>>,
    volume: Option<Option<PersistentVolumeClaim>>,
    homes: Vec<H>,
}

impl<C, O, H> Default for NativeHomeInventory<C, O, H> {
    // formal: no decision — Construct an empty native discovery checkpoint.
    fn default() -> Self {
        Self {
            pending: VecDeque::new(),
            origin: None,
            member: None,
            volume: None,
            homes: Vec::new(),
        }
    }
}

impl<C, O, H> NativeHomeInventory<C, O, H> {
    // formal: no decision — Preserve the completed legacy prefix.
    pub fn accept_legacy(&mut self, homes: Vec<H>) {
        self.homes = homes;
    }

    // formal: no decision — Retain the complete Claim list in its original order.
    pub fn accept_claims(&mut self, claims: Vec<C>) {
        self.pending = claims.into();
    }

    // formal: no decision — Clear this item's observations without consuming its Claim.
    fn forget_observations(&mut self) {
        self.origin = None;
        self.member = None;
        self.volume = None;
    }

    // formal: no decision — Consume the current Claim and clear its observations.
    fn finish_item(&mut self) {
        self.pending.pop_front();
        self.forget_observations();
    }

    // formal: blocked — Advance the native Claim, member and volume checkpoint at the existing boundaries. | Tokio join and typed provider observations | Carry missing and present results distinctly, preserve the completed sibling across cancellation, and invalidate both only on a typed rejection. | native_home_inventory::native_home_inventory_preserves_the_checkpoint
    pub async fn advance<E>(
        &mut self,
        qualifies_claim: impl FnOnce(&C) -> Result<bool, E>,
        read_origin: impl AsyncFnOnce(&C) -> Result<Option<O>, E>,
        attachment_names: impl for<'a> FnOnce(&'a O) -> Result<(&'a str, String), E>,
        read_member: impl AsyncFnOnce(&str) -> Result<Option<DynamicObject>, E>,
        read_volume: impl AsyncFnOnce(&str) -> Result<Option<PersistentVolumeClaim>, E>,
        qualify_attachment: impl FnOnce(
            &O,
            Option<DynamicObject>,
            Result<Option<PersistentVolumeClaim>, E>,
        ) -> Result<Option<H>, AttachmentRefusal<E>>,
    ) -> Result<Option<Vec<H>>, E> {
        let Some(claim) = self.pending.front() else {
            return Ok(Some(std::mem::take(&mut self.homes)));
        };
        if !qualifies_claim(claim)? {
            self.finish_item();
            return Ok(None);
        }
        let Some(origin) = &self.origin else {
            self.origin = read_origin(claim).await?;
            if self.origin.is_none() {
                self.finish_item();
            }
            return Ok(None);
        };

        let (name, storage) = attachment_names(origin)?;
        let (member, volume) = (&mut self.member, &mut self.volume);
        let (member_result, volume_result) = tokio::join!(
            async {
                if home_inventory_reads_child(member) {
                    *member = Some(read_member(name).await?);
                }
                Ok::<(), E>(())
            },
            async {
                if home_inventory_reads_child(volume) {
                    *volume = Some(read_volume(&storage).await?);
                }
                Ok::<(), E>(())
            }
        );
        member_result?;
        let result = qualify_attachment(
            origin,
            member.as_ref().unwrap().clone(),
            volume_result.map(|()| volume.as_ref().unwrap().clone()),
        );
        match result {
            Ok(Some(home)) => self.homes.push(home),
            Ok(None) => {}
            Err(refusal) => {
                let (error, reset) = home_inventory_attachment_refusal(refusal);
                if reset {
                    self.forget_observations();
                }
                return Err(error);
            }
        }
        self.finish_item();
        Ok(None)
    }
}
