//! Acquire and maintain durable custody of preparation and Ready health checks.
use super::{model::Record, read, unavailable, NativePreparedPlan, ReadyProofRequest};
use crate::store::outbox_debts::{prepared_home_release_intent, WriterError};
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, signed, start_transaction, transient_retry_delay, unsigned,
    CommitOutcome, MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_pools::{
    plan_prepared_completion, prepared_completion_retries, prepared_timestamp_millis,
    prepared_write_matched, PreparedCompletionEvidence, PreparedHomeEffect,
    PreparedRetryObservation,
};
use layer2_core::sandbox::SandboxStoreError;
use layer2_core::sandbox::WarmSandbox;
use mongodb::bson::Document;
use mongodb::bson::{doc, Bson, DateTime};
use mongodb::options::ReturnDocument;

pub(crate) struct NativePreparedClaim {
    pub record: WarmSandbox,
    pub plan: NativePreparedPlan,
    pub workspace_proof: Option<super::NativePreparedWorkspaceProof>,
    /// The atomic claim returns the exact token used by renewal and completion.
    /// Keeping the token on release preserves the counter through plan changes.
    holder: String,
    operation_id: String,
    originating_fence: u64,
    claim_fence: u64,
}

impl NativePreparedClaim {
    pub(crate) fn operation_id(&self) -> &str {
        &self.operation_id
    }

    pub(crate) fn originating_fence(&self) -> u64 {
        self.originating_fence
    }

    pub(crate) fn claim_fence(&self) -> u64 {
        self.claim_fence
    }

    fn token(&self) -> Result<Document, SandboxStoreError> {
        Ok(doc! {
            "holder": &self.holder,
            "operation_id": self.operation_id(),
            "originating_fence": signed(self.originating_fence(), "native preparation origin")
                .map_err(SandboxStoreError::Corrupt)?,
            "fence": signed(self.claim_fence(), "native preparation fence")
                .map_err(SandboxStoreError::Corrupt)?,
        })
    }
}

impl MongoSandboxStore {
    #[cfg(test)]
    pub(crate) async fn claim_native_prepared_work(
        &self,
        at: &str,
        until: &str,
    ) -> Result<Option<NativePreparedClaim>, SandboxStoreError> {
        self.claim_native_prepared_work_for(at, until, [true, true])
            .await
    }

    /// Scheduling eligibility only; the durable token still owns every effect.
    /// The two ready-class flags select agent-only and machine health probes.
    #[cfg(test)]
    pub(crate) async fn claim_native_prepared_work_for(
        &self,
        at: &str,
        until: &str,
        ready_classes: [bool; 2],
    ) -> Result<Option<NativePreparedClaim>, SandboxStoreError> {
        self.claim_due_prepared_work(at, until, ready_classes, None, None, false)
            .await
    }

    pub(crate) async fn claim_prepared_lane_work(
        &self,
        at: &str,
        until: &str,
        machine: bool,
    ) -> Result<Option<NativePreparedClaim>, SandboxStoreError> {
        self.claim_due_prepared_work(at, until, [false, false], Some(machine), None, false)
            .await
    }

    pub(crate) async fn claim_prepared_lane_retiring(
        &self,
        at: &str,
        until: &str,
        machine: bool,
    ) -> Result<Option<NativePreparedClaim>, SandboxStoreError> {
        self.claim_due_prepared_work(at, until, [false, false], Some(machine), None, true)
            .await
    }

    pub(crate) async fn claim_prepared_ready_health(
        &self,
        at: &str,
        until: &str,
        expected: &ReadyProofRequest,
    ) -> Result<Option<NativePreparedClaim>, SandboxStoreError> {
        self.claim_due_prepared_work(at, until, [false, false], None, Some(expected), false)
            .await
    }

