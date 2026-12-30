use std::collections::BTreeMap;
use std::sync::Arc;

use layer2_core::{now_rfc3339, Caller, StoreError, SubjectId, UserDirectory};

use super::{
    LaunchPlacementStats, LaunchStore, LaunchStoreError, Placement, PlacementId, PublicTrigger,
    PublicTriggerId, Trigger, TriggerContent, TriggerId, TriggerInlineTargetMaterializer,
    TriggerPage, TriggerPageRequest, TriggerPreview, TriggerRevision, TriggerServiceError,
    TriggerStats, TriggerStore,
};

use crate::rules::{
    statistics_key_observations, statistics_reconcile_counts, statistics_row_refusal, LaunchCounts,
    StatisticsRowRefusal, StatisticsTotalRefusal,
};

mod inline;

const PUBLISHER_FALLBACK: &str = "CMA publisher";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerStatistics {
    pub totals: TriggerStats,
    pub placements: Vec<LaunchPlacementStats>,
}

pub struct TriggerService {
    pub(super) standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    pub(super) definitions: Arc<dyn TriggerStore>,
    pub(super) launches: Arc<dyn LaunchStore>,
    directory: Arc<UserDirectory>,
    inline_materializer: Option<Arc<dyn TriggerInlineTargetMaterializer>>,
}

impl TriggerService {
    // formal: no decision — Store the supplied definition, Launch and directory ports and baseline defaults.
    pub fn new<T, L>(
        definitions: Arc<T>,
        launches: Arc<L>,
        directory: Arc<UserDirectory>,
    ) -> Arc<Self>
    where
        T: TriggerStore + 'static,
        L: LaunchStore + 'static,
    {
        Arc::new(Self {
            definitions,
            launches,
            directory,
            inline_materializer: None,
            standing: Arc::new(layer2_core::account_deletion::AvailableAccounts),
        })
    }

    // formal: no decision — Store the supplied definition, Launch, directory and materializer ports and baseline standing.
    pub fn new_with_inline_materializer<T, L, M>(
        definitions: Arc<T>,
        launches: Arc<L>,
        directory: Arc<UserDirectory>,
        inline_materializer: Arc<M>,
    ) -> Arc<Self>
    where
        T: TriggerStore + 'static,
        L: LaunchStore + 'static,
        M: TriggerInlineTargetMaterializer + 'static,
    {
        Arc::new(Self {
            definitions,
            launches,
            directory,
            inline_materializer: Some(inline_materializer),
            standing: Arc::new(layer2_core::account_deletion::AvailableAccounts),
        })
    }

    pub async fn create(
        &self,
        caller: &Caller,
        draft: TriggerContent,
    ) -> Result<Trigger, TriggerServiceError> {
        self.create_with_credential(caller, draft, None).await
    }

    // Open proof obligation — Require publisher authority and materialize the permitted inline target before creating a definition. publisher_permission is verified. Async inline materialization and TriggerStore writes, retained Trigger constructor and exact ordering/payloads remain open. Boundary: trigger_service_cases::collections_require_publish_authority_while_owner_operations_use_ownership.
    pub async fn create_with_credential(
        &self,
        caller: &Caller,
        draft: TriggerContent,
        delegated_credential: Option<&str>,
    ) -> Result<Trigger, TriggerServiceError> {
        require_publisher(caller)?;
        let draft = self
            .materialize_inline(caller, draft, None, delegated_credential)
            .await?;
        let trigger = Trigger::new(
            TriggerId::generate(),
            caller.subject.clone(),
            draft,
            now_rfc3339(),
        )
        .map_err(TriggerServiceError::Validation)?;
        self.definitions
            .create_trigger(trigger.clone())
            .await
            .map_err(TriggerServiceError::from)?;
        Ok(trigger)
    }

    pub async fn list(
        &self,
        caller: &Caller,
        page: &TriggerPageRequest,
    ) -> Result<TriggerPage<Trigger>, TriggerServiceError> {
        require_publisher(caller)?;
        page.validate().map_err(TriggerServiceError::from)?;
        self.definitions
            .list_own_triggers(&caller.subject, page)
            .await
            .map_err(TriggerServiceError::from)
    }

    pub async fn read(
        &self,
        caller: &Caller,
        id: &TriggerId,
    ) -> Result<Trigger, TriggerServiceError> {
        self.owned(id, &caller.subject).await
    }

    pub async fn update_draft(
        &self,
        caller: &Caller,
        id: &TriggerId,
        expected_draft_version: u64,
        draft: TriggerContent,
    ) -> Result<Trigger, TriggerServiceError> {
        self.update_draft_with_credential(caller, id, expected_draft_version, draft, None)
            .await
    }

    pub async fn update_draft_with_credential(
        &self,
        caller: &Caller,
        id: &TriggerId,
        expected_draft_version: u64,
        draft: TriggerContent,
        delegated_credential: Option<&str>,
    ) -> Result<Trigger, TriggerServiceError> {
        // Verify ownership before materializing inline profiles so a rejected update
        // cannot leave private internal profile rows behind.
        let current = self.owned(id, &caller.subject).await?;
        let draft = self
            .materialize_inline(
                caller,
                draft,
                Some(&current.draft.target),
                delegated_credential,
            )
            .await?;
        self.definitions
            .save_draft(
                id,
                &caller.subject,
                expected_draft_version,
                draft,
                now_rfc3339(),
            )
            .await
            .map_err(TriggerServiceError::from)
    }

