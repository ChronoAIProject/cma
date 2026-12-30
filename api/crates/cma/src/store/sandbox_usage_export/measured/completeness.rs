//! Publish measured completeness only from an exact closed lifecycle timeline.
use super::{
    freeze::{Manifest, MeasuredPublication},
    *,
};
use crate::store::sandbox_events::TransactionEventError;
use crate::store::sandbox_usage_export::completeness::MinuteOutcome;
use cma_usage::completeness_contract::{Basis, Number};
use cma_usage::usage_export::measured::{
    contributions::{measured_contributions, ContributionError},
    statement::measured_statement,
    timeline::{check_timeline, MeasuredTimelineChange},
};
use cma_usage::usage_export::measured_completeness_rules::{
    measured_completeness_subject, measured_hold_coordinates, measured_newer_mapping_hold,
    MeasuredCompletenessSubject,
};
use mongodb::ClientSession;

impl CaptureStore {
    pub(super) async fn stage_measured_hold(
        &self,
        session: &mut ClientSession,
        stream: &MeasuredStream,
        publication: &MeasuredPublication,
    ) -> Result<(), TransactionEventError> {
        let input = &publication.manifest.input;
        let Some(mut previous) = self
            .retained_statement(
                session,
                &stream.source_stream,
                input.minute,
                Basis::Measured,
            )
            .await?
        else {
            return Ok(());
        };
        let Some(hold) =
            measured_hold_coordinates(publication.manifest.hold.as_deref(), input.mapping_revision)
                .map_err(|_| TransactionEventError::Domain(corrupt()))?
        else {
            return Ok(());
        };
        previous.producer_hold = Some(hold.reason.to_owned());
        previous.measured_mapping_revision = Some(Number(hold.mapping_revision));
        let outcome = self
            .stage_statement(session, &stream.source_stream, input.minute, previous)
            .await?;
        self.record_outcome(
            session,
            &stream.source_stream,
            input.minute,
            Basis::Measured,
            outcome,
        )
        .await
    }

    pub(super) async fn stage_measured_completeness(
        &self,
        session: &mut ClientSession,
        stream: &MeasuredStream,
        manifest: &Manifest,
        head: &FactHead,
    ) -> Result<MinuteOutcome, TransactionEventError> {
        use TransactionEventError::Domain;
        let input = &manifest.input;
        if let Some(previous) = self
            .retained_statement(
                session,
                &stream.source_stream,
                input.minute,
                Basis::Measured,
            )
            .await?
        {
            if measured_newer_mapping_hold(
                previous.producer_hold.is_some(),
                previous
                    .measured_mapping_revision
                    .map(|revision| revision.0),
                input.mapping_revision,
            ) {
                return Ok(MinuteOutcome::Retry("newer_mapping_hold"));
            }
        }
        let Some(mut statement) = self
            .retained_statement(
                session,
                &stream.source_stream,
                input.minute,
                Basis::Allocated,
            )
            .await?
        else {
            return Ok(MinuteOutcome::Retry("allocated_statement_pending"));
        };
        if !measured_completeness_subject(
            MeasuredCompletenessSubject {
                epoch: &statement.source_epoch,
                owner: &statement.owner.subject,
                sandbox: &statement.sandbox_id,
            },
            MeasuredCompletenessSubject {
                epoch: &stream.source_epoch,
                owner: &stream.owner,
                sandbox: &stream.sandbox_id,
            },
        ) || statement.scope.start_ms.0 != input.minute * 1000
            || statement.scope.end_ms.0 != (input.minute + 60) * 1000
        {
            return Ok(MinuteOutcome::Held("source_scope_mismatch"));
        }
        // The immutable source captures in the measured snapshot must be exactly
        // the allocated statement's timeline. A later capture cannot insert into
        // the already closed monotonic source boundary.
        if let Some(change) =
            check_timeline(&statement.timeline, &input.captures).map_err(|_| Domain(corrupt()))?
        {
            let reason = match change {
                MeasuredTimelineChange::Count => "timeline_count_changed",
                MeasuredTimelineChange::Source => "timeline_source_changed",
            };
            return Ok(MinuteOutcome::Retry(reason));
        }
        let Some(frozen) = manifest.frozen.as_ref() else {
            return Ok(MinuteOutcome::Retry("measured_manifest_missing"));
        };
        let contributions = match measured_contributions(
            input,
            stream,
            frozen.fact(),
            &head.fact_id,
            std::mem::take(&mut statement.contributions),
        ) {
            Ok(contributions) => contributions,
            Err(ContributionError::MixedResource) => {
                return Ok(MinuteOutcome::Held("mixed_resource_incarnation"));
            }
            Err(ContributionError::ExtentOverflow) => return Err(Domain(corrupt())),
            Err(ContributionError::ExtentMismatch) => {
                return Ok(MinuteOutcome::Retry("measured_extent_mismatch"));
            }
            Err(ContributionError::MissingResource) => {
                return Ok(MinuteOutcome::Retry("residual_resource_missing"));
            }
        };
        let statement = measured_statement(
            statement,
            contributions,
            stream,
            head,
            input.mapping_revision,
        )
        .map_err(|_| Domain(corrupt()))?;
        self.stage_statement(session, &stream.source_stream, input.minute, statement)
            .await
    }
}
