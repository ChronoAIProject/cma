use super::*;
use mongodb::bson::{doc, Document};
use mongodb::Collection;

pub(in crate::sandbox::worker_tests) type AfterClaimDeletion =
    Box<dyn Fn(NativePoolClaim) -> futures_util::future::BoxFuture<'static, ()> + Send + Sync>;

pub(super) struct HomeDebt {
    rows: Collection<Document>,
    key: String,
    provider: InMemoryHostedBackend,
    runtime: Option<Arc<dyn HostedBackend>>,
    after_claim_deletion: Option<AfterClaimDeletion>,
}

impl HomeDebt {
    async fn require_live_checkpoint(&self, plan: &NativePoolCleanup) {
        assert_eq!(
            self.rows.count_documents(doc! {
                "_id": &self.key,
                "sandbox_id": &plan.request.home.sandbox_id,
                "status": "pending",
                "$expr": {"$gt": ["$claim.expires_at_ms", {"$toLong": "$$NOW"}]},
                "home_cleanup_checkpoints.plan": mongodb::bson::serialize_to_document(plan).unwrap(),
            }).await.unwrap(),
            1,
            "the real outbox must checkpoint the exact original Claim and PVC before deletion"
        );
    }

    async fn require_compute_absence(
        &self,
        home: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<()> {
        if self
            .provider
            .inventory()
            .await?
            .iter()
            .any(|runtime| runtime.sandbox_id == home.sandbox_id)
        {
            return Err(AdapterError::Unavailable(
                "fixture provider still reports a Sandbox process".into(),
            ));
        }
        Ok(())
    }
}

impl Pools {
    pub(in crate::sandbox::worker_tests) fn require_home_debt_checkpoint(
        &self,
        rows: Collection<Document>,
        key: String,
        provider: InMemoryHostedBackend,
        after_claim_deletion: Option<AfterClaimDeletion>,
    ) {
        assert!(self
            .outbox_debt
            .set(HomeDebt {
                rows,
                key,
                provider,
                runtime: None,
                after_claim_deletion,
            })
            .is_ok());
    }

    pub(in crate::sandbox::worker_tests) fn require_active_home_debt_checkpoint(
        &self,
        rows: Collection<Document>,
        key: String,
        provider: InMemoryHostedBackend,
        runtime: Arc<dyn HostedBackend>,
    ) {
        assert!(self
            .outbox_debt
            .set(HomeDebt {
                rows,
                key,
                provider,
                runtime: Some(runtime),
                after_claim_deletion: None,
            })
            .is_ok());
    }

    // The provider can assign the member and create its PVC after Create loses
    // its response and before the control plane has observed the assignment.
    pub(in crate::sandbox::worker_tests) fn assign_unpublished_member(&self) -> NativePoolClaim {
        let mut stored = self.claim.lock().unwrap();
        let claim = stored
            .as_mut()
            .expect("the provider accepted the original Claim");
        let member = claim
            .sandbox_name
            .get_or_insert_with(|| "warm-member".into());
        assert_eq!(member.as_str(), "warm-member");
        let mut disk = self.disk.lock().unwrap();
        let original = attachment_for_claim(claim);
        assert!(disk.as_ref().is_none_or(|existing| existing == &original));
        *disk = Some(original);
        claim.clone()
    }

    pub(super) fn plan_outbox_cleanup(
        &self,
        prior: &NativePoolCleanup,
    ) -> layer3_adapter::Result<NativePoolCleanup> {
        prior.validate()?;
        let mut observed = prior.clone();
        if let Some(claim) = self.claim.lock().unwrap().as_ref() {
            assert_eq!(claim.request, prior.request);
            if let Some(original) = prior.claim.as_ref() {
                assert_eq!(original.uid, claim.uid);
                assert_eq!(original.name, claim.name);
                if original.sandbox_name.is_some() {
                    assert_eq!(original.sandbox_name, claim.sandbox_name);
                }
            }
            observed.claim = Some(claim.clone());
        }
        if let Some(attachment) = self.disk.lock().unwrap().as_ref() {
            let origin = attachment.receipt.native_authority.as_ref().unwrap();
            assert_eq!(observed.claim.as_ref(), Some(&origin.claim));
            let member = NativePoolMember {
                name: origin.claim.sandbox_name.clone().unwrap(),
                uid: origin.sandbox_uid.clone(),
                pvc_uid: Some(origin.pvc_uid.clone()),
            };
            if let Some(previous) = observed
                .members
                .iter_mut()
                .find(|item| item.name == member.name)
            {
                assert_eq!(previous.uid, member.uid);
                if previous.pvc_uid.is_none() {
                    previous.pvc_uid = member.pvc_uid;
                } else {
                    assert_eq!(previous.pvc_uid, member.pvc_uid);
                }
            } else {
                observed.members.push(member);
            }
        }
        observed.validate()?;
        Ok(observed)
    }

    pub(super) async fn clean_checkpointed_home(
        &self,
        debt: &HomeDebt,
        plan: &NativePoolCleanup,
    ) -> layer3_adapter::Result<()> {
        debt.require_live_checkpoint(plan).await;
        assert_eq!(self.plan_outbox_cleanup(plan)?, *plan);
        let removed_claim = self.claim.lock().unwrap().take();
        if let Some(claim) = removed_claim {
            assert_eq!(plan.claim.as_ref(), Some(&claim));
            if let Some(after_deletion) = &debt.after_claim_deletion {
                after_deletion(claim).await;
            }
            self.lose("remove-claim")?;
        }
        assert!(self.claim.lock().unwrap().is_none());
        if let Some(runtime) = &debt.runtime {
            for member in &plan.members {
                let handle =
                    RuntimeHandle::new(format!("agent-sandbox:{}:{}", member.name, member.uid));
                runtime.teardown(&handle).await?;
            }
        }
        debt.require_compute_absence(&plan.request.home).await?;
        let removed_pvc = self.disk.lock().unwrap().take().is_some();
        if removed_pvc {
            self.lose("remove-pvc")?;
        }
        self.lose("cleanup")
    }

    pub(super) async fn confirm_checkpointed_home_absent(
        &self,
        debt: &HomeDebt,
        home: &HomeVolumeAttachment,
    ) -> layer3_adapter::Result<()> {
        let plan = crate::sandbox::home::native_retirement_cleanup(home)?;
        debt.require_live_checkpoint(&plan).await;
        if self.claim.lock().unwrap().is_some() || self.disk.lock().unwrap().is_some() {
            return Err(AdapterError::Unavailable(
                "fixture provider still reports the original allocation".into(),
            ));
        }
        debt.require_compute_absence(&home.request).await?;
        self.lose("confirm-absence")
    }
}
