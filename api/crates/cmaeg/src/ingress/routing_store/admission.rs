//! Confirmed creates reuse the validated candidate; uncertain roots restore their winner.
use super::*;

impl PlanStore {
    pub(super) async fn admit_inner(
        &self,
        candidate: &Candidate,
        github_guard: Option<(String, u64, Vec<AuthorityGuard>)>,
        lookup: bool,
    ) -> Result<AdmittedPlan, AdmissionError> {
        let mut tickets = self
            .start_fence
            .as_ref()
            .map(|fence| fence.reserve(candidate.prepared_plan()));
        let mut fresh = false;
        let result = self
            .admit_ordered(candidate, github_guard, &mut fresh, lookup)
            .await;
        if result.is_ok() && fresh {
            if let Some(tickets) = &mut tickets {
                tickets.commit();
            }
        }
        result
    }
    async fn admit_ordered(
        &self,
        candidate: &Candidate,
        github_guard: Option<(String, u64, Vec<AuthorityGuard>)>,
        fresh: &mut bool,
        lookup: bool,
    ) -> Result<AdmittedPlan, AdmissionError> {
        if let Some(measurement) = &self.start_measurement {
            measurement.offered(&candidate.identity().admission_id());
        }
        candidate.live((self.clock)())?;
        if let Some(plan) = if lookup {
            self.load(candidate.identity()).await?
        } else {
            None
        } {
            let plan = same_request(candidate, plan)?;
            if let Some(measurement) = &self.start_measurement {
                measurement.admitted(
                    &plan.admission_id,
                    plan.admitted_at,
                    plan.targets.len(),
                    None,
                );
            }
            return self.queue_committed(plan).await;
        }
        for (index, chunk) in candidate.bytes.chunks(CHUNK_BYTES).enumerate() {
            self.check_admission()?;
            candidate.live((self.clock)())?;
            let bytes = codec::chunk_bytes(&candidate.manifest, index, chunk)?;
            trace::admission(
                Stage::ChunkWrite,
                self.create_immutable(
                    &candidate.manifest.chunk_id(index),
                    &candidate.manifest,
                    &bytes,
                ),
            )
            .await?;
        }
        candidate.live((self.clock)())?;
        let manifest = &candidate.manifest;
        let bytes = codec::encode(manifest)?;
        let blob = seal_interaction(&self.keys, &manifest.id, &bytes)
            .map_err(|_| AdmissionError::Invalid)?;
        let commit_lower = self.start_measurement.as_ref().map(|m| m.now());
        self.check_admission()?;
        let result = trace::record(
            Stage::RootWrite,
            self.create_root(
                manifest,
                &blob,
                github_guard,
                candidate.profile_admission.as_ref(),
            ),
        )
        .await;
        if matches!(&result, Err(RecordError::GuardConflict { .. })) {
            return Err(AdmissionError::GuardConflict);
        }
        match result {
            Ok(()) => {
                *fresh = true;
                manifest.validate((self.clock)())?;
                let plan = candidate.prepared_plan().clone();
                if let Some(measurement) = &self.start_measurement {
                    measurement.admitted(
                        &plan.admission_id,
                        plan.admitted_at,
                        plan.targets.len(),
                        commit_lower,
                    );
                }
                self.queue_committed(plan).await
            }
            Err(RecordError::Conflict { .. }) | Err(RecordError::Unavailable(_)) => {
                // A lost response is resolved by reading the immutable root. A
                // competing same-body candidate may have a different routing plan.
                let readback = async {
                    if matches!(result, Err(RecordError::Conflict { .. })) {
                        self.load_conflicting_root(&manifest.identity)
                            .await
                            .map(|value| value.map(|plan| (plan, false)))
                    } else {
                        self.load_root_attempt(&manifest.identity, Some(&blob))
                            .await
                    }
                };
                match trace::admission(Stage::RootReadback, readback).await {
                    Ok(Some((plan, own_write))) => {
                        let plan = same_request(candidate, plan)?;
                        *fresh = own_write;
                        if let Some(measurement) = &self.start_measurement {
                            measurement.admitted(
                                &plan.admission_id,
                                plan.admitted_at,
                                plan.targets.len(),
                                None,
                            );
                        }
                        self.queue_committed(plan).await
                    }
                    Ok(None) if matches!(result, Err(RecordError::Conflict { .. })) => {
                        Err(AdmissionError::ExpiredOrUnavailable)
                    }
                    Ok(None) | Err(AdmissionError::Unavailable) => Err(AdmissionError::Uncertain),
                    Err(error) => Err(error),
                }
            }
            Err(_) => Err(AdmissionError::Unavailable),
        }
    }
}

#[cfg(test)]
#[path = "confirmed_admission_tests.rs"]
mod tests;