    async fn claim_due_prepared_work(
        &self,
        at: &str,
        until: &str,
        ready_classes: [bool; 2],
        lane: Option<bool>,
        ready: Option<&ReadyProofRequest>,
        retiring_only: bool,
    ) -> Result<Option<NativePreparedClaim>, SandboxStoreError> {
        let until_date = timestamp(until)?;
        if layer2_core::seconds_from_rfc3339(at).is_none() || until <= at {
            return Err(SandboxStoreError::Conflict);
        }
        let mut states = if retiring_only {
            vec![doc! {"state":"retiring"}]
        } else {
            vec![doc! {"state":{"$in":["preparing","installing","retiring"]}}]
        };
        for (machine, allowed) in [false, true].into_iter().zip(ready_classes) {
            if allowed {
                let channel = if machine {
                    Bson::Boolean(true)
                } else {
                    doc! {"$ne":true}.into()
                };
                states.push(doc! {"state":"ready","machine":channel});
            }
        }
        let mut eligible = doc! {"kind":"reservation","$or":states,
        "lease_until":{"$lte":at,"$regex":CANONICAL_TIME},
        "check_after":{"$lte":at,"$regex":CANONICAL_TIME},
        "$expr":{"$and":[
            server_due("lease_until"),server_due("check_after"),
            {"$gt":[until_date,"$$NOW"]}, eligible_claim_token(),
        ]}};
        if let Some(expected) = ready {
            eligible.remove("$or");
            eligible.extend(doc! {
                "_id": expected.id.as_str(),
                "state": "ready",
                "revision": signed(expected.revision, "native prepared revision")
                    .map_err(SandboxStoreError::Corrupt)?,
            });
        }
        if let Some(machine) = lane {
            let channel = if machine {
                Bson::Boolean(true)
            } else {
                doc! {"$ne":true}.into()
            };
            eligible.insert("machine", channel);
            eligible.insert(
                "record.payload.home.receipt.native_authority",
                doc! {"$type":"object"},
            );
        }
        // Keep indexed caller bounds as discovery hints, but an ahead caller
        // cannot steal server-live work or run a future scheduled probe.
        self.native_prepared
            .find_one_and_update(
                eligible,
                vec![doc! {"$set":{
                    "lease_token":{
                        "holder": {"$literal": format!("prepared-worker:{}", std::process::id())},
                        "operation_id": preparation_operation_id(),
                        "originating_fence": {"$literal":1_i64},
                        "fence": {"$add":[previous_claim_fence(),1_i64]},
                    },
                    "lease_until": {"$literal":until},
                }}],
            )
            .sort(doc! {"check_after":1,"_id":1})
            .return_document(ReturnDocument::After)
            .await
            .map_err(unavailable)?
            .as_ref()
            .map(|value| {
                let record = read(value)?;
                let workspace_proof = super::workspace_proof::read(value, &record.payload)?;
                let token = value
                    .get_document("lease_token")
                    .map_err(|_| SandboxStoreError::Conflict)?;
                Ok(NativePreparedClaim {
                    record: record.payload,
                    plan: record.plan,
                    workspace_proof,
                    holder: claim_token_text(token, "holder")?,
                    operation_id: claim_token_text(token, "operation_id")?,
                    originating_fence: claim_token_fence(token, "originating_fence")?,
                    claim_fence: claim_token_fence(token, "fence")?,
                })
            })
            .transpose()
    }

    // formal: blocked — MongoDB UpdateResult supplies the matched count to prepared_write_matched after the fenced renewal. | prepared_caller_clock_cannot_steal_or_finish_expired_authority
    pub(crate) async fn renew_native_prepared_work(
        &self,
        claim: &NativePreparedClaim,
        until: &str,
    ) -> Result<(), SandboxStoreError> {
        let until_date = timestamp(until)?;
        let mut fence = filter(claim)?;
        fence.insert("lease_until", doc! {"$regex":CANONICAL_TIME});
        // An exact token is necessary but insufficient: a paused worker must
        // not revive an expired claim before the next worker has taken over.
        fence.insert(
            "$expr",
            doc! {"$and":[
                {"$gt":[stored_timestamp("lease_until"),"$$NOW"]},
                {"$gt":[until_date,"$$NOW"]},
            ]},
        );
        let result = self
            .native_prepared
            .update_one(fence, doc! {"$max":{"lease_until":until}})
            .await
            .map_err(unavailable)?;
        if !prepared_write_matched(result.matched_count) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) async fn finish_native_prepared_work(
        &self,
        claim: &NativePreparedClaim,
        next: WarmSandbox,
        at: &str,
        check_after: &str,
    ) -> Result<(), SandboxStoreError> {
        let proof = claim
            .workspace_proof
            .clone()
            .filter(|proof| proof.validate(&next).is_ok());
        self.finish_native_prepared_work_with_proof(claim, next, proof, at, check_after)
            .await
    }

