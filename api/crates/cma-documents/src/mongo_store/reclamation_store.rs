//! Bounded Mongo custody for generation-fenced source cleanup.
use super::hooks::commit_state;
use super::{
    object_authority::{self, Authority},
    quota,
    reclamation_binding::Binding,
    reclamation_slots,
    source_commit::source_marker,
    MongoDocumentStore,
};
use crate::document_artifacts::{DocumentError, DocumentSourceReservation};
use crate::document_storage::maintenance::ConfirmedDeletion;
use cma_am_mongo_primitives::transactions::is_confirmed_body_retry;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, DateTime, Document},
    ClientSession, Collection, IndexModel,
};
use std::collections::BTreeMap;

use crate::rules::{commit_action, CommitAction, UncertainCommit};

mod activation;
#[path = "reclamation_discovery.rs"]
mod discovery;
#[path = "reclamation_identity.rs"]
mod identity;
pub(super) use discovery::{ScanLane, DISCOVERY_INTERVAL, DISCOVERY_SLICE};

#[cfg(test)]
const LIMIT: i64 = 32;
#[cfg(test)]
pub(super) use crate::rules::mongo_query::ACCOUNTING_LIMIT;

#[derive(Debug)]
pub(super) struct DeleteClaim {
    pub source: DocumentSourceReservation,
    pub generation: u64,
    holder: String,
    binding: Binding,
}

pub(super) struct Candidate {
    pub source: DocumentSourceReservation,
    mode: CandidateMode,
}

pub(super) struct AccountingEntry {
    pub key: String,
    pub candidate: Option<Candidate>,
    pub error: Option<DocumentError>,
}

enum CandidateMode {
    Current(Authority),
    Legacy(Option<Document>),
}

#[derive(Clone)]
pub(super) struct ReclamationStore {
    documents: MongoDocumentStore,
    ledger: Collection<Document>,
    namespace: String,
}

impl ReclamationStore {
    // formal: no decision — Construct the supplied ports and their initial settings.
    pub(super) fn new(documents: MongoDocumentStore, namespace: String) -> Self {
        let ledger = documents.quota(true).rows;
        Self {
            documents,
            ledger,
            namespace,
        }
    }

    // formal: blocked — MongoDocumentHooks::startup_indexes registers the reclamation indexes and supplies the driver refusal.
    pub(super) async fn ensure_indexes(&self) -> Result<(), DocumentError> {
        self.documents
            .hooks
            .startup_indexes(
                &self.ledger,
                vec![
                    IndexModel::builder()
                        .keys(
                            doc! {"kind":1,"authority_version":1,"state":1,"claim_until":1,"_id":1},
                        )
                        .build(),
                    IndexModel::builder()
                        .keys(
                            doc! {"kind":1,"authority_version":1,"state":1,"_id":1,"claim_until":1},
                        )
                        .build(),
                ],
            )
            .await
            .map_err(quota::unavailable)
    }

    // formal: blocked — MongoDB find and Cursor::try_next supply sorted, bounded expired claims. expired_source supplies the exact ordered query and BSON authority decoding determines which entries remain actionable.
    pub(super) async fn expired_entries(
        &self,
        after: Option<&str>,
        now: DateTime,
        limit: i64,
    ) -> Result<Vec<AccountingEntry>, DocumentError> {
        let plan = crate::rules::mongo_query::expired_source(after, now.timestamp_millis(), limit);
        let mut rows = self
            .ledger
            .find(doc! {
                "kind":plan.kind, "authority_version": plan.authority_version,
                "state":plan.state, "claim_until":{(plan.expiry_operator):DateTime::from_millis(plan.through_millis)},
                "_id":{(plan.after_operator):plan.after,(plan.before_operator):plan.before},
            })
            .sort(doc! {"_id":plan.ascending})
            .limit(plan.limit)
            .max_time(quota::IO)
            .await
            .map_err(quota::unavailable)?;
        let mut entries = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(quota::unavailable)? {
            let key = row
                .get_str("_id")
                .map_err(|_| DocumentError::Corrupt)?
                .to_owned();
            let candidate = Authority::decode(&row).map(|authority| {
                Some(Candidate {
                    source: authority.source.clone(),
                    mode: CandidateMode::Current(authority),
                })
            });
            entries.push(AccountingEntry::from_result(key, candidate));
        }
        Ok(entries)
    }

