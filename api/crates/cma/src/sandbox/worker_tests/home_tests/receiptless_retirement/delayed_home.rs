use super::*;

/// Once the provider accepts prepare, its write survives a disconnected caller.
pub(super) struct DelayedHome {
    pub(super) homes: Arc<Homes>,
    pub(super) completed: Arc<Notify>,
    pub(super) deleted: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl HomeVolumeStore for DelayedHome {
    fn allocation_scope(&self) -> Option<layer3_adapter::HomeVolumeScope> {
        self.homes.allocation_scope()
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        self.homes.inventory().await
    }

    async fn prepare(
        &self,
        request: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<HomeVolumeReceipt> {
        let request = request.clone();
        let homes = self.homes.clone();
        let completed = self.completed.clone();
        tokio::spawn(async move {
            let result = homes.prepare(&request).await;
            completed.notify_one();
            result
        })
        .await
        .unwrap()
    }

    async fn plan_dispatch<'a>(
        &'a self,
        request: &'a HomeVolumeRequest,
        operation: &'a str,
    ) -> layer3_adapter::Result<layer3_adapter::HomePreparation<'a>> {
        use layer3_adapter::HomePreparation;
        if let existing @ HomePreparation::Existing(_) =
            self.homes.plan_dispatch(request, operation).await?
        {
            return Ok(existing);
        }
        Ok(HomePreparation::Create(Box::pin(async move {
            let receipt = self.prepare(request).await?;
            let home = HomeVolumeAttachment {
                request: request.clone(),
                receipt: receipt.clone(),
            };
            let proof = serde_json::from_value(serde_json::json!({
            "home":home, "operation_id":operation, "provider_scope":self.allocation_scope(),
            "creation_resource_version":"1", "creation_response_sha256":layer3_adapter::provider_request_digest(&home)?,
        })).unwrap();
            Ok((receipt, Some(proof)))
        })))
    }

    async fn delete_original_home(
        &self,
        original: &layer3_adapter::HomeProvisionReceipt,
        operation: &str,
    ) -> layer3_adapter::Result<layer3_adapter::HomeDeleteReceipt> {
        let home = original.home();
        if !self.inventory().await?.contains(home) {
            return Err(AdapterError::Rejected(
                "original Home is absent or replaced".into(),
            ));
        }
        self.remove(&home.request, Some(&home.receipt)).await?;
        Ok(serde_json::from_value(serde_json::json!({
            "original": original, "operation_id":operation, "resource_version":"1",
            "response_sha256":layer3_adapter::provider_request_digest(&home.receipt)?,
        }))
        .unwrap())
    }

    async fn observe_home_finality(
        &self,
        delete: &layer3_adapter::HomeDeleteReceipt,
    ) -> layer3_adapter::Result<layer3_adapter::HomeFinalityReceipt> {
        if !self.inventory().await?.is_empty() {
            return Err(AdapterError::Unavailable(
                "original Home deletion is pending".into(),
            ));
        }
        Ok(serde_json::from_value(serde_json::json!({
            "delete": delete, "cleanup_scope":"namespaced_claim",
            "claim_absence_observation_sha256":layer3_adapter::provider_request_digest(&("cma.namespaced-home-claim-absence.v1", delete, 404_u16))?,
        })).unwrap())
    }

    async fn verify(&self, attachment: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        self.homes.verify(attachment).await
    }

    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        let receipt = receipt.expect("deletion must carry the observed allocation UID");
        let mut disks = self.homes.disks.lock().unwrap();
        if let Some(current) = disks.get(&request.volume_id) {
            assert_eq!(&current.request, request);
            if &current.receipt == receipt {
                disks.remove(&request.volume_id);
                self.deleted
                    .lock()
                    .unwrap()
                    .push(receipt.storage_generation.clone());
            }
        }
        Ok(())
    }
}
