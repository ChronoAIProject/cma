//! Bounded owner rankings over the frozen report, never a new collection job.
use super::*;
use crate::sandbox_metrics::{
    cursor::Cursor, disambiguate_options_with_context, option_label, FilterOption, Metric,
    OptionContext, OptionKind, Order, OwnerAllocation, OwnerAllocationQuery, OwnerAllocations,
    OwnerContextAccess, Report, Sort,
};
use crate::{
    pool::DB_DEADLINE,
    report_options_rules::{options_cursor, options_page_size},
    report_owner_allocation_rules::{
        allocation_amount_bits, allocation_cursor_amount, allocation_cursor_position,
        allocation_member_matches, allocation_metric, allocation_page_length, allocation_rank,
        allocation_rank_at, allocation_size, owner_allocation_coverage, owner_allocation_identity,
        owner_allocation_window,
    },
    ReportingStore,
};
use futures_util::TryStreamExt;
use std::time::Instant;

impl ReportingStore {
    // formal: core — MongoDB aggregation, the application clock and cursor codec use the proved owner-allocation scope and page rules. | crate::report_owner_allocation_rules::owner_allocation_access
    #[allow(
        clippy::too_many_arguments,
        reason = "the application supplies three existing effects"
    )]
    pub async fn read_owner_allocations<T>(
        &self,
        report: &Report,
        query: OwnerAllocationQuery,
        owner_context: OwnerContextAccess,
        begin_read: impl FnOnce() -> Result<T>,
        projections_allowed: impl FnOnce() -> bool,
        projections: &'static str,
        probe: bool,
    ) -> Result<OwnerAllocations> {
        owner_allocation_access(report.scope.admin)?;
        let limit = query.validate()?;
        let _timer = begin_read()?;
        let metric = allocation_metric(query.metric);
        let hash = format!("owner-allocations-v1:{}", metric.field);
        let sort = match query.metric {
            Metric::Cpu => Sort::AllocatedCpuCoreHours,
            Metric::Memory => Sort::AllocatedMemoryGibHours,
            Metric::Disk => Sort::AllocatedDiskGibHours,
        };
        let after = query
            .cursor
            .as_deref()
            .map(|token| {
                self.signer.decode(
                    token,
                    &report.scope,
                    &report.report_id,
                    &hash,
                    sort,
                    Order::Desc,
                )
            })
            .transpose()?;
        let mut page = Vec::new();
        if let Some(after) = after.as_ref() {
            let value = after
                .last_value
                .as_f64()
                .filter(|v| allocation_amount_bits(v.to_bits()).is_some())
                .ok_or_else(|| MetricsError::Invalid("Invalid owner allocation cursor.".into()))?;
            page.push(doc! {"$match":{"$or":[
                {"allocated_hours":{"$lt":value}},
                {"allocated_hours":value,"_id":{"$gt":&after.sandbox_id}}
            ]}});
        }
        page.extend([
            doc! {"$sort":{"allocated_hours":-1,"_id":1}},
            doc! {"$limit":i64::from(options_page_size(limit))},
        ]);
        let projected = self
            .projected_family(report, "owner_allocation", projections_allowed())
            .await?;
        let (collection, mut pipeline) = if let Some(manifest) = projected.as_ref() {
            (
                projections,
                vec![
                    doc! {"$match":{"report_id":&report.report_id,"generation":manifest.generation,
                    "document_schema_version":1_i64,"kind":"owner_allocation","metric":metric.index}},
                    doc! {"$project":{"_id":"$series","allocated_hours":1,"sandbox_count":1,"complete":1,"projection_document":"$$ROOT"}},
                ],
            )
        } else {
            (ROWS, owner_totals(report, metric.field).into())
        };
        // Resolve names across the entire cohort, including equal-context
        // ties whose owners appear on different pages.
        let mut facets = doc! {"page":page,"count":[{"$count":"total"}],"identities":[
            {"$project":{"_id":1}},
            {"$sort":{"_id":1}},
            {"$lookup":{"from":"users","localField":"_id","foreignField":"_id","as":"identity"}},
            {"$project":{"name":{"$arrayElemAt":["$identity.display_name",0]},
                "first_seen_at":{"$arrayElemAt":["$identity.first_seen_at",0]}}}
        ]};
        if projected.is_some() {
            facets.insert(
                "coverage",
                vec![doc! {"$group":{"_id":null,"members":{"$sum":"$sandbox_count"}}}],
            );
        }
        pipeline.push(doc! {"$facet":facets});
        // Mongo errors can include user data. Do not log driver errors here.

        let query_started = probe.then(Instant::now);
        let mut cursor = self
            .collection(collection)
            .aggregate(pipeline)
            .allow_disk_use(false)
            .max_time(DB_DEADLINE)
            .await
            .map_err(|_| MetricsError::Unavailable)?;
        let document = cursor
            .try_next()
            .await
            .map_err(|_| MetricsError::Unavailable)?
            .ok_or(MetricsError::Unavailable)?;
        if let Some(manifest) = projected.as_ref() {
            verify_allocation_page(manifest, query.metric, after.as_ref(), limit, &document)?;
            verify_allocation_coverage(
                &document,
                report.summary.as_ref().map(|summary| summary.sandbox_count),
            )?;
        }
        if let Some(query_started) = query_started {
            tracing::info!(target: "cma::store::usage_reports::budget", reason = "owner_aggregate_sample", probe = true, elapsed_ms = query_started.elapsed().as_millis() as u64);
        }
        let labels_started = probe.then(Instant::now);
        let total_count = document
            .get_array("count")
            .map_err(|_| MetricsError::Unavailable)?
            .first()
            .and_then(|v| v.as_document())
            .and_then(|v| {
                v.get_i64("total")
                    .or_else(|_| v.get_i32("total").map(i64::from))
                    .ok()
            })
            .unwrap_or(0) as u64;
        let mut labels = Vec::new();
        let mut contexts = Vec::new();
        for value in document
            .get_array("identities")
            .map_err(|_| MetricsError::Unavailable)?
        {
            let row = value.as_document().ok_or(MetricsError::Unavailable)?;
            let subject = row.get_str("_id").map_err(|_| MetricsError::Unavailable)?;
            labels.push(FilterOption {
                value: subject.into(),
                label: option_label(OptionKind::Owner, subject, row.get_str("name").ok()),
                disambiguator: None,
            });
            contexts.push(OptionContext::owner_with_access(
                row.get_str("first_seen_at").ok(),
                owner_context,
            ));
        }
        disambiguate_options_with_context(&mut labels, &contexts);
        let mut labels: std::collections::HashMap<_, _> = labels
            .into_iter()
            .map(|label| (label.value.clone(), label))
            .collect();
        if let Some(labels_started) = labels_started {
            tracing::info!(target: "cma::store::usage_reports::budget", reason = "owner_labels_sample", probe = true, elapsed_ms = labels_started.elapsed().as_millis() as u64);
        }
        let mut items = Vec::new();
        for value in document
            .get_array("page")
            .map_err(|_| MetricsError::Unavailable)?
        {
            let row = value.as_document().ok_or(MetricsError::Unavailable)?;
            let subject = row.get_str("_id").map_err(|_| MetricsError::Unavailable)?;
            let allocated_hours = match row.get("allocated_hours") {
                Some(mongodb::bson::Bson::Double(v)) => *v,
                Some(mongodb::bson::Bson::Int64(v)) => *v as f64,
                Some(mongodb::bson::Bson::Int32(v)) => f64::from(*v),
                _ => return Err(MetricsError::Unavailable),
            };
            if allocation_amount_bits(allocated_hours.to_bits()).is_none() {
                return Err(MetricsError::Unavailable);
            }
            let label = labels.remove(subject).ok_or(MetricsError::Unavailable)?;
            items.push(OwnerAllocation {
                subject: subject.into(),
                label: label.label,
                disambiguator: label.disambiguator,
                allocated_hours,
                sandbox_count: row
                    .get_i64("sandbox_count")
                    .map_err(|_| MetricsError::Unavailable)? as u64,
                complete: row
                    .get_bool("complete")
                    .map_err(|_| MetricsError::Unavailable)?,
            });
        }
        let next = if let Some(last) = options_cursor(items.len(), limit)? {
            items.pop();
            let last = items.get(last).ok_or(MetricsError::Unavailable)?;
            Some(self.signer.encode(&Cursor {
                principal: report.scope.principal.clone(),
                admin: true,
                filter_hash: hash,
                report_id: report.report_id.clone(),
                sort,
                order: Order::Desc,
                last_value: last.allocated_hours.into(),
                last_null: false,
                sandbox_id: last.subject.clone(),
            })?)
        } else {
            None
        };
        Ok(OwnerAllocations {
            report_id: report.report_id.clone(),
            metric: query.metric,
            unit: metric.unit.into(),
            items,
            next,
            total_count,
        })
    }

    // formal: core — MongoDB aggregation and clock effects follow the proved deadline and rank plans. | crate::report_owner_allocation_rules::allocation_rank
    pub async fn build_owner_allocation_projections(
        &self,
        report: &Report,
        base: &Document,
        batch: &mut ProjectionBatch,
        deadline: Instant,
    ) -> Result<()> {
        for metric in [Metric::Cpu, Metric::Memory, Metric::Disk] {
            let metric = allocation_metric(metric);
            let mut pipeline = owner_totals(report, metric.field).to_vec();
            pipeline.push(doc! {"$sort":{"allocated_hours":-1,"_id":1}});
            let mut cursor = self
                .collection(ROWS)
                .aggregate(pipeline)
                .allow_disk_use(false)
                .max_time(DB_DEADLINE)
                .await
                .map_err(optional_query_error)?;
            let mut rank = 0_i64;
            while let Some(mut row) = cursor.try_next().await.map_err(optional_query_error)? {
                if Instant::now() >= deadline {
                    return Err(MetricsError::Busy);
                }
                let owner = row
                    .remove("_id")
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .ok_or(MetricsError::Unavailable)?;
                let mut document = base.clone();
                document.extend(doc! {"kind":"owner_allocation","metric":metric.index,
                "series":owner,"chunk":0_i64,"allocation_rank":rank});
                document.extend(row);
                batch.push(document)?;
                rank = match allocation_rank(rank) {
                    Some(next) => next,
                    None => rank + 1,
                };
            }
        }
        Ok(())
    }
}

