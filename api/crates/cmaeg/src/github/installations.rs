use super::*;

impl Gateway {
    pub(super) async fn installation(
        &self,
        owner: &str,
        mut binding: Binding,
        incoming: LifecycleDelivery<'_>,
    ) -> Result<(Receipt, bool), Error> {
        let LifecycleDelivery {
            integration,
            received_at,
            receipt_id,
            delivery_id,
            fingerprint,
            event,
            payload,
            body,
        } = incoming;
        let previous_version = binding.version;
        let transition = apply_lifecycle_event(&binding.scope(), event, payload)?;
        binding.apply_scope(transition.scope);
        let receipt = Receipt {
            receipt_id,
            app_ref: binding.app_ref.clone(),
            installation_id: Some(binding.installation_id),
            delivery_id: delivery_id.into(),
            repository_id: transition.repository_id,
            event: event.into(),
            action: Some(transition.action),
            status: "ignored".into(),
            reason: None,
            received_at,
            raw_body_expires_at: received_at + 7 * 86400,
            retained_until: Some(received_at + 7 * 86400),
            body_sha256: fingerprint.into(),
            task_ids: Vec::new(),
            authority_revision: binding.authority_revision,
            dispatch: None,
        };
        if !transition.authority_changed {
            return self.persist(owner, integration, receipt, body, None).await;
        }
        let delivery = Delivery {
            receipt: receipt.clone(),
            raw_body_records: self.store.source(owner, &receipt, body).await?,
            dispatch: None,
        };
        if let Err(error) = self
            .store
            .commit_with_authority(owner, &binding, integration, previous_version, &delivery)
            .await
        {
            return match self
                .store
                .read::<Delivery>(&receipt.receipt_id, "delivery")
                .await
            {
                Ok((_, committed)) => duplicate(committed, event, fingerprint),
                Err(Error::NotFound) if matches!(error, Error::Retry) => Err(Error::Retry),
                _ => Err(Error::Unavailable),
            };
        }
        Ok((receipt, true))
    }
}
