//! Prepare and publish an immutable report projection with the original transaction.
use super::usage_reports::{
    build_chart_totals, build_owner_chart_projections, build_ranked_projections, expires,
    optional_query_error, unavailable, ProjectionBatch, ProjectionManifest, TotalProjection,
    CHARTS, GENERATION_FIELD, INVALIDATED_FIELD, JOBS, MANIFEST_FIELD, ROWS,
};
use crate::{
    pool::DB_DEADLINE,
    report_projection_writer_rules::{
        projection_contributor, projection_embedded_charge, projection_keep_family,
        projection_family_action, projection_manifest_action, projection_manifest_size,
        projection_optional_work, projection_page_bytes,
        projection_publication, projection_readback, projection_source_checks, projection_source_count,
        projection_write_needs_readback, projection_writer_budget, OptionalProjectionFamily,
        ProjectionCharge, ProjectionCountTarget, ProjectionFamilyAction, ProjectionManifestAction,
        ProjectionReadPath, ProjectionReadback, ProjectionRetainedMarker,
    },
    report_work::ReportLease,
    sandbox_metrics::{MetricsError, Report, Result},
    transaction_scope as tx, ReportingStore,
};
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Document, RawDocumentBuf};
use std::time::{Duration, Instant};

impl ReportingStore {
    // formal: core — Apply the exact projection manifest action to the original BSON pages. | crate::report_projection_writer_rules::projection_manifest_action
    pub async fn prepare_aggregate_projections(
        &self,
        lease: &ReportLease,
        report: &Report,
        totals: Option<TotalProjection>,
        overall_deadline: Instant,
        report_bytes: i64,
        collection: &str,
    ) -> Result<()> {
        let started = Instant::now();
        let (batch, row_count, chart_count) = match self
            .build_projections_with_totals(lease, report, totals, overall_deadline, report_bytes)
            .await
        {
            Ok(batch) => batch,
            Err(MetricsError::Busy) => {
                tracing::info!(target: "cma::store::usage_reports::budget",
                    stage = "aggregate_projection", result = "generation_budget",
                    elapsed_ms = started.elapsed().as_millis() as u64);
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let remaining = batch.remaining_bytes();
        let mut documents = batch.into_documents();
        let budget = remaining.saturating_add(
            documents
                .iter()
                .map(|document| document.as_bytes().len())
                .sum::<usize>(),
        );
        // Optional result families may be omitted as a whole if their parent
        // commitments do not fit the exact reserved bytes or metadata limit.
        let mut omission = 0;
        let (manifest, bytes) = loop {
            let sizes = documents.iter().map(|document| document.as_bytes().len() as u64).collect::<Vec<_>>();
            let page_bytes = projection_page_bytes(&sizes).ok_or(MetricsError::Busy)?;
            let candidate = match Self::projection_manifest(lease.generation, &documents, page_bytes) {
                Ok(candidate) => Some(candidate),
                Err(MetricsError::Busy) => None,
                Err(error) => return Err(error),
            };
            let charge = candidate.as_ref().map(|(_, charge)| *charge);
            match projection_manifest_action(charge, budget, documents.len(), omission) {
                ProjectionManifestAction::Publish(charge) => {
                    let (manifest, _) = candidate.expect("admitted projection manifest");
                    break (manifest, charge);
                }
                ProjectionManifestAction::Empty | ProjectionManifestAction::Exhausted => return Ok(()),
                ProjectionManifestAction::Omit { family, next } => {
                    documents.retain(|document| projection_keep_family(document.get_str("kind").ok(), family));
                    omission = next;
                    tracing::info!(target: "cma::store::usage_reports::budget", stage="aggregate_projection", family, result="manifest_budget");
                }
            }
        };
        let stored = self
            .persist_projection_manifest(
                lease,
                &documents,
                bytes,
                &manifest,
                (row_count, chart_count),
                report_bytes,
                collection,
            )
            .await?;
        tracing::info!(target: "cma::store::usage_reports::budget",
            stage = "aggregate_projection", stored, bytes, chunks = documents.len(),
            elapsed_ms = started.elapsed().as_millis() as u64);
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    // formal: blocked — Tokio supplies the clock to the common MongoDB build and its proved projection_optional_work plan. | store::report_projection_writer::tests::mongo::aggregate_projection_binds_actual_mongo_contributors_and_replays_publication
    pub async fn build_projections(
        &self,
        lease: &ReportLease,
        report: &Report,
        report_bytes: i64,
    ) -> Result<(ProjectionBatch, i64, i64)> {
        self.build_projections_with_totals(
            lease,
            report,
            None,
            Instant::now() + Duration::from_secs(30),
            report_bytes,
        )
        .await
    }

    // formal: blocked — MongoDB supplies the original job and child collections to projection_writer_budget, and Tokio supplies the family deadlines. | store::report_projection_writer::tests::mongo::aggregate_projection_binds_actual_mongo_contributors_and_replays_publication
    async fn build_projections_with_totals(
        &self,
        lease: &ReportLease,
        report: &Report,
        totals: Option<TotalProjection>,
        overall_deadline: Instant,
        report_bytes: i64,
    ) -> Result<(ProjectionBatch, i64, i64)> {
        // The job counts are written together with every immutable source chunk.
        // Erasure fences this parent before removing any source document.
        let job = self
            .collection(JOBS)
            .find_one(lease.fence())
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?
            .ok_or(MetricsError::Unavailable)?;
        if job.contains_key(INVALIDATED_FIELD) {
            return Err(MetricsError::Unavailable);
        }
        let row_count = job.get_i64("row_count").map_err(unavailable)?;
        let chart_count = job.get_i64("chart_count").map_err(unavailable)?;
        self.retained_counts(report, &job).await?;
        let base = doc! {"report_id":&report.report_id,"generation":lease.generation,
        "document_schema_version":1_i64,"expires_at":expires(report.expires_at + 60)};
        // All completed families share the original report byte reservation.
        // Each optional family is built in a scratch batch. Only complete
        // families enter the immutable generation manifest.
        let work_deadline = overall_deadline
            .checked_sub(Duration::from_secs(3))
            .ok_or(MetricsError::Busy)?;
        let reserved = job.get_i64("reserved_bytes").map_err(unavailable)?;
        let stored = job.get_i64("bytes").map_err(unavailable)?;
        let budget = projection_writer_budget(report_bytes, reserved, stored)
            .ok_or(MetricsError::Busy)?;
        let mut batch = ProjectionBatch::new(budget);
        let deadline = work_deadline.min(Instant::now() + Duration::from_secs(10));
        if Instant::now() >= deadline {
            return Err(MetricsError::Busy);
        }
        Self::within_family_deadline(
            deadline,
            self.build_contributors(report, &base, &mut batch, deadline),
        )
        .await?;
        let mut family = ProjectionBatch::new(batch.remaining_bytes());
        if let Some(totals) = totals {
            totals.append(&base, &mut family, row_count, &lease.holder)?;
        } else {
            Self::within_family_deadline(
                deadline,
                build_chart_totals(
                    &self.collection(CHARTS),
                    report,
                    &base,
                    &mut family,
                    DB_DEADLINE,
                    deadline,
                ),
            )
            .await?;
        }
        batch.append(family)?;

        // Optional construction can time out or refuse its remaining bytes.
        // A scratch batch never contributes an incomplete family.
        let charts = self.collection(CHARTS);
        for work in projection_optional_work(report.scope.admin) {
            let mut family = ProjectionBatch::new(batch.remaining_bytes());
            let deadline = work_deadline.min(Instant::now() + Duration::from_secs(work.seconds));
            if Instant::now() >= deadline || !work.allowed {
                continue;
            }
            let result = match work.family {
                OptionalProjectionFamily::Ranked => {
                    Self::within_family_deadline(
                        deadline,
                        build_ranked_projections(
                            &charts, report, &base, &mut family, DB_DEADLINE, deadline,
                        ),
                    )
                    .await
                }
                OptionalProjectionFamily::AllocatedOwner => {
                    Self::within_family_deadline(
                        deadline,
                        self.build_owner_allocation_projections(report, &base, &mut family, deadline),
                    )
                    .await
                }
                OptionalProjectionFamily::ExplicitOwnerChart => {
                    Self::within_family_deadline(
                        deadline,
                        build_owner_chart_projections(
                            &charts, report, &base, &mut family, DB_DEADLINE, deadline,
                        ),
                    )
                    .await
                }
            };
            Self::finish_family(&mut batch, family, result, work.label)?;
        }
        Ok((batch, row_count, chart_count))
    }

    // formal: blocked — Tokio supplies the timeout and elapsed error before the proved projection_family_action handles the family. | actual_projection_timeout_returns_busy
    async fn within_family_deadline<T>(
        deadline: Instant,
        work: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), work)
            .await
            .map_err(|_| MetricsError::Busy)?
    }

    // formal: core — Apply the exact family action to the original BSON batch. | crate::report_projection_writer_rules::projection_family_action
    fn finish_family(
        batch: &mut ProjectionBatch,
        family: ProjectionBatch,
        result: Result<()>,
        name: &'static str,
    ) -> Result<()> {
        match projection_family_action(result) {
            ProjectionFamilyAction::Append => batch.append(family),
            ProjectionFamilyAction::Skip => {
                tracing::info!(target: "cma::store::usage_reports::budget", stage = "aggregate_projection", family = name, result = "family_budget");
                Ok(())
            }
            ProjectionFamilyAction::Return(error) => Err(error),
        }
    }

    // formal: blocked — The MongoDB group cursor supplies each original owner to projection_contributor. | store::report_projection_writer::tests::mongo::aggregate_projection_binds_actual_mongo_contributors_and_replays_publication
    async fn build_contributors(
        &self,
        report: &Report,
        base: &Document,
        batch: &mut ProjectionBatch,
        deadline: Instant,
    ) -> Result<()> {
        let mut cursor = self
            .collection(ROWS)
            .aggregate([
                doc! {"$match":{"report_id":&report.report_id}},
                doc! {"$group":{"_id":"$owner"}},
            ])
            .max_time(DB_DEADLINE)
            .await
            .map_err(optional_query_error)?;
        while let Some(row) = cursor
            .try_next()
            .await
            .map_err(optional_query_error)?
        {
            if Instant::now() >= deadline {
                return Err(MetricsError::Busy);
            }
            let contributor = projection_contributor(row.get_str("_id").map_err(unavailable)?);
            let mut membership = base.clone();
            // Evidence of contribution must survive independently scheduled TTL
            // deletion of source rows and result pages.
            membership.remove("expires_at");
            membership.extend(
                doc! {"kind":contributor.kind,"series":contributor.owner,"contributor":contributor.owner,
                "metric":contributor.metric,"chunk":contributor.chunk},
            );
            batch.push(membership)?;
        }
        Ok(())
    }

    // formal: blocked — MongoDB BSON serializes the manifest for the proved projection_embedded_charge. | actual_projection_manifest_charges_page_and_embedded_bson_bytes
    fn projection_manifest(
        generation: i64,
        documents: &[RawDocumentBuf],
        page_bytes: i64,
    ) -> Result<(Document, i64)> {
        let mut manifest = ProjectionManifest::build(generation, documents, page_bytes)?;
        ProjectionManifest::bounded_len(&manifest)?;
        // BSON embeds the same elements without a second document header.
        let length = mongodb::bson::serialize_to_vec(
            &doc! {GENERATION_FIELD: generation, MANIFEST_FIELD: &manifest},
        )
        .map_err(unavailable)?
        .len() as u64;
        let charged = match projection_embedded_charge(page_bytes, length) {
            ProjectionCharge::Exact(bytes) => bytes,
            ProjectionCharge::InvalidEncoding => return Err(MetricsError::Unavailable),
            ProjectionCharge::Busy => return Err(MetricsError::Busy),
        };
        manifest.insert("bytes", charged);
        Ok((manifest, charged))
    }

    #[cfg(any(test, feature = "test-support"))]
    // formal: blocked — The MongoDB transaction publishes or reads back the exact generation from projection_publication. | store::report_projection_writer::tests::mongo::aggregate_projection_binds_actual_mongo_contributors_and_replays_publication
    pub async fn persist_projections(
        &self,
        lease: &ReportLease,
        documents: &[RawDocumentBuf],
        bytes: i64,
        source_counts: (i64, i64),
        report_bytes: i64,
        collection: &str,
    ) -> Result<bool> {
        let (manifest, bytes) = match Self::projection_manifest(lease.generation, documents, bytes) {
            Ok(value) => value,
            Err(MetricsError::Busy) => return Ok(false),
            Err(error) => return Err(error),
        };
        self.persist_projection_manifest(
            lease, documents, bytes, &manifest, source_counts, report_bytes, collection,
        ).await
    }

    // formal: core — Use the original MongoDB update, ordered source checks, pages and majority readback. | crate::report_projection_writer_rules::projection_publication
    async fn persist_projection_manifest(
        &self,
        lease: &ReportLease,
        documents: &[RawDocumentBuf],
        bytes: i64,
        manifest: &Document,
        source_counts: (i64, i64),
        report_bytes: i64,
        collection: &str,
    ) -> Result<bool> {
        let result = tx::run(
            &self.client,
            (self, lease, documents, bytes, manifest, source_counts, report_bytes, collection),
            |&(store, lease, documents, bytes, manifest, (rows, charts), report_bytes, collection), session| {
                Box::pin(async move {
                    let mut fence = lease.fence();
                    fence.insert(INVALIDATED_FIELD, doc! {"$exists":false});
                    fence.insert("row_count", rows);
                    fence.insert("chart_count", charts);
                    let parent = store
                        .collection(JOBS)
                        .find_one(fence.clone())
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?
                        .ok_or(MetricsError::Unavailable)?;
                    let mut sized = parent;
                    sized.insert(GENERATION_FIELD, lease.generation);
                    sized.insert(MANIFEST_FIELD, manifest.clone());
                    if !projection_manifest_size(
                        mongodb::bson::serialize_to_vec(&sized).map_err(tx::unavailable)?.len(),
                    ) {
                        return Ok(false);
                    }
                    let publication = projection_publication(
                        &lease.report.report_id, lease.generation, rows, charts, bytes, report_bytes,
                    ).ok_or_else(|| tx::domain(MetricsError::Unavailable))?;
                    let has_budget = doc! {"$and":[fence.clone(),{
                        "bytes":{"$lte":publication.room},
                        "$expr":{"$lte":[{"$add":["$bytes",bytes]},"$reserved_bytes"]},
                        GENERATION_FIELD:{"$exists":false},
                    }]};
                    let write = store
                        .collection(JOBS)
                        .update_one(
                            has_budget,
                            doc! {"$inc":{"bytes":publication.charge},
                            "$set":{GENERATION_FIELD:publication.generation,MANIFEST_FIELD:manifest,
                                "expires_at":mongodb::bson::Bson::Null}},
                        )
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    if projection_write_needs_readback(write.matched_count) {
                        let current = store
                            .collection(JOBS)
                            .find_one(fence)
                            .session(&mut *session)
                            .await
                            .map_err(tx::mongo)?;
                        return match projection_readback(
                            ProjectionReadPath::Transaction, current.as_ref().map(|job| projection_marker(job, manifest)),
                            lease.generation,
                        ) {
                            ProjectionReadback::Confirmed => Ok(true),
                            ProjectionReadback::NotPublished => Ok(false),
                            ProjectionReadback::Unavailable | ProjectionReadback::Wait => {
                                Err(MetricsError::Unavailable.into())
                            }
                        };
                    }
                    for check in projection_source_checks(publication.rows, publication.charts) {
                        let sources = match check.target {
                            ProjectionCountTarget::Rows => ROWS,
                            ProjectionCountTarget::Charts => CHARTS,
                        };
                        let actual = store
                            .collection(sources)
                            .count_documents(doc! {"report_id":publication.report_id})
                            .session(&mut *session)
                            .await
                            .map_err(tx::mongo)?;
                        if !projection_source_count(actual, check.expected) {
                            return Err(MetricsError::Unavailable.into());
                        }
                    }
                    store
                        .collection(collection)
                        .clone_with_type::<RawDocumentBuf>()
                        .insert_many(documents)
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    Ok(true)
                })
            },
            self.transaction_policy,
        )
        .await;
        if !matches!(result, Err(MetricsError::Unavailable)) {
            return result;
        }
        // An acknowledged marker and its pages are one commit. Read the exact
        // manifest from the original fenced job before accepting an uncertain reply.
        let mut fence = lease.fence();
        fence.insert(INVALIDATED_FIELD, doc! {"$exists":false});
        fence.insert("row_count", source_counts.0);
        fence.insert("chart_count", source_counts.1);
        let jobs = cma_kit_mongo::majority_collection::<Document>(&self.db, JOBS);
        let confirmed = tokio::time::timeout(DB_DEADLINE, async {
            loop {
                let job = jobs.find_one(fence.clone()).max_time(DB_DEADLINE).await?;
                match projection_readback(
                    ProjectionReadPath::Majority, job.as_ref().map(|job| projection_marker(job, manifest)),
                    lease.generation,
                ) {
                    ProjectionReadback::Confirmed => return Ok::<_, mongodb::error::Error>(true),
                    ProjectionReadback::NotPublished | ProjectionReadback::Unavailable => return Ok(false),
                    ProjectionReadback::Wait => {}
                }
                // The primary can have applied the commit while the majority
                // snapshot still shows the previous version of this job.
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        })
        .await;
        match confirmed {
            Ok(Ok(true)) => Ok(true),
            Ok(Err(error)) => Err(unavailable(error)),
            Ok(Ok(false)) | Err(_) => result,
        }
    }
}

// formal: blocked — MongoDB BSON supplies the exact generation width and document equality used by projection_readback. | actual_bson_projection_marker_keeps_missing_malformed_and_exact_values
fn projection_marker(job: &Document, candidate: &Document) -> ProjectionRetainedMarker {
    ProjectionRetainedMarker {
        generation: job.get(GENERATION_FIELD).map(|value| value.as_i64()),
        manifest_equal: job.get(MANIFEST_FIELD).map(|value| {
            value.as_document().map(|manifest| manifest == candidate)
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod mongo;

    #[test]
    fn actual_projection_manifest_charges_page_and_embedded_bson_bytes() {
        let generation = 4_i64;
        let bytes = mongodb::bson::serialize_to_vec(&doc! {
            "kind": "contributor", "generation": generation, "owner": "fixture-owner",
        })
        .unwrap();
        let page_bytes = bytes.len() as i64;
        let page = RawDocumentBuf::from_bytes(bytes).unwrap();
        let (manifest, charge) =
            ReportingStore::projection_manifest(generation, &[page], page_bytes).unwrap();
        let stored = mongodb::bson::serialize_to_vec(&doc! {
            GENERATION_FIELD: generation, MANIFEST_FIELD: &manifest,
        })
        .unwrap();
        assert_eq!(charge, page_bytes + stored.len() as i64 - 5);
        assert_eq!(manifest.get_i64("bytes").unwrap(), charge);
    }

    #[test]
    fn actual_bson_projection_marker_keeps_missing_malformed_and_exact_values() {
        let manifest = doc! {"bytes": 7_i64};
        let expected = 4_i64;
        let read = |job: &Document| {
            projection_readback(
                ProjectionReadPath::Majority,
                Some(projection_marker(job, &manifest)),
                expected,
            )
        };
        assert!(matches!(read(&doc! {}), ProjectionReadback::Wait));
        assert!(matches!(
            read(&doc! {GENERATION_FIELD: 4_i32, MANIFEST_FIELD: &manifest}),
            ProjectionReadback::NotPublished,
        ));
        assert!(matches!(
            read(&doc! {GENERATION_FIELD: expected, MANIFEST_FIELD: {"bytes": 7_i32}}),
            ProjectionReadback::NotPublished,
        ));
        assert!(matches!(
            read(&doc! {GENERATION_FIELD: expected, MANIFEST_FIELD: &manifest}),
            ProjectionReadback::Confirmed,
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn actual_projection_timeout_returns_busy() {
        let deadline = (tokio::time::Instant::now() + Duration::from_secs(2)).into_std();
        let ready = ReportingStore::within_family_deadline(deadline, async { Ok(7) }).await;
        assert_eq!(ready.unwrap(), 7);
        let expired = ReportingStore::within_family_deadline(
            deadline,
            std::future::pending::<Result<()>>(),
        )
        .await;
        assert!(matches!(expired, Err(MetricsError::Busy)));
    }
}
