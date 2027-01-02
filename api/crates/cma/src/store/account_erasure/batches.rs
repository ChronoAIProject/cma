//! Index-compatible bounded selection and final idempotent delete fences.
use super::{
    batch_rules::{
        redact_as_profile, redaction_effect, redaction_input, remaining_row, removal_route,
        removed_page, row_membership, RedactionEffect, RedactionInput, RemainingRow, RemovalFilter,
        RemovalWrite, RowMembership,
    },
    catalog::{Entry, Erasure},
    context::Context,
    guards,
    references::Redaction,
    selectors, *,
};
use crate::store::durability::majority_collection;
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Bson, Document};

use super::erase_guild_shares::erase_guild_shares;
use super::erase_source_log::erase_source_log;

// formal: core — Use the exact collection and catalog rule to decide whether to read the selector and include the row. | store::account_erasure::batch_rules::row_membership
pub(super) fn matches(entry: &Entry, rule: Erasure, row: &Document, context: &Context) -> bool {
    let owner_rule = matches!(rule, Erasure::Owner(_));
    let protected = context.protects(row);
    match row_membership(entry.collection, owner_rule, protected, None) {
        RowMembership::ReadSelector => {
            let selected = selectors::matches(rule, row, context);
            matches!(
                row_membership(entry.collection, owner_rule, protected, Some(selected)),
                RowMembership::Included
            )
        }
        RowMembership::Included | RowMembership::Excluded => false,
    }
}
#[cfg(test)]
pub(super) async fn select(
    db: &Database,
    entry: &Entry,
    indexed: bool,
    contexts: &[Context],
    after: Option<&Bson>,
) -> Result<Vec<Document>, Error> {
    if indexed {
        Ok(super::indexed::page(db, entry, contexts, None, after)
            .await?
            .rows)
    } else {
        super::scan::page(db, entry.collection, after)
            .await
            .map_err(Error::from)
    }
}
pub(super) struct DeletePage<'a> {
    pub rows: &'a [Document],
    pub ids: &'a [Bson],
}
pub(super) struct IdentityScope<'a> {
    pub subjects: &'a BTreeSet<String>,
    pub agents: &'a BTreeSet<String>,
}
// formal: core — Follow the proved collection, filter and write route, then use the acknowledged count and attributed hold. | MongoDB retained Agent exclusion and Iterator::find | Exclude each exact Agent ID returned by the primary query and attribute to the first context with a matching catalog rule. | store::account_erasure::batch_rules::removal_route
pub(super) async fn remove(
    db: &Database,
    entry: &Entry,
    page: DeletePage<'_>,
    contexts: &[Context],
    now: &str,
    options: Options<'_>,
    batch: &mut Batch,
) -> Result<(), Error> {
    let DeletePage { rows, ids } = page;
    use crate::store::usage_reports::{INVALIDATED_FIELD, JOBS};
    let route = removal_route(
        entry.collection,
        options.retain_legal_consents,
        ids.is_empty(),
    );
    if matches!(route.write, RemovalWrite::Noop) {
        return Ok(());
    }
    if let RemovalWrite::RetainConsents = route.write {
        use crate::store::retained_consents;
        retained_consents::prepare(db).await?;
        for id in ids {
            let subject = id.as_str().ok_or(Error::InvalidRecord(entry.collection))?;
            if retained_consents::erase_user(db, subject)
                .await
                .map_err(|error| error.attribute(subject))?
            {
                *batch.deleted.entry(entry.collection.into()).or_default() += 1;
            }
        }
        return Ok(());
    }
    let filter = match route.filter {
        RemovalFilter::UnretainedObserver => {
            // Lease creation writes its source Agent in the same transaction.
            // Once the source is gone, no delayed acquisition can recreate a
            // deleted observer. Retained sources are not erasure authority.
            let present: Vec<_> = majority_collection::<Document>(db, "agents")
                .find(doc! {"_id":{"$in":ids}})
                .projection(doc! {"_id":1})
                .limit(500)
                .await?
                .try_collect::<Vec<_>>()
                .await?;
            let retained: Vec<_> = present.iter().filter_map(|row| row.get("_id")).collect();
            doc! {"_id":{"$in":ids,"$nin":retained}}
        }
        RemovalFilter::Sandbox => guards::sandbox_filter(contexts, ids, now)?,
        RemovalFilter::Usage => {
            doc! {"$and":[{"_id":{"$in":ids}},guards::usage_filter(options.billing_enabled)]}
        }
        RemovalFilter::Billing => guards::billing_filter(rows, ids),
        RemovalFilter::Identifiers => doc! {"_id":{"$in":ids}},
    };
    if route.invalidate_reports {
        let reports = rows
            .iter()
            .filter(|row| row.get("_id").is_some_and(|id| ids.contains(id)))
            .map(|row| {
                row.get_str("report_id")
                    .map_err(|_| Error::InvalidRecord(entry.collection))
            })
            .collect::<Result<BTreeSet<_>, _>>()?;
        // This majority write conflicts with the projection publication on
        // the same job. Keep the fence through later generations: erasure
        // can proceed after this acknowledgement without holding a lease.
        majority_collection::<Document>(db, JOBS)
            .update_many(
                doc! {"_id":{"$in":reports.into_iter().collect::<Vec<_>>()}},
                doc! {"$set":{INVALIDATED_FIELD:true}},
            )
            .await?;
    }
    let removed = match route.write {
        RemovalWrite::SourceLog => erase_source_log(db, rows, ids, filter).await?,
        RemovalWrite::Sandbox => super::sandbox_claims::erase_sandbox_page(db, filter).await?,
        RemovalWrite::GuildShare => erase_guild_shares(db, ids, filter).await?,
        RemovalWrite::Many => {
            majority_collection::<Document>(db, entry.collection)
                .delete_many(filter)
                .await?
                .deleted_count
        }
        RemovalWrite::Noop | RemovalWrite::RetainConsents => {
            return Err(Error::InvalidRecord(entry.collection));
        }
    };
    let expected = ids.len() as u64;
    let page = removed_page(removed, expected, None);
    if let Some(count) = page.count {
        *batch.deleted.entry(entry.collection.into()).or_default() += count;
    }
    if !page.read_remaining {
        return Ok(());
    }
    let remaining = majority_collection::<Document>(db, entry.collection)
        .find(doc! {"_id":{"$in":ids}})
        .limit(500)
        .await?
        .try_collect::<Vec<_>>()
        .await?;
    // An overlapping worker already deleting a row is success, not debt.
    for row in &remaining {
        let hold = match route.filter {
            RemovalFilter::Usage => guards::report_usage(row, options.billing_enabled),
            RemovalFilter::Billing => guards::report_billing(row),
            _ => None,
        };
        if let RemainingRow::ReadOwner(reason) = remaining_row::<_, &str>(hold, None) {
            use super::record_rules::{first_selector_match, SelectorObservation, SelectorQuery};
            let observations: Vec<_> = contexts
                .iter()
                .enumerate()
                .flat_map(|(index, context)| {
                    entry.rules.iter().map(move |rule| SelectorObservation {
                        selection: None,
                        matched: matches(entry, rule.erasure, row, context),
                        context: index,
                    })
                })
                .collect();
            let owner = first_selector_match(SelectorQuery::RemainingOwner, &observations)
                .map(|index| contexts[index].subject.as_str());
            if let RemainingRow::Block { owner, reason } = remaining_row(Some(reason), Some(owner))
            {
                return Err(Error::blocked(owner, reason));
            }
        }
    }
    if removed_page(removed, expected, Some(remaining.len())).retry {
        batch.waiting = true;
        batch.has_more = true;
    }
    Ok(())
}
// formal: core — Apply the proved redaction consequence to the batch and carry a new drain requirement. | store::account_erasure::batch_rules::redaction_effect
fn count_redaction(name: &str, outcome: Redaction, batch: &mut Batch, counted: bool) -> bool {
    let effect = redaction_effect(outcome, counted);
    match effect {
        RedactionEffect::CountRedacted => *batch.redacted.entry(name.into()).or_default() += 1,
        RedactionEffect::CountDeleted => *batch.deleted.entry(name.into()).or_default() += 1,
        RedactionEffect::Retry => batch.has_more = true,
        RedactionEffect::Wait | RedactionEffect::RestartDrain => {
            batch.waiting = true;
            batch.has_more = true;
        }
        RedactionEffect::None => {}
    }
    matches!(effect, RedactionEffect::RestartDrain)
}