    #[cfg(test)]
    pub(super) async fn expired_claims(
        &self,
        now: DateTime,
    ) -> Result<Vec<Candidate>, DocumentError> {
        Ok(self
            .expired_entries(None, now, LIMIT)
            .await?
            .into_iter()
            .filter_map(|entry| entry.candidate)
            .collect())
    }

    // formal: blocked — MongoDB find supplies the charge range and batched marker lookup. accounting_scan supplies the exact query, and authority_key selects the marker used for both the lookup and BTreeMap::remove.
    pub(super) async fn accounting_page(
        &self,
        after: Option<&str>,
        now: DateTime,
        legacy_mature: bool,
    ) -> Result<Vec<AccountingEntry>, DocumentError> {
        let plan = crate::rules::mongo_query::accounting_scan(after);
        let rows: Vec<Document> = self
            .ledger
            .find(doc! {
                "kind": plan.kind, "_id": { (plan.after_operator): plan.after, (plan.before_operator): plan.before },
            })
            .sort(doc! {"_id":plan.ascending})
            .limit(plan.limit)
            .max_time(quota::IO)
            .await
            .map_err(quota::unavailable)?
            .try_collect()
            .await
            .map_err(quota::unavailable)?;
        let sources = rows
            .iter()
            .map(quota::source_from_charge)
            .collect::<Vec<_>>();
        let keys: Vec<_> = sources
            .iter()
            .filter_map(|source| source.as_ref().ok())
            .map(object_authority::key)
            .collect();
        let markers: Vec<Document> = self
            .ledger
            .find(doc! {"_id":{"$in":&keys}})
            .max_time(quota::IO)
            .await
            .map_err(quota::unavailable)?
            .try_collect()
            .await
            .map_err(quota::unavailable)?;
        let mut markers = markers
            .into_iter()
            .map(|row| {
                let key = row
                    .get_str("_id")
                    .map_err(|_| DocumentError::Corrupt)?
                    .to_owned();
                Ok((key, row))
            })
            .collect::<Result<BTreeMap<_, _>, DocumentError>>()?;
        let mut page = Vec::new();
        for (row, source) in rows.into_iter().zip(sources) {
            let key = row
                .get_str("_id")
                .map_err(|_| DocumentError::Corrupt)?
                .to_owned();
            let candidate = source.and_then(|source| {
                let marker = markers.remove(&object_authority::key(&source));
                candidate_from(source, marker, now, legacy_mature)
            });
            page.push(AccountingEntry::from_result(key, candidate));
        }
        Ok(page)
    }

    // formal: no decision — Pass the request to the transaction and project its claim outcome.
    pub(super) async fn claim(
        &self,
        candidate: &Candidate,
        now: DateTime,
    ) -> Result<Option<DeleteClaim>, DocumentError> {
        self.transact(Action::Claim(candidate, now))
            .await
            .map(|outcome| match outcome {
                Outcome::Claim(claim) => claim,
                Outcome::Settled => unreachable!("claim has a claim outcome"),
            })
    }

    // formal: blocked — The transact future applies MongoDB settlement after acknowledge_delete checks exact claim key, generation and namespace.
    pub(super) async fn settle(
        &self,
        claim: &DeleteClaim,
        confirmation: ConfirmedDeletion,
    ) -> Result<(), DocumentError> {
        if !confirmation.matches(
            &claim.source.object_key(),
            claim.generation,
            &self.namespace,
        ) {
            return Err(DocumentError::Conflict);
        }
        self.transact(Action::Settle(claim)).await.map(|_| ())
    }

    // formal: blocked — tokio::time::timeout bounds the transaction attempt future.
    async fn transact(&self, action: Action<'_>) -> Result<Outcome, DocumentError> {
        tokio::time::timeout(quota::IO, self.attempt(&action))
            .await
            .map_err(|_| DocumentError::Unavailable)?
    }

