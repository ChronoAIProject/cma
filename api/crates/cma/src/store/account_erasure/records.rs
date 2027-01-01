//! One bounded, transaction-free record batch, suitable for run_resumable.
use super::{
    batches,
    catalog::{self, Erasure, Rule},
    context::{self, Context},
    guards, progress,
    record_rules::{
        debt_page, erasure_batch_completion, erasure_claim_plan, erasure_cohort,
        namespace_progress, page_admission, page_progress, page_read, record_prerequisite,
        record_route, record_selector, restart_record_scan, valid_claim_operations, BatchFailure,
        DebtPage, ErasureClaimPlan, ErasureCohort, NamespaceReceipt, PageAdmission, PageRead,
        RecordBatchCompletion, RecordPrerequisite, RecordRestart, RecordRoute, RecordSelector,
        SelectorClass,
    },
    selectors, *,
};

/// The caller must prove retired runtimes and final homes, retain the cohort
/// cursor, and durably union all discovered IDs and keys before acknowledging.
/// Billing mode is the caller's deployment authority, never inferred from rows.
// formal: core — Apply the cohort and claim gates in order, preserve the cursor capacity result after any earlier error, and attach progress only to the checked interrupted outcome. | store::account_erasure::record_rules::erasure_batch_completion
pub(crate) async fn erase_records(
    db: &Database,
    targets: &[Target<'_>],
    cursor: &mut Cursor,
    now: &str,
    options: Options<'_>,
) -> Result<Batch, Error> {
    if targets.is_empty() {
        return Ok(Batch::default());
    }
    catalog::validate_catalog()
        .map_err(|name| Error::Store(format!("invalid erasure catalog: {name}")))?;
    if mongodb::bson::DateTime::parse_rfc3339_str(now).is_err() {
        return Err(Error::Store("erasure worker clock is invalid".into()));
    }
    let cohort: BTreeSet<_> = targets
        .iter()
        .map(|target| target.subject.as_str().to_owned())
        .collect();
    let gate = erasure_cohort(targets.len(), cohort.len(), cohort.contains(""));
    match gate {
        ErasureCohort::Empty => return Ok(Batch::default()),
        ErasureCohort::Invalid => return Err(Error::Store("erasure cohort is invalid".into())),
        ErasureCohort::CheckQualification => {}
    }
    let qualification = super::barrier::validate(options)?;
    let qualified = qualification.allows_sandbox_claims();
    let plan = match erasure_claim_plan(options.sandbox_claims, qualified, None) {
        ErasureClaimPlan::ReadOperations => {
            let valid = options.sandbox_claim_operations.is_some_and(|operations| {
                let keys_exact = operations.keys().eq(cohort.iter());
                let invalid = operations
                    .values()
                    .any(|id| !layer2_core::document_artifacts::valid_id(id.as_str(), "acd_"));
                valid_claim_operations(keys_exact, invalid)
            });
            erasure_claim_plan(options.sandbox_claims, qualified, Some(valid))
        }
        plan => plan,
    };
    match plan {
        ErasureClaimPlan::Prepare => {}
        ErasureClaimPlan::Unqualified => {
            return Err(Error::cohort(
                CohortBlock::SandboxClaimQualificationRequired,
            ));
        }
        ErasureClaimPlan::InvalidOperations | ErasureClaimPlan::ReadOperations => {
            return Err(Error::Store(
                "missing or invalid Sandbox erasure operations".into(),
            ));
        }
    }
    let operations = progress::operations();
    progress::prepare(cursor, cohort, options, &operations);
    cursor.capacity_subject = None;
    let mut contexts = std::mem::take(&mut cursor.contexts);
    let mut batch = Batch::default();
    let input = RunInput {
        db,
        targets,
        now,
        options,
    };
    let result = run(input, cursor, &mut contexts, &mut batch).await;
    cursor.contexts = contexts;
    // Error paths must obey the same persistence limit as successful pages.
    // Keep the original attributed cause while releasing an oversized cache.
    let outgoing = progress::cursor_capacity(cursor);
    let result = result.and(outgoing);
    progress::bind(cursor, &operations);
    let result = result.map_err(|error| match error {
        // Environmental sites return Store explicitly. Deterministic damage
        // without ownership evidence blocks the cohort for manual repair.
        Error::InvalidRecord(collection) => {
            Error::cohort(CohortBlock::CorruptRecord { collection })
        }
        other => other,
    });
    let failure = result.err().map(|cause| BatchFailure {
        blocks: matches!(cause, Error::Blocked(_) | Error::CohortBlocked(_)),
        cause,
    });
    match erasure_batch_completion(failure, batch.progressed(), batch.waiting) {
        RecordBatchCompletion::Complete => Ok(batch),
        RecordBatchCompletion::Interrupted { cause, waiting } => {
            batch.has_more = true;
            batch.waiting = waiting;
            Err(Error::Interrupted {
                error: Box::new(cause),
                batch: Box::new(batch),
            })
        }
        RecordBatchCompletion::Failed(cause) => Err(cause),
    }
}
struct RunInput<'a, 'b> {
    db: &'a Database,
    targets: &'a [Target<'b>],
    now: &'a str,
    options: Options<'a>,
}
// formal: core — Consume the proved namespace restart, record prerequisites, selected page effects and cursor continuation in order. | MongoDB scans and catalog selectors | Apply the recorded selector only to the matching row and cohort. A late reference rebuilds the graph before another page. | store::account_erasure::record_rules::record_selector
async fn run(
    input: RunInput<'_, '_>,
    cursor: &mut Cursor,
    contexts: &mut Vec<Context>,
    batch: &mut Batch,
) -> Result<(), Error> {
    let RunInput {
        db,
        targets,
        now,
        options,
    } = input;
    let receipt = super::optional::inspect(
        db,
        options.allocation_rollups_enabled,
        options.agent_shared_observation,
    )
    .await?;
    let namespace = namespace_progress(
        NamespaceReceipt {
            allocation_absent: cursor.allocation_absent,
            observer_absent: cursor.observer_absent,
            usage_absent: cursor.usage_projections_absent,
        },
        NamespaceReceipt {
            allocation_absent: Some(receipt.allocation_absent),
            observer_absent: Some(receipt.observer_absent),
            usage_absent: Some(receipt.usage_projections_absent),
        },
        cursor.execution_namespaces == receipt.execution_namespaces,
        cursor.indexes_ready,
    );
    if namespace.restart {
        // A persisted absence marker cannot hide a namespace created later.
        apply_restart(cursor, RecordRestart::NamespaceChanged);
        cursor.indexes_ready = false;
        cursor.allocation_absent = Some(receipt.allocation_absent);
        cursor.observer_absent = Some(receipt.observer_absent);
        cursor.usage_projections_absent = Some(receipt.usage_projections_absent);
        cursor
            .execution_namespaces
            .clone_from(&receipt.execution_namespaces);
    }
    if namespace.prepare_indexes {
        super::indexes::ensure_with_receipt(db, &receipt).await?;
        cursor.indexes_ready = true;
    }
    if !super::barrier::ready(db, targets, cursor, options, batch).await? {
        return Ok(());
    }
    if contexts.len() != targets.len() {
        *contexts = context::load_cohort_with_receipt(db, targets, &receipt).await?;
    }
    let mut expanded = if receipt.usage_projections_absent {
        false
    } else {
        context::discover_usage_projections(db, contexts).await?
    };
    for context in contexts.iter_mut() {
        let target = targets
            .iter()
            .find(|target| target.subject.as_str() == context.subject)
            .ok_or(Error::InvalidRecord("erasure cohort"))?;
        expanded |= context
            .merge_inventory(db, target.inventory)
            .await
            .map_err(|error| error.attribute(&context.subject))?;
        if options.sandbox_claims {
            expanded |= context
                .discover_live_sandboxes(db)
                .await
                .map_err(|error| error.attribute(&context.subject))?;
        }
        context
            .refresh(db)
            .await
            .map_err(|error| error.attribute(&context.subject))?;
    }
    if expanded {
        apply_restart(cursor, RecordRestart::InventoryExpanded);
    }
    progress::capacity(contexts)?;
    progress::cached_capacity(cursor, contexts)?;
    guards::preflight(
        db,
        targets,
        contexts,
        now,
        options,
        cursor.billing_checked,
        batch,
    )
    .await?;
    progress::handoff(contexts, targets, batch);
    match record_prerequisite(
        batch.waiting,
        cursor.billing_checked,
        cursor.retained_profiles.is_some(),
    ) {
        RecordPrerequisite::Wait => return Ok(()),
        RecordPrerequisite::ReadBilling => {
            guards::billing_page(db, contexts, cursor).await?;
            batch.has_more = true;
            return Ok(());
        }
        RecordPrerequisite::ReadProfiles => {
            super::profile_refs::page(db, contexts, cursor).await?;
            progress::cached_capacity(cursor, contexts)?;
            batch.has_more = true;
            return Ok(());
        }
        RecordPrerequisite::ReadPage => {}
    }
    let subjects = contexts
        .iter()
        .map(|context| context.subject.clone())
        .collect::<BTreeSet<_>>();
    let agents = selectors::agents(contexts);
    let operations = progress::operations();
    let mut untouched = 0;
    while let Some((entry, indexed)) = operations.get(cursor.operation).copied() {
        if receipt.skips(entry.collection) {
            cursor.advance();
            continue;
        }
        if entry.collection == cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS {
            if !confirmed_page(db, contexts, options, entry.collection, false).await? {
                batch.waiting = true;
                batch.has_more = true;
                return Ok(());
            }
            for context in contexts.iter() {
                match debt_page(guards::erase_debt_page(db, context).await?) {
                    DebtPage::Continue => {}
                    DebtPage::Count(deleted) => {
                        *batch.deleted.entry(entry.collection.into()).or_default() += deleted;
                        batch.has_more = true;
                        return Ok(());
                    }
                    DebtPage::Wait => {
                        batch.waiting = true;
                        batch.has_more = true;
                        return Ok(());
                    }
                }
            }
            cursor.advance();
            continue;
        }
        let selectors: Vec<_> = entry
            .rules
            .iter()
            .map(|rule| (rule, selector_for_page(rule, indexed)))
            .collect();
        let page = if indexed {
            super::indexed::page(
                db,
                entry,
                contexts,
                cursor.selector.as_ref(),
                cursor.after.as_ref(),
            )
            .await?
        } else {
            let rows = super::scan::page(db, entry.collection, cursor.after.as_ref()).await?;
            let after = rows.last().and_then(|row| row.get("_id")).cloned();
            super::indexed::Page {
                complete: rows.len() < 500,
                rows,
                selector: None,
                after,
            }
        };
        let rows = &page.rows;
        match page_read(rows.is_empty(), page.complete) {
            PageRead::Inspect => {}
            PageRead::Advance => {
                cursor.advance();
                continue;
            }
            PageRead::Save => {
                cursor.selector = page.selector;
                cursor.after = page.after;
                batch.has_more = true;
                return Ok(());
            }
        }
        let destructive_or_reference = selectors
            .iter()
            .any(|(_, selection)| selection.confirm_page);
        if !confirmed_page(
            db,
            contexts,
            options,
            entry.collection,
            destructive_or_reference,
        )
        .await?
        {
            batch.has_more = true;
            batch.waiting = true;
            return Ok(());
        }
        let mut ids = vec![];
        for row in rows {
            for (rule, selection) in &selectors {
                if selection.test_absence {
                    if let Some(context) = contexts
                        .iter()
                        .find(|context| batches::matches(entry, rule.erasure, row, context))
                    {
                        return Err(Error::blocked(
                            &context.subject,
                            ErasureBlock::UnsupportedResidue {
                                collection: entry.collection.into(),
                            },
                        ));
                    }
                }
            }
            let destructive = selectors.iter().any(|(rule, selection)| {
                selection.test_delete
                    && contexts
                        .iter()
                        .any(|context| batches::matches(entry, rule.erasure, row, context))
            });
            let execution = super::resource_execution::managed(entry.collection);
            let qualified = options
                .drain_qualification
                .is_some_and(TransactionDrainQualification::allows_execution_erasure);
            let route = match record_route(destructive, execution, qualified, None) {
                RecordRoute::ReadReferences => {
                    let referenced = selectors.iter().any(|(rule, selection)| {
                        selection.test_reference
                            && contexts
                                .iter()
                                .any(|context| selectors::matches(rule.erasure, row, context))
                    });
                    record_route(destructive, execution, qualified, Some(referenced))
                }
                route => route,
            };
            match route {
                RecordRoute::BlockExecution => {
                    return Err(Error::cohort(
                        CohortBlock::ExecutionErasureQualificationRequired,
                    ));
                }
                RecordRoute::EraseExecution => {
                    super::resource_execution::erase(db, entry.collection, row, contexts, batch)
                        .await?;
                }
                RecordRoute::CheckDelete => {
                    let hold = match entry.collection {
                        "sandbox_billing_state" => guards::report_billing(row),
                        "sandbox_usage_events" => {
                            guards::report_usage(row, options.billing_enabled)
                        }
                        _ => None,
                    };
                    if let Some(hold) = hold {
                        let context = contexts
                            .iter()
                            .find(|context| {
                                selectors
                                    .iter()
                                    .filter(|(_, selection)| selection.attribute_hold)
                                    .any(|(rule, _)| {
                                        batches::matches(entry, rule.erasure, row, context)
                                    })
                            })
                            .ok_or(Error::InvalidRecord("billing subject"))?;
                        return Err(Error::blocked(&context.subject, hold));
                    }
                    ids.push(
                        row.get("_id")
                            .cloned()
                            .ok_or(Error::InvalidRecord(entry.collection))?,
                    );
                }
                RecordRoute::Redact => {
                    let restart_drain = batches::redact(
                        db,
                        entry,
                        row,
                        batches::IdentityScope {
                            subjects: &subjects,
                            agents: &agents,
                        },
                        now,
                        cursor.retained_profiles.as_mut().unwrap(),
                        batch,
                    )
                    .await
                    .map_err(|error| match responsible(row, contexts) {
                        Some(subject) => error.attribute(subject),
                        None => error,
                    })?;
                    if restart_drain {
                        // A pre-gate insert can finish after the first drain.
                        apply_restart(cursor, RecordRestart::LateReference);
                        contexts.clear();
                        return Ok(());
                    }
                }
                RecordRoute::Keep | RecordRoute::ReadReferences => {}
            }
        }
        batches::remove(
            db,
            entry,
            batches::DeletePage { rows, ids: &ids },
            contexts,
            now,
            options,
            batch,
        )
        .await?;
        let progress = page_progress(
            batch.waiting,
            batch.has_more,
            page.complete,
            batch.progressed(),
            untouched,
        );
        if progress.save_position {
            cursor.selector = page.selector;
            cursor.after = page.after;
        }
        if progress.advance {
            cursor.advance();
        }
        if progress.read_next {
            untouched += 1;
            continue;
        }
        batch.has_more = cursor.operation < operations.len();
        return Ok(());
    }
    Ok(())
}

