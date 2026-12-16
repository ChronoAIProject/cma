use super::*;
use layer2_core::{sandbox::Sandbox, sandbox_usage::RetirementUsageLimits};
use layer3_adapter::{agent_sandbox::NativePoolHomeOrigin, provider_request_digest};

const OBSERVATIONS: &str = "retirement_usage_observations";

fn resource_key(origin: &NativePoolHomeOrigin) -> Result<String, WriterError> {
    provider_request_digest(origin)
        .map_err(|_| WriterError::Invalid("retirement usage resource identity"))
}

impl OutboxDebtStore {
    pub(crate) async fn retain_retirement_usage_observation(
        &self,
        claim: &ClaimToken,
        origin: &NativePoolHomeOrigin,
        observed_ms: i64,
        runtime_present: bool,
        disk_present: bool,
    ) -> Result<bool, WriterError> {
        let key = resource_key(origin)?;
        let mut maxima = Document::new();
        if runtime_present {
            maxima.insert(format!("{OBSERVATIONS}.{key}.compute_ms"), observed_ms);
        }
        if disk_present {
            maxima.insert(format!("{OBSERVATIONS}.{key}.disk_ms"), observed_ms);
        }
        if maxima.is_empty() {
            return Ok(true);
        }
        let mut filter = authority::claim_filter(claim)?;
        filter.insert("kind", CompensationDebtKind::HomeStorageRelease.as_str());
        for field in ["sandbox_id", "owner_id", "op_id", "op_fence", "payload"] {
            filter.insert(
                field,
                claim
                    .stored_effect
                    .get(field)
                    .cloned()
                    .ok_or(WriterError::Invalid("retirement usage debt identity"))?,
            );
        }
        let changed = self.rows.update_one(filter, doc! {"$max": maxima}).await?;
        Ok(changed.matched_count == 1)
    }

    pub(in crate::store) async fn retirement_usage_limits(
        &self,
        tx: &mut ClientSession,
        retire: &Origin,
        group: &ExpectedDebtGroup,
        sandbox: &Sandbox,
    ) -> Result<RetirementUsageLimits, WriterError> {
        let Some(home) = sandbox.lifecycle.home.as_ref() else {
            return Ok(RetirementUsageLimits::default());
        };
        let Some(native) = home
            .receipt
            .as_ref()
            .and_then(|receipt| receipt.native_authority.as_deref())
        else {
            return Ok(RetirementUsageLimits::default());
        };
        let ExpectedDebtGroup::Debts { debts } = group else {
            return Ok(RetirementUsageLimits::default());
        };
        let key = resource_key(native)?;
        let compute_matches = sandbox.runtime.as_ref().is_some_and(|runtime| {
            runtime.provision_generation == Some(native.claim.request.runtime_generation)
                && crate::sandbox::native_retire::original_native_runtime_id(home).as_deref()
                    == Some(runtime.runtime_id.as_str())
        });
        let mut limits = RetirementUsageLimits::default();
        for debt in debts
            .iter()
            .filter(|debt| debt.origin_fence == retire.op_fence)
        {
            let Some(row) = self.read(tx, &debt.key).await? else {
                continue;
            };
            let Some(origin) = settlement::native_origin(&row)? else {
                continue;
            };
            if origin.resource != retire.resource
                || origin.sandbox_id != retire.sandbox_id
                || origin.owner_id != retire.owner_id
                || origin.op_id != retire.op_id
                || origin.op_fence != retire.op_fence
                || status(&row)? != SETTLED
            {
                continue;
            }
            let Some(bounds) = optional_document(&row, OBSERVATIONS)?
                .map(|observations| optional_document(observations, &key))
                .transpose()?
                .flatten()
            else {
                continue;
            };
            let seconds = |field| -> Result<Option<u64>, WriterError> {
                bounds
                    .get(field)
                    .map(|_| {
                        u64::try_from(integer(bounds, field)?)
                            .map(|millis| millis / 1000)
                            .map_err(|_| WriterError::Invalid("retirement usage observation time"))
                    })
                    .transpose()
            };
            if compute_matches {
                limits.compute_until = limits.compute_until.max(seconds("compute_ms")?);
            }
            limits.disk_until = limits.disk_until.max(seconds("disk_ms")?);
        }
        Ok(limits)
    }
}