// formal: core — Apply the identity result before content redaction. Carry the exact proved row and prior count, use its collection route and apply the final proved effect. | store::account_erasure::batch_rules::redaction_input
pub(super) async fn redact(
    db: &Database,
    entry: &Entry,
    row: &Document,
    identity_scope: IdentityScope<'_>,
    now: &str,
    retained: &mut BTreeSet<String>,
    batch: &mut Batch,
) -> Result<bool, Error> {
    let IdentityScope { subjects, agents } = identity_scope;
    let identity = super::identity_refs::redact(db, entry.collection, row, subjects).await?;
    count_redaction(entry.collection, identity, batch, false);
    let fresh;
    let next = match redaction_input(identity, row, None) {
        RedactionInput::ReadFresh => {
            fresh = majority_collection::<Document>(db, entry.collection)
                .find_one(
                    doc! {"_id":row.get("_id").cloned().ok_or(Error::InvalidRecord(entry.collection))?},
                )
                .await?;
            redaction_input(identity, row, Some(fresh.as_ref()))
        }
        next => next,
    };
    let RedactionInput::Use {
        row,
        already_counted,
    } = next
    else {
        return Ok(false);
    };
    let outcome = if redact_as_profile(entry.collection) {
        super::profile_refs::apply(db, entry.collection, row, subjects, retained, now).await?
    } else {
        super::references::redact_content(db, entry.collection, row, subjects, agents, now).await?
    };
    Ok(count_redaction(
        entry.collection,
        outcome,
        batch,
        already_counted,
    ))
}

#[test]
fn live_collection_names_select_their_special_removal_routes() {
    use crate::store::{agent_observation, directory, guild_shares, usage_reports};
    assert!(matches!(
        removal_route(agent_observation::COLLECTION, false, false).filter,
        RemovalFilter::UnretainedObserver
    ));
    assert!(matches!(
        removal_route(directory::USERS, true, false).write,
        RemovalWrite::RetainConsents
    ));
    assert!(matches!(
        removal_route(guild_shares::COLLECTION, false, false).write,
        RemovalWrite::GuildShare
    ));
    assert!(removal_route(usage_reports::ROWS, false, false).invalidate_reports);
    assert!(removal_route(usage_reports::CHARTS, false, false).invalidate_reports);
}