// formal: core — Project the catalog rule and feed its exact scan pass and selector class to the checked record route. | store::account_erasure::record_rules::record_selector
fn selector_for_page(rule: &Rule, indexed: bool) -> RecordSelector {
    record_selector(
        &SelectorClass {
            indexed: rule.indexed,
            destructive: selectors::destructive(rule.erasure),
            reference: matches!(rule.erasure, Erasure::Reference(_)),
            proven_absent: matches!(
                rule.erasure,
                Erasure::ProvenAbsent(_) | Erasure::ProvenAbsentJson(_)
            ),
        },
        indexed,
    )
}

// formal: core — Publish the proved page and billing reset and discard the retained graph only for the late-reference restart. | store::account_erasure::record_rules::restart_record_scan
fn apply_restart(cursor: &mut Cursor, cause: RecordRestart) {
    let scan = restart_record_scan(cause, cursor.billing_after.take(), cursor.billing_checked);
    cursor.operation = scan.operation;
    cursor.after = scan.after;
    cursor.selector = scan.selector;
    cursor.billing_after = scan.billing_after;
    cursor.billing_checked = scan.billing_checked;
    if scan.rebuild_references {
        cursor.drain_complete = false;
        cursor.drain_until = None;
        cursor.retained_profiles = None;
        cursor.retained_profile_owners.clear();
        cursor.profile_discovery = None;
    }
}

