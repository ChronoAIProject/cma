use super::*;

impl NativePreparedWorkerV2 {
    pub(super) async fn refill_one_slot(
        &self,
        lane: WarmPoolLane,
        img: &str,
        pool_id: &str,
        template_name: &str,
        now_ms: i64,
    ) -> Result<RefillOutcome, String> {
        if !self.can_mutate_lane(lane) {
            return Ok(RefillOutcome::Stopped);
        }
        let sid = SandboxId::generate();
        let home_req = self.buffer.reserve_home_request(lane, img, &sid).await?;
        home_req.validate().map_err(|e| e.to_string())?;
        if !self.can_mutate_lane(lane) {
            return Ok(RefillOutcome::Stopped);
        }
        let guard = PreparedRefillGuardInput {
            sandbox_id: sid.clone(),
            op_id: format!("prepared-refill:{}", sid.as_str()),
            op_fence: 1,
            generation: 1,
            pool_id: pool_id.to_owned(),
            now_ms,
        };
        let r = self
            .store
            .tx_select_pool_for_prepared_refill(&guard)
            .await
            .map_err(|e| e.to_string())?;
        if !self.can_mutate_lane(lane) {
            self.activate_cleanup(&r, &sid, None, now_ms).await?;
            return Ok(RefillOutcome::Aborted);
        }
        let fence = V2ClaimFence {
            op_id: r.op_id.clone(),
            op_fence: r.op_fence,
            claim_key: r.claim_key.clone(),
            claim_name: r.claim_name.clone(),
        };
        let claim_req = V2ClaimRequest {
            wait_for_member_ready: true,
            sandbox_id: sid.as_str().to_owned(),
            pool_id: r.pool_id.clone(),
            template_name: template_name.to_owned(),
            authority: ClaimAuthority {
                pool_id: r.pool_id.clone(),
                sandbox_id: sid.as_str().to_owned(),
                fence,
            },
            home_volume_request: home_req,
            runtime_generation: 1,
        };
        let authority = match self.adapter.claim_and_adopt_once(&claim_req).await {
            Ok(authority) => authority,
            Err(error) => {
                tracing::warn!(
                    sandbox_id = sid.as_str(),
                    pool_id = %r.pool_id,
                    op_fence = r.op_fence,
                    %error,
                    "prepared buffer v2 claim/adopt aborted; activating PoolClaimCleanup"
                );
                self.activate_cleanup(&r, &sid, None, now_ms).await?;
                return Ok(RefillOutcome::Aborted);
            }
        };
        let slot = PreparedSlotAdoption {
            lane,
            sandbox_id: &sid,
            image: img,
            authority: &authority,
            claim: &r,
            now_ms,
        };
        match self
            .buffer
            .commit_claimed_slot(self.store.as_ref(), slot)
            .await
        {
            Ok(decremented_pool_id) => {
                if let Some(pid) = decremented_pool_id {
                    self.wake.warm_pool_committed(&pid);
                }
                self.wake.lane_notify(WorkKind::PreparedBuffer).notify_one();
                Ok(RefillOutcome::Refilled)
            }
            Err(error) => {
                self.activate_cleanup(&r, &sid, Some(&authority.sandbox_name), now_ms)
                    .await?;
                Err(error.to_string())
            }
        }
    }

    async fn activate_cleanup(
        &self,
        receipt: &ClaimGuardReceipt,
        sid: &SandboxId,
        member: Option<&str>,
        now_ms: i64,
    ) -> Result<(), String> {
        let out = self
            .store
            .tx_activate_pool_claim_cleanup_on_abort(&receipt.debt_key, member, now_ms)
            .await
            .map_err(|e| e.to_string())?;
        match out {
            GuardOutcome::Applied(OutboxStatus::Pending)
            | GuardOutcome::Existing(OutboxStatus::Pending) => {
                self.wake.outbox_committed(sid.as_str());
                Ok(())
            }
            _ => Err("prepared claim cleanup is not pending".into()),
        }
    }
}