    // formal: blocked — Typed reservation comparisons and the UTC parser supply the completion plan; BSON and MongoDB apply the original lease fence and supply the matched count. | native_prepared_health_completion_after_admission_is_exclusive_and_replayable
    pub(crate) async fn finish_native_prepared_work_with_proof(
        &self,
        claim: &NativePreparedClaim,
        mut next: WarmSandbox,
        workspace_proof: Option<super::NativePreparedWorkspaceProof>,
        at: &str,
        check_after: &str,
    ) -> Result<(), SandboxStoreError> {
        let completion = plan_prepared_completion(
            claim.record.state,
            next.state,
            claim.record.revision,
            next.revision,
            PreparedCompletionEvidence {
                same_id: next.id == claim.record.id,
                same_plan: next.plan == claim.record.plan,
                same_creation_time: next.created_at == claim.record.created_at,
                observation_in_order: at >= claim.record.updated_at.as_str(),
                check_in_order: check_after >= at,
                valid_observation: layer2_core::seconds_from_rfc3339(at).is_some(),
                valid_check_time: layer2_core::seconds_from_rfc3339(check_after).is_some(),
            },
        )
        .ok_or(SandboxStoreError::Conflict)?;
        next.revision = completion.revision;
        next.updated_at = at.into();
        let next_id = next.id.clone();
        let home_debt = completion.home.and_then(|effect| {
            next.home
                .as_deref()
                .filter(|home| prepared_home_release_intent(home).is_some())
                .cloned()
                .map(|home| (effect, home))
        });
        let mut value = super::workspace_proof::document(
            &Record {
                plan: claim.plan.clone(),
                payload: next,
                ownership: None,
            },
            workspace_proof.as_ref(),
        )?;
        value.insert("lease_token", claim.token()?);
        value.insert("lease_until", at);
        value.insert("check_after", check_after);
        let mut fence = filter(claim)?;
        fence.insert("lease_until", doc! {"$gt":at,"$regex":CANONICAL_TIME});
        // The captured timestamp cannot authorize completion after real expiry,
        // even if no successor has replaced the original token yet.
        fence.insert(
            "$expr",
            doc! {"$gt":[stored_timestamp("lease_until"),"$$NOW"]},
        );
        if let Some((effect, home)) = home_debt {
            return self
                .finish_prepared_with_home_debt(&fence, &value, &next_id, &home, &effect)
                .await;
        }
        let result = self
            .native_prepared
            .replace_one(fence, value)
            .await
            .map_err(unavailable)?;
        if !prepared_write_matched(result.matched_count) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }

    // formal: blocked — The MongoDB ClientSession replaces the reservation before applying the planned debt effect and supplies the actual body or commit result to prepared_completion_retries. | prepared_home_debt_requires_the_exact_replacement_receipt
    async fn finish_prepared_with_home_debt(
        &self,
        fence: &Document,
        value: &Document,
        sandbox_id: &layer2_core::SandboxId,
        home: &layer2_core::sandbox::SandboxHome,
        effect: &PreparedHomeEffect,
    ) -> Result<(), SandboxStoreError> {
        let outbox = self.outbox_debts();
        for attempt in 1..=TRANSACTION_ATTEMPTS {
            let now_ms = DateTime::now().timestamp_millis();
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            start_transaction(&mut session).await.map_err(unavailable)?;
            let step = async {
                let replaced = self
                    .native_prepared
                    .replace_one(fence.clone(), value.clone())
                    .session(&mut session)
                    .await
                    .map_err(WriterError::Mongo)?;
                if !prepared_write_matched(replaced.matched_count) {
                    return Err(WriterError::Superseded);
                }
                match effect {
                    PreparedHomeEffect::Upsert => {
                        outbox
                            .upsert_prepared_home_release(&mut session, sandbox_id, home, now_ms)
                            .await?;
                    }
                    PreparedHomeEffect::Settle => {
                        outbox
                            .settle_prepared_home_release(&mut session, sandbox_id, home, now_ms)
                            .await?;
                    }
                }
                Ok(())
            }
            .await;
            match step {
                Ok(()) => {
                    let (observed, error) = match commit_transaction(&mut session).await {
                        CommitOutcome::Committed => return Ok(()),
                        CommitOutcome::Retry(error) => {
                            (PreparedRetryObservation::CommitRetry, error)
                        }
                        CommitOutcome::Unknown(error) => {
                            (PreparedRetryObservation::CommitUnknown, error)
                        }
                        CommitOutcome::Failed(error) => {
                            (PreparedRetryObservation::CommitFailed, error)
                        }
                    };
                    if !prepared_completion_retries(observed, attempt, TRANSACTION_ATTEMPTS) {
                        return Err(unavailable(error));
                    }
                    let _ = session.abort_guarded().await;
                    tokio::time::sleep(transient_retry_delay(attempt)).await;
                }
                Err(WriterError::Mongo(error))
                    if prepared_completion_retries(
                        PreparedRetryObservation::BodyError {
                            transient: is_transient(&error),
                        },
                        attempt,
                        TRANSACTION_ATTEMPTS,
                    ) =>
                {
                    let _ = session.abort_guarded().await;
                    tokio::time::sleep(transient_retry_delay(attempt)).await;
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    return Err(match error {
                        WriterError::Mongo(error) => unavailable(error),
                        WriterError::Superseded | WriterError::StaleFence => {
                            SandboxStoreError::Conflict
                        }
                        WriterError::Invalid(msg) => SandboxStoreError::Corrupt(msg.into()),
                        WriterError::Missing | WriterError::DuplicateConflict => {
                            SandboxStoreError::Conflict
                        }
                    });
                }
            }
        }
        Err(SandboxStoreError::Unavailable(
            "prepared home debt completion exhausted transaction retries".into(),
        ))
    }
}