pub use crate::report_owner_allocation_rules::owner_allocation_access;

// formal: core — Decode the BSON coverage count and compare it with the stored report. | crate::report_owner_allocation_rules::owner_allocation_coverage
pub fn verify_allocation_coverage(response: &Document, expected: Option<u64>) -> Result<()> {
    let members = response
        .get_array("coverage")
        .map_err(unavailable)?
        .first()
        .and_then(|value| value.as_document())
        .and_then(|value| value.get_i64("members").ok())
        .unwrap_or(0);
    if owner_allocation_coverage(members, expected) {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

// formal: core — MongoDB BSON and its projection manifest verify through the proved owner identity, cursor position and page window. | crate::report_owner_allocation_rules::owner_allocation_identity
pub fn verify_allocation_page(
    manifest: &ProjectionManifest,
    metric: Metric,
    after: Option<&Cursor>,
    limit: u16,
    response: &Document,
) -> Result<()> {
    let metric = allocation_metric(metric).index;
    let order = manifest.allocation_order(metric)?;
    let entries: Vec<&Document> = order
        .iter()
        .map(|entry| entry.as_document().ok_or(MetricsError::Unavailable))
        .collect::<Result<_>>()?;
    let mut membership = std::collections::BTreeSet::new();
    let mut owners = Vec::with_capacity(entries.len());
    for entry in &entries {
        let owner = entry.get_str("owner").map_err(unavailable)?;
        if !membership.insert(owner) {
            return Err(MetricsError::Unavailable);
        }
        owners.push(owner);
    }
    let actual = response.get_array("identities").map_err(unavailable)?;
    if !allocation_page_length(0, membership.len(), actual.len()) {
        return Err(MetricsError::Unavailable);
    }
    for (value, expected) in actual.iter().zip(membership) {
        if !allocation_member_matches(
            expected,
            value.as_document().and_then(|row| row.get_str("_id").ok()),
        ) {
            return Err(MetricsError::Unavailable);
        }
    }
    let count = response
        .get_array("count")
        .map_err(unavailable)?
        .first()
        .and_then(|value| value.as_document())
        .and_then(|row| {
            row.get_i64("total")
                .or_else(|_| row.get_i32("total").map(i64::from))
                .ok()
        })
        .unwrap_or(0);
    if !allocation_size(entries.len(), count) {
        return Err(MetricsError::Unavailable);
    }
    let cursor_position = if let Some(after) = after {
        let position = allocation_cursor_position(&owners, &after.sandbox_id)
            .ok_or(MetricsError::Unavailable)?;
        let amount = allocation_number(
            entries[position]
                .get("amount")
                .ok_or(MetricsError::Unavailable)?,
        )?;
        if !allocation_cursor_amount(
            after.last_value.as_f64().map(f64::to_bits),
            amount.to_bits(),
        ) {
            return Err(MetricsError::Unavailable);
        }
        Some(position)
    } else {
        None
    };
    let (start, end) = owner_allocation_window(entries.len(), cursor_position, limit)
        .ok_or(MetricsError::Unavailable)?;
    let expected = &entries[start..end];
    let page = response.get_array("page").map_err(unavailable)?;
    if !allocation_page_length(start, end, page.len()) {
        return Err(MetricsError::Unavailable);
    }
    for (index, (row, expected)) in page.iter().zip(expected).enumerate() {
        let row = row.as_document().ok_or(MetricsError::Unavailable)?;
        let owner = expected.get_str("owner").map_err(unavailable)?;
        let source = row
            .get_document("projection_document")
            .map_err(unavailable)?;
        if !owner_allocation_identity(
            owner,
            row.get_str("_id").ok(),
            source.get_str("series").ok(),
            source.get_i64("allocation_rank").ok(),
            allocation_rank_at(start, index).ok_or(MetricsError::Unavailable)?,
        ) || source.get("allocated_hours") != expected.get("amount")
            || ["allocated_hours", "sandbox_count", "complete"]
                .iter()
                .any(|key| row.get(*key) != source.get(*key))
        {
            return Err(MetricsError::Unavailable);
        }
        manifest.verify_document("owner_allocation", metric, owner, source)?;
    }
    Ok(())
}

// formal: no decision — Decode the supported BSON number tags into the original Rust representation.
fn allocation_number(value: &mongodb::bson::Bson) -> Result<f64> {
    match value {
        mongodb::bson::Bson::Double(value) => Ok(*value),
        mongodb::bson::Bson::Int64(value) => Ok(*value as f64),
        mongodb::bson::Bson::Int32(value) => Ok(f64::from(*value)),
        _ => Err(MetricsError::Unavailable),
    }
}

// formal: no decision — Carry the report ID and metric field to the fixed aggregation stage.
fn owner_totals(report: &Report, field: &str) -> [Document; 2] {
    [
        doc! {"$match":{"report_id":&report.report_id}},
        doc! {"$group":{"_id":"$owner",
        "allocated_hours":{"$sum":format!("$record.allocated_period.{field}")},
        "sandbox_count":{"$sum":1_i64},
        "complete":{"$min":"$record.allocated_period.complete"}}},
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::RawDocumentBuf;

    #[test]
    fn allocation_page_requires_the_committed_order_and_lookahead() {
        let owners = [("a", 3.0), ("b", 2.0), ("c", 1.0)];
        let documents: Vec<_> = owners.iter().enumerate().map(|(rank, (owner, amount))| doc! {
            "generation":1_i64,"kind":"owner_allocation","metric":0_i64,"series":owner,
            "chunk":0_i64,"allocation_rank":rank as i64,"allocated_hours":amount,"sandbox_count":1_i64,"complete":true,
        }).collect();
        let raw: Vec<_> = documents
            .iter()
            .map(|doc| RawDocumentBuf::try_from(doc).unwrap())
            .collect();
        let bytes = raw.iter().map(|doc| doc.as_bytes().len() as i64).sum();
        let manifest = ProjectionManifest::build(1, &raw, bytes).unwrap();
        let manifest = ProjectionManifest::parse(1, &manifest).unwrap();
        let row = |index: usize| {
            doc! {"_id":owners[index].0,"allocated_hours":owners[index].1,
            "sandbox_count":1_i64,"complete":true,"projection_document":&documents[index]}
        };
        let response = |page: Vec<Document>| doc! {"page":page,"count":[{"total":3}],"identities":[{"_id":"a"},{"_id":"b"},{"_id":"c"}]};
        verify_allocation_page(
            &manifest,
            Metric::Cpu,
            None,
            1,
            &response(vec![row(0), row(1)]),
        )
        .unwrap();
        assert!(matches!(
            verify_allocation_page(&manifest, Metric::Cpu, None, 1, &response(vec![row(0)])),
            Err(MetricsError::Unavailable)
        ));
        let after = Cursor {
            principal: "fixture".into(),
            admin: true,
            filter_hash: String::new(),
            report_id: "fixture".into(),
            sort: Sort::AllocatedCpuCoreHours,
            order: Order::Desc,
            last_value: 3.0.into(),
            last_null: false,
            sandbox_id: "a".into(),
        };
        verify_allocation_page(
            &manifest,
            Metric::Cpu,
            Some(&after),
            1,
            &response(vec![row(1), row(2)]),
        )
        .unwrap();
        assert!(matches!(
            verify_allocation_page(
                &manifest,
                Metric::Cpu,
                Some(&after),
                1,
                &response(vec![row(2)])
            ),
            Err(MetricsError::Unavailable)
        ));
    }
}
