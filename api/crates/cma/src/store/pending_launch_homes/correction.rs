use super::*;
use layer2_core::admission::PendingHomesChange;
use sha2::{Digest, Sha256};

fn correction_id(observed: u64, actor: &SubjectId, reason: &str, now: u64) -> String {
    let mut digest = Sha256::new();
    digest.update(b"cma:pending-home-correction:v1:");
    for value in [actor.as_str(), reason] {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }
    digest.update(observed.to_be_bytes());
    digest.update(now.to_be_bytes());
    format!("pending_launch_homes_change:{:x}", digest.finalize())
}

impl PendingLaunchHomes {
    pub(in crate::store) async fn correct(
        &self,
        observed_pending: u64,
        actor: &SubjectId,
        reason: &str,
        dry_run: bool,
        now: u64,
    ) -> Result<PendingHomesReconciliation, StoreError> {
        self.require_ready().await?;
        // The correction identity is stable across transaction retries. A
        // retry must inspect the durable evidence before touching the counter.
        let id = correction_id(observed_pending, actor, reason, now);
        match self
            .transaction(Operation::Correct(Correction {
                observed: observed_pending,
                actor,
                reason,
                dry_run,
                now,
                id: &id,
            }))
            .await?
        {
            Outcome::Correction(result) => Ok(result),
            _ => unreachable!("correction transaction returns correction"),
        }
    }

    pub(super) async fn correct_in(
        &self,
        request: &Correction<'_>,
        session: &mut ClientSession,
    ) -> Result<PendingHomesReconciliation, Error> {
        let Correction {
            observed: observed_pending,
            actor,
            reason,
            dry_run,
            now,
            id,
        } = *request;
        let observation = self.observe_in(session).await?;
        let mut result = PendingHomesReconciliation {
            previous_pending_launch_homes: observation.pending,
            expected_pending_launch_homes: observation.expected,
            pending_launch_homes: observation.pending,
            dry_run,
            corrected: false,
        };
        if dry_run {
            return Ok(result);
        }
        if let Some(existing) = self
            .settings
            .find_one(doc! {"_id": id})
            .session(&mut *session)
            .await?
        {
            require_version(&existing).map_err(StoreError::Malformed)?;
            let stored = existing
                .get("record")
                .cloned()
                .ok_or_else(|| unavailable("pending home correction evidence missing"))?;
            let stored: PendingHomesChange = mongodb::bson::deserialize_from_bson(stored)
                .map_err(|_| unavailable("pending home correction evidence malformed"))?;
            if stored.actor != *actor
                || stored.reason != reason
                || stored.at != now
                || stored.old_pending_launch_homes != observed_pending
                || !existing
                    .get_i64("ledger_fence")
                    .is_ok_and(|fence| fence > 0)
            {
                return Err(unavailable("pending home correction evidence conflicts").into());
            }
            return Ok(PendingHomesReconciliation {
                previous_pending_launch_homes: stored.old_pending_launch_homes,
                expected_pending_launch_homes: stored.new_pending_launch_homes,
                pending_launch_homes: stored.new_pending_launch_homes,
                dry_run: false,
                corrected: stored.old_pending_launch_homes != stored.new_pending_launch_homes,
            });
        }
        if observed_pending != observation.pending {
            return Err(StoreError::RevisionConflict {
                expected: observed_pending,
                actual: observation.pending,
            }
            .into());
        }
        let change = PendingHomesChange {
            at: now,
            actor: actor.clone(),
            reason: reason.into(),
            old_pending_launch_homes: observation.pending,
            new_pending_launch_homes: observation.expected,
        };
        let mut record = change.activity_record()?;
        record.id = layer2_core::ActivityId(id.replacen("pending_launch_homes_change:", "act_", 1));
        let settings = self
            .settings
            .find_one(doc! {"_id": "platform"})
            .max_time(QUERY_TIME)
            .session(&mut *session)
            .await?;
        if let Some(settings) = settings {
            super::super::admission_ceilings::from_document(&settings)?;
        }
        // All ordinary reservation, transfer and release writers use this fence.
        super::super::launch_home_capacity::fence(&self.admissions, session)
            .await
            .map_err(capacity_error)?;
        let ledger = self
            .admissions
            .find_one(fence_key())
            .session(&mut *session)
            .await?
            .ok_or_else(|| unavailable("pending home quota fence missing"))?;
        let ledger_fence = ledger
            .get_i64("fence")
            .or_else(|_| ledger.get_i32("fence").map(i64::from))
            .map_err(|_| unavailable("pending home quota fence malformed"))?;
        let mut filter = fence_key();
        filter.insert("fence", ledger_fence);
        if observation.pending == 0 {
            filter.insert(
                "$or",
                mongodb::bson::bson!([
                    {"pending_launch_homes": 0_i64}, {"pending_launch_homes": {"$exists": false}}
                ]),
            );
        } else {
            filter.insert("pending_launch_homes", observation.pending as i64);
        }
        let changed = self
            .admissions
            .update_one(
                filter,
                doc! {"$set": {"pending_launch_homes": observation.expected as i64}},
            )
            .session(&mut *session)
            .await?;
        if changed.matched_count != 1 {
            return Err(StoreError::RevisionConflict {
                expected: observed_pending,
                actual: observation.pending,
            }
            .into());
        }
        let evidence = mongodb::bson::serialize_to_bson(&change)
            .map_err(|_| unavailable("serialize pending home correction"))?;
        self.settings
            .insert_one(doc! {
                "_id": id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "ledger_fence": ledger_fence, "record": evidence,
            })
            .session(&mut *session)
            .await?;
        self.activity
            .insert_one(ActivityDoc::from_record(&record))
            .session(session)
            .await?;
        result.pending_launch_homes = observation.expected;
        result.corrected = observation.pending != observation.expected;
        Ok(result)
    }
}

pub(super) fn capacity_error(error: super::super::launch_home_capacity::Error) -> Error {
    match error {
        super::super::launch_home_capacity::Error::Driver(error) => Error::Driver(error),
        super::super::launch_home_capacity::Error::Domain(error) => {
            Error::Domain(unavailable(&error.to_string()))
        }
    }
}