    pub async fn delete(&self, caller: &Caller, id: &TriggerId) -> Result<(), TriggerServiceError> {
        self.definitions
            .delete_trigger(id, &caller.subject, now_rfc3339())
            .await
            .map_err(TriggerServiceError::from)
    }

    pub async fn publish(
        &self,
        caller: &Caller,
        id: &TriggerId,
        expected_draft_version: u64,
    ) -> Result<PublicTrigger, TriggerServiceError> {
        self.definitions
            .publish_trigger(id, &caller.subject, expected_draft_version, now_rfc3339())
            .await
            .map_err(TriggerServiceError::from)
    }

    pub async fn retire(
        &self,
        caller: &Caller,
        id: &TriggerId,
    ) -> Result<Trigger, TriggerServiceError> {
        self.definitions
            .retire_trigger(id, &caller.subject, now_rfc3339())
            .await
            .map_err(TriggerServiceError::from)
    }

    pub async fn revisions(
        &self,
        caller: &Caller,
        id: &TriggerId,
    ) -> Result<Vec<TriggerRevision>, TriggerServiceError> {
        Ok(self.read(caller, id).await?.revisions)
    }

    pub async fn create_placement(
        &self,
        caller: &Caller,
        id: &TriggerId,
        source_url: String,
        label: String,
    ) -> Result<Placement, TriggerServiceError> {
        self.definitions
            .create_placement(id, &caller.subject, source_url, label)
            .await
            .map_err(TriggerServiceError::from)
    }

    pub async fn placements(
        &self,
        caller: &Caller,
        id: &TriggerId,
        include_retired: bool,
    ) -> Result<Vec<Placement>, TriggerServiceError> {
        self.definitions
            .list_placements(id, &caller.subject, include_retired)
            .await
            .map_err(TriggerServiceError::from)
    }

    pub async fn retire_placement(
        &self,
        caller: &Caller,
        id: &TriggerId,
        placement_id: &PlacementId,
    ) -> Result<Placement, TriggerServiceError> {
        self.definitions
            .retire_placement(id, &caller.subject, placement_id, now_rfc3339())
            .await
            .map_err(TriggerServiceError::from)
    }

    // Open proof obligation — Return counts only for the owned Trigger and its known placements. add_launch_counts is verified. Async owned Trigger and LaunchStore placement statistics return retained records whose duplicate identity, output order and total consistency still require proof. Boundary: trigger_service_cases::statistics_refuse_unknown_placements_and_counter_drift.
    pub async fn statistics(
        &self,
        caller: &Caller,
        id: &TriggerId,
    ) -> Result<TriggerStatistics, TriggerServiceError> {
        let trigger = self.owned(id, &caller.subject).await?;
        let stored = self
            .launches
            .placement_stats(id)
            .await
            .map_err(launch_store_error)?;
        reconcile_statistics(&trigger, stored)
    }

    // Open proof obligation — Read only the published Trigger preview with safe publisher display data. publisher_standing is verified. Async TriggerStore and UserDirectory lookup, exact subject binding, fallback display and returned projection still need proof. Boundary: trigger_service_cases::preview_uses_directory_name_without_exposing_the_publisher_subject.
    pub async fn preview(
        &self,
        public_id: &PublicTriggerId,
    ) -> Result<TriggerPreview, TriggerServiceError> {
        let public = self
            .definitions
            .trigger_by_public_id(public_id)
            .await
            .map_err(TriggerServiceError::from)?
            .ok_or(TriggerServiceError::NotFound)?;
        self.require_public_owner(&public.owner).await?;
        let publisher = self
            .directory
            .user(&public.owner)
            .await
            .map_err(directory_error)?;
        if publisher
            .as_ref()
            .is_some_and(|record| record.identity.subject != public.owner)
        {
            return Err(TriggerServiceError::Corrupt(
                "publisher directory lookup crossed its subject boundary".into(),
            ));
        }
        let display_name = publisher
            .and_then(|record| record.identity.display_name)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| PUBLISHER_FALLBACK.to_owned());
        self.definitions
            .preview_by_public_id(public_id, display_name)
            .await
            .map_err(TriggerServiceError::from)?
            .ok_or_else(|| {
                TriggerServiceError::Corrupt(
                    "public Trigger disappeared while its preview was projected".into(),
                )
            })
    }

    async fn owned(
        &self,
        id: &TriggerId,
        owner: &SubjectId,
    ) -> Result<Trigger, TriggerServiceError> {
        self.definitions
            .trigger(id, owner)
            .await
            .map_err(TriggerServiceError::from)?
            .ok_or(TriggerServiceError::NotFound)
    }
}