    // formal: blocked — MongoDocumentHooks::commit_transaction and the driver retry label supply the commit result. document_attempts bounds the loop and write_failure selects confirmed body retries. commit_action requires a known commit or confirmed retry and refuses an uncertain outcome.
    async fn attempt(&self, action: &Action<'_>) -> Result<Outcome, DocumentError> {
        for _ in crate::rules::mongo_write::document_attempts() {
            let mut session = self
                .ledger
                .client()
                .start_session()
                .await
                .map_err(quota::unavailable)?;
            match self.documents.hooks.start_transaction(&mut session).await {
                Ok(()) => {}
                Err(error) => {
                    crate::rules::mongo_write::write_failure(crate::rules::mongo_write::WriteFailure::Driver {
                        confirmed_retry: is_confirmed_body_retry(&error),
                    })?;
                    continue;
                }
            }
            let outcome = match action {
                Action::Claim(candidate, now) => self
                    .claim_transaction(candidate, *now, &mut session)
                    .await
                    .map(Outcome::Claim),
                Action::Settle(claim) => self
                    .settle_transaction(claim, &mut session)
                    .await
                    .map(|()| Outcome::Settled),
            };
            let outcome = match outcome {
                Ok(outcome) => outcome,
                Err(error) => {
                    if self
                        .documents
                        .hooks
                        .abort_guarded(&mut session)
                        .await
                        .is_err()
                    {
                        tracing::warn!(target: "cma::document_artifacts::reclamation_store",
                            "document reclamation transaction abort was not acknowledged"
                        );
                    }
                    match error {
                        quota::QuotaError::Driver(error) if is_confirmed_body_retry(&error) => {
                            continue
                        }
                        quota::QuotaError::Driver(_) => return Err(DocumentError::Unavailable),
                        quota::QuotaError::Domain(error) => return Err(error),
                    }
                }
            };
            let state = commit_state(self.documents.hooks.commit_transaction(&mut session).await);
            match commit_action(state, UncertainCommit::Refuse, outcome)? {
                CommitAction::Return(outcome) => return Ok(outcome),
                CommitAction::Retry => continue,
                CommitAction::Reconcile => return Err(DocumentError::Unavailable),
            }
        }
        Err(DocumentError::Unavailable)
    }

    // formal: blocked — MongoDB find_one and update_one read current snapshot and charge, then fence the owner. same_authority and legacy_candidate validate the snapshot. claim_target checks the actual immutable history. claim_plan binds the owner match, lease, generation and conditional write. terminal_lookup, owner_fence and legacy_condition select the read and write predicates.
    async fn claim_transaction(
        &self,
        candidate: &Candidate,
        now: DateTime,
        session: &mut ClientSession,
    ) -> Result<Option<DeleteClaim>, quota::QuotaError> {
        let binding = self.binding(session).await?;
        let source = &candidate.source;
        let key = object_authority::key(source);
        let row = self
            .ledger
            .find_one(doc! { "_id": &key })
            .session(&mut *session)
            .await?;
        use crate::rules::{ClaimRow, ClaimWrite};
        let (mut current, observed) = match &candidate.mode {
            CandidateMode::Current(expected) => {
                let Some(row) = &row else {
                    return Ok(None);
                };
                let current = Authority::decode(row)?;
                if !crate::rules::same_authority(&current, expected) {
                    return Ok(None);
                }
                (current, ClaimRow::Current)
            }
            CandidateMode::Legacy(expected) => {
                if &row != expected {
                    return Ok(None);
                }
                crate::rules::legacy_candidate(
                    row.as_ref().map(|row| row == &source_marker(source)),
                    true,
                )?;
                let present = row.is_some();
                (
                    Authority::initial(source, present, mature_before(now)),
                    ClaimRow::Legacy { present },
                )
            }
        };
        let active = self.document(source, session).await?;
        let terminal = crate::rules::mongo_authority::terminal_lookup(current.state, active.is_some())
            && reclamation_slots::terminal(&self.ledger, source, session).await?;
        let history = active.as_ref().map(|record| record.revisions.as_slice());
        if !crate::rules::claim_target(
            &current,
            history,
            terminal,
            &source.object_key(),
            now.timestamp_millis(),
        ) {
            return Ok(None);
        }
        let charge = quota::object_row(source)?;
        let stored = self
            .ledger
            .find_one(doc! { "_id": &charge["_id"] })
            .session(&mut *session)
            .await?;
        crate::rules::required_charge(stored.as_ref() == Some(&charge))?;
        // Generation-less and fenced publishers serialize here. The authority
        // CAS also protects a grant and its exact lease.
        let plan = crate::rules::mongo_write::owner_fence(
            &source.owner_hash,
            crate::rules::mongo_write::OwnerFenceGuard::Publication,
        );
        let (selector, increment) = super::write_plan::owner_update(plan);
        let owner = self.ledger.update_one(selector, increment).session(&mut *session).await?;
        crate::rules::owner_fenced(owner.matched_count)?;
        let prior = current.condition();
        let (write, generation, holder) = crate::rules::claim_plan(
            &mut current,
            owner.matched_count,
            observed,
            object_authority::reservation_id(),
            now.timestamp_millis(),
        )?;
        match write {
            ClaimWrite::ReplaceCurrent => self.replace(prior, &current, session).await?,
            ClaimWrite::UpgradeLegacy => {
                self.replace(object_authority::legacy_filter(source), &current, session).await?;
            }
            ClaimWrite::Insert => {
                self.ledger
                    .insert_one(current.encoded())
                    .session(session)
                    .await?;
            }
        }
        Ok(Some(DeleteClaim {
            source: current.source,
            generation,
            holder,
            binding,
        }))
    }