fn filter(claim: &NativePreparedClaim) -> Result<mongodb::bson::Document, SandboxStoreError> {
    // Cutover can change the query state while this claim still owns its lease.
    let state = super::record_bson(&claim.record.state).map_err(SandboxStoreError::Corrupt)?;
    Ok(doc! {
        "_id": claim.record.id.as_str(),
        "kind": "reservation",
        "state": state,
        "lease_token": claim.token()?,
        "revision": signed(claim.record.revision, "native prepared revision")
            .map_err(SandboxStoreError::Corrupt)?,
    })
}

fn eligible_claim_token() -> Document {
    doc! {"$or":[
        {"$in":[{"$type":"$lease_token"},["missing","null","string"]]},
        {"$and":[
            {"$eq":[{"$type":"$lease_token"},"object"]},
            {"$eq":[{"$type":"$lease_token.holder"},"string"]},
            {"$eq":["$lease_token.operation_id",preparation_operation_id()]},
            {"$eq":[{"$type":"$lease_token.originating_fence"},"long"]},
            {"$eq":["$lease_token.originating_fence",1_i64]},
            {"$eq":[{"$type":"$lease_token.fence"},"long"]},
            {"$gte":["$lease_token.fence",1_i64]},
            {"$lt":["$lease_token.fence",i64::MAX]},
        ]},
    ]}
}

fn previous_claim_fence() -> Document {
    doc! {"$ifNull":["$lease_token.fence",0_i64]}
}

fn preparation_operation_id() -> Document {
    doc! {"$concat":["native-preparation:","$_id"]}
}

fn claim_token_text(token: &Document, field: &str) -> Result<String, SandboxStoreError> {
    token
        .get_str(field)
        .map(str::to_owned)
        .map_err(|_| SandboxStoreError::Conflict)
}

fn claim_token_fence(token: &Document, field: &str) -> Result<u64, SandboxStoreError> {
    let stored = token
        .get_i64(field)
        .map_err(|_| SandboxStoreError::Conflict)?;
    unsigned(stored, field).map_err(SandboxStoreError::Corrupt)
}

pub(super) fn ready_receiver_fence(row: &Document, sandbox: &str) -> Option<(Document, u64)> {
    let token = row.get_document("lease_token").ok()?;
    if token.get_str("holder").ok()?.is_empty()
        || token.get_str("operation_id").ok()? != format!("native-preparation:{sandbox}")
        || claim_token_fence(token, "originating_fence").ok()? != 1
    {
        return None;
    }
    let fence = claim_token_fence(token, "fence").ok()?;
    (fence > 0 && fence < (i64::MAX as u64) - 1).then(|| (token.clone(), fence))
}

// Lease metadata keeps its existing canonical string format. Parsing in the
// authority predicate rejects malformed dates and arrays without BSON ordering
// accidentally treating them as live/expired; no new persisted format is used.
const CANONICAL_TIME: &str = r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$";

fn stored_timestamp(field: &str) -> Document {
    doc! {"$convert":{"input":format!("${field}"),"to":"date","onError":Bson::Null,"onNull":Bson::Null}}
}

fn server_due(field: &str) -> Document {
    doc! {"$and":[
        {"$ne":[stored_timestamp(field),Bson::Null]},
        {"$lte":[stored_timestamp(field),"$$NOW"]},
    ]}
}

// formal: blocked — BSON DateTime receives the checked milliseconds from prepared_timestamp_millis after parsing UTC. | malformed_prepared_deadlines_never_grant_or_extend_authority
fn timestamp(value: &str) -> Result<DateTime, SandboxStoreError> {
    prepared_timestamp_millis(layer2_core::seconds_from_rfc3339(value))
        .map(DateTime::from_millis)
        .ok_or(SandboxStoreError::Conflict)
}