// Open proof obligation — Read capabilities from the Authorization BTreeSet iterator. The exact capability selection and refusal are verified in require_trigger_publisher.
fn require_publisher(caller: &Caller) -> Result<(), TriggerServiceError> {
    let capabilities: Vec<_> = caller.authorization.iter().collect();
    crate::authority::require_trigger_publisher(&capabilities, TriggerServiceError::Forbidden)
}

fn directory_error(error: StoreError) -> TriggerServiceError {
    match error {
        StoreError::Malformed(detail) => TriggerServiceError::Corrupt(detail),
        other => TriggerServiceError::Unavailable(other.to_string()),
    }
}

pub(super) fn launch_store_error(error: LaunchStoreError) -> TriggerServiceError {
    match error {
        LaunchStoreError::Unavailable(detail) => TriggerServiceError::Unavailable(detail),
        LaunchStoreError::Corrupt(detail) => TriggerServiceError::Corrupt(detail),
        LaunchStoreError::Validation(error) => TriggerServiceError::Corrupt(error.to_string()),
        other => TriggerServiceError::Corrupt(format!(
            "placement statistics returned an unexpected failure: {other}"
        )),
    }
}

// Open proof obligation — Project the retained placement records through BTreeMap and slice sorting; the grouped key observations, row refusal priority and aggregate count checks have their own rules. Boundary: trigger_service_cases::statistics_include_zero_and_unattributed_rows_and_match_transactional_totals.
fn reconcile_statistics(
    trigger: &Trigger,
    stored: Vec<LaunchPlacementStats>,
) -> Result<TriggerStatistics, TriggerServiceError> {
    // Sort borrowed keys, then restore observations to the store's original row order.
    // Definition entries sort before stored rows of the same key, and stored rows
    // of the same key sort by their original index.
    let mut keys: Vec<_> = trigger
        .placements
        .iter()
        .map(|placement| (Some(placement.id.as_str()), None))
        .collect();
    keys.extend(
        stored
            .iter()
            .enumerate()
            .map(|(index, row)| (row.placement_id.as_ref().map(|id| id.as_str()), Some(index))),
    );
    keys.sort_unstable();
    let observations = statistics_key_observations(&keys);
    let mut flags = vec![(false, false); stored.len()];
    for ((_, index), observation) in keys.into_iter().zip(observations) {
        if let Some(index) = index {
            flags[index] = observation;
        } else if observation.1 {
            return Err(TriggerServiceError::Corrupt(
                "Trigger contains duplicate placement identifiers".into(),
            ));
        }
    }
    let mut placements: BTreeMap<_, _> = trigger
        .placements
        .iter()
        .map(|placement| {
            (
                placement.id.clone(),
                LaunchPlacementStats {
                    placement_id: Some(placement.id.clone()),
                    launches_total: 0,
                    agents_ready_total: 0,
                },
            )
        })
        .collect();
    let mut unattributed = None;
    for (row, (duplicate, known)) in stored.into_iter().zip(flags) {
        let key = row.placement_id.as_ref();
        let slot = key.and_then(|id| placements.get_mut(id));
        let counts = LaunchCounts {
            launches: row.launches_total,
            ready: row.agents_ready_total,
        };
        if let Some(refusal) =
            statistics_row_refusal(key.map(|id| id.as_str()), counts, duplicate, known)
        {
            let detail = match refusal {
                StatisticsRowRefusal::ReadyExceedsLaunches => {
                    "placement ready-Agent count exceeds its Launch count".into()
                }
                StatisticsRowRefusal::DuplicatePlacement => {
                    "Launch statistics contain a duplicate placement row".into()
                }
                StatisticsRowRefusal::DuplicateUnattributed => {
                    "Launch statistics contain duplicate unattributed rows".into()
                }
                StatisticsRowRefusal::UnknownPlacement(id) => {
                    format!("Launch statistics reference unknown placement {id}")
                }
            };
            return Err(TriggerServiceError::Corrupt(detail));
        }
        match slot {
            Some(slot) => *slot = row,
            None => unattributed = Some(row),
        }
    }

    let mut rows = trigger
        .placements
        .iter()
        .filter_map(|placement| placements.remove(&placement.id))
        .collect::<Vec<_>>();
    rows.extend(unattributed);
    let counts: Vec<_> = rows
        .iter()
        .map(|row| LaunchCounts {
            launches: row.launches_total,
            ready: row.agents_ready_total,
        })
        .collect();
    statistics_reconcile_counts(
        LaunchCounts {
            launches: trigger.stats.launches_total,
            ready: trigger.stats.agents_ready_total,
        },
        &counts,
    )
    .map_err(|refusal| {
        let detail = match refusal {
            StatisticsTotalRefusal::LaunchOverflow => "Launch count overflow",
            StatisticsTotalRefusal::ReadyOverflow => "ready-Agent count overflow",
            StatisticsTotalRefusal::CounterDrift => {
                "placement statistics do not match the Trigger counters"
            }
        };
        TriggerServiceError::Corrupt(detail.into())
    })?;
    Ok(TriggerStatistics {
        totals: trigger.stats.clone(),
        placements: rows,
    })
}