    // formal: blocked — MongoDB Collection::replace_one supplies matched_count for the authority selector in the same session. authority_replaced requires exactly one match.
    async fn replace(
        &self,
        expected: Document,
        authority: &Authority,
        session: &mut ClientSession,
    ) -> Result<(), quota::QuotaError> {
        let replaced = self
            .ledger
            .replace_one(expected, authority.encoded())
            .session(&mut *session)
            .await?;
        Ok(crate::rules::authority_replaced(replaced.matched_count)?)
    }
}

impl AccountingEntry {
    // formal: core — Project the selected candidate and error into the accounting entry. | rules::accounting_evidence
    fn from_result(key: String, result: Result<Option<Candidate>, DocumentError>) -> Self {
        let (key, candidate, error) = crate::rules::accounting_evidence(key, result);
        Self {
            key,
            candidate,
            error,
        }
    }
}

// formal: blocked — BSON Document::contains_key supplies version presence to reclamation_marker before either decoder. current_candidate and legacy_candidate use the decoded identity, state and milliseconds.
fn candidate_from(
    source: DocumentSourceReservation,
    marker: Option<Document>,
    now: DateTime,
    legacy_mature: bool,
) -> Result<Option<Candidate>, DocumentError> {
    use crate::rules::ReclamationMarker;
    let row = marker.map(|row| {
        let has_version = row.contains_key("authority_version");
        (row, has_version)
    });
    let mode = match crate::rules::reclamation_marker(row) {
        ReclamationMarker::Current(row) => {
            let authority = Authority::decode(&row)?;
            let due = crate::rules::current_candidate(&authority, &source, now.timestamp_millis())?;
            due.then_some(CandidateMode::Current(authority))
        }
        ReclamationMarker::Legacy(row) => {
            crate::rules::legacy_candidate(Some(row == source_marker(&source)), legacy_mature)?
                .then_some(CandidateMode::Legacy(Some(row)))
        }
        ReclamationMarker::Missing => crate::rules::legacy_candidate(None, legacy_mature)?
            .then_some(CandidateMode::Legacy(None)),
    };
    Ok(mode.map(|mode| Candidate { source, mode }))
}

enum Action<'a> {
    Claim(&'a Candidate, DateTime),
    Settle(&'a DeleteClaim),
}

enum Outcome {
    Claim(Option<DeleteClaim>),
    Settled,
}

// formal: core — Convert the timestamp into milliseconds. | rules::maturity_cutoff
fn mature_before(now: DateTime) -> DateTime {
    DateTime::from_millis(crate::rules::maturity_cutoff(now.timestamp_millis()))
}