// formal: core — Consult the actual Sandbox claim result only when the page admission rule requests it. | store::account_erasure::record_rules::page_admission
async fn confirmed_page(
    db: &Database,
    contexts: &mut [Context],
    options: Options<'_>,
    collection: &str,
    destructive_or_reference: bool,
) -> Result<bool, Error> {
    let action = match page_admission(collection, destructive_or_reference, None) {
        PageAdmission::ReadConfirmation => {
            let confirmed = super::sandbox_claims::confirm_page(
                db,
                contexts,
                options
                    .sandbox_claim_operations
                    .filter(|_| options.sandbox_claims),
            )
            .await?;
            page_admission(collection, destructive_or_reference, Some(confirmed))
        }
        action => action,
    };
    Ok(matches!(action, PageAdmission::Apply))
}

fn responsible<'a>(row: &mongodb::bson::Document, contexts: &'a [Context]) -> Option<&'a str> {
    fn contains(value: &mongodb::bson::Bson, subject: &str) -> bool {
        match value {
            mongodb::bson::Bson::String(value) => value == subject,
            mongodb::bson::Bson::Document(value) => {
                value.values().any(|value| contains(value, subject))
            }
            mongodb::bson::Bson::Array(values) => {
                values.iter().any(|value| contains(value, subject))
            }
            _ => false,
        }
    }
    contexts
        .iter()
        .find(|context| {
            row.values().any(|value| contains(value, &context.subject))
                || ["_id", "profile_id"].into_iter().any(|field| {
                    row.get_str(field)
                        .is_ok_and(|id| context.sets.values().any(|ids| ids.contains(id)))
                })
        })
        .map(|context| context.subject.as_str())
}

#[test]
fn live_outbox_name_never_skips_its_claim_confirmation() {
    let action = page_admission(
        cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS,
        false,
        None,
    );
    assert!(matches!(action, PageAdmission::ReadConfirmation));
}
