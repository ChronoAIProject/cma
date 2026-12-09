//! Owner-scoped projection of the retained channel and configured admission.
use super::{
    definition::hash_secret,
    management::{load, ManagementError, ManagementState},
    profile_revision,
};
use crate::auth::Creator;
use cmaeg_core::{
    channel::{AdmissionPolicy, ChannelDefinition, Platform, Source},
    ids::ChannelId,
    seal::MasterKeyRing,
};
use serde::Serialize;
use serde_json::{json, Value};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct ChannelConfigurationView {
    channel_id: String,
    record_id: String,
    channel_version: u64,
    observed_at: String,
    sources: Vec<SourceConfigurationView>,
    profile_revision: ProfileRevisionConfigurationView,
}

#[derive(Serialize, ToSchema)]
struct SourceConfigurationView {
    source_id: String,
    identity_scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    saved_admission: Option<AdmissionPolicy>,
    #[schema(value_type = String)]
    identity_verification: SourceIdentityVerification,
    management: SourceAdmissionManagement,
    sync: SourceConfigurationSync,
    effectivity: SourceConfigurationEffectivity,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum SourceIdentityVerification {
    PlatformVerified,
    TrustedNormalized,
    Unavailable,
}

#[derive(Serialize, ToSchema)]
struct SourceAdmissionManagement {
    #[schema(value_type = String)]
    authority: SourceAdmissionAuthority,
    /// Whether the owner can edit the admission policy saved in this channel.
    can_edit: bool,
    #[schema(value_type = String)]
    reason_code: ConfigurationReasonCode,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum SourceAdmissionAuthority {
    Channel,
    Unknown,
}

#[derive(Serialize, ToSchema)]
struct SourceConfigurationSync {
    #[schema(value_type = String)]
    status: SourceConfigurationSyncStatus,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum SourceConfigurationSyncStatus {
    NotRequired,
    Unknown,
}

#[derive(Serialize, ToSchema)]
struct SourceConfigurationEffectivity {
    #[schema(value_type = String)]
    status: SourceConfigurationEffectivityStatus,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum SourceConfigurationEffectivityStatus {
    Unconfirmed,
}

#[derive(Serialize, ToSchema)]
struct ProfileRevisionConfigurationView {
    consumer_id: String,
    #[schema(value_type = String)]
    scope: ProfileRevisionScope,
    #[schema(value_type = String)]
    availability: ProfileRevisionAvailability,
    #[schema(value_type = String)]
    reason_code: ConfigurationReasonCode,
    #[serde(skip_serializing_if = "Option::is_none")]
    current_revision: Option<u64>,
    profile_digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    baseline_complete: Option<bool>,
    editable_fields: Vec<&'static str>,
    requires_new_agent_key: bool,
    #[schema(value_type = Vec<String>)]
    restrictions: Vec<ConfigurationReasonCode>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum ProfileRevisionScope {
    FuturePartitionAssignments,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum ProfileRevisionAvailability {
    Ready,
    Disabled,
    BaselineRequired,
    Unsupported,
    Restricted,
    Unknown,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum ConfigurationReasonCode {
    ChannelAdmission,
    UpstreamAuthorityUnconfirmed,
    AdmissionNotApplicable,
    ChannelCreationIncomplete,
    ChannelMutationPending,
    ProfileRevisionWritesDisabled,
    ProfileRevisionUnsupported,
    ProfileRevisionCustodyUnavailable,
    ProfileRevisionBaselineRequired,
    ProfileRevisionCapacityReached,
    ProfileRevisionReady,
}

pub(crate) async fn read(
    state: &ManagementState,
    creator: &Creator,
    id: &ChannelId,
) -> Result<ChannelConfigurationView, ManagementError> {
    let initial = load(state, creator, id).await?;
    let definition = &initial.definition;
    let view = ChannelConfigurationView {
        channel_id: id.to_string(),
        record_id: definition.record_id.to_string(),
        channel_version: initial.record.version,
        observed_at: OffsetDateTime::now_utc().format(&Rfc3339).map_err(|_| {
            ManagementError::Internal("configuration observation time unavailable".into())
        })?,
        sources: definition
            .sources
            .iter()
            .map(|source| source_view(&state.master_keys, definition, source))
            .collect::<Result<_, _>>()?,
        profile_revision: profile_view(state, definition)?,
    };
    let current = load(state, creator, id).await?;
    // Both reads use the record authority. Cached or later values cannot complete this snapshot.
    if current.record.version != initial.record.version
        || current.record.blob != initial.record.blob
    {
        tracing::debug!(
            observed_version = initial.record.version,
            current_version = current.record.version,
            "channel configuration changed during observation"
        );
        return Err(ManagementError::Conflict {
            expected: initial.record.version,
            actual: Some(current.record.version),
        });
    }
    Ok(view)
}

fn channel_restriction(definition: &ChannelDefinition) -> Option<ConfigurationReasonCode> {
    if definition
        .creation
        .as_ref()
        .is_some_and(|creation| !creation.ready)
    {
        return Some(ConfigurationReasonCode::ChannelCreationIncomplete);
    }
    if definition.mutation.is_some() {
        return Some(ConfigurationReasonCode::ChannelMutationPending);
    }
    None
}

fn source_view(
    keys: &MasterKeyRing,
    definition: &ChannelDefinition,
    source: &Source,
) -> Result<SourceConfigurationView, ManagementError> {
    let source_id = source.source_id().as_str().to_owned();
    let (admission, identity_verification, identity) = source_facts(source);
    let context = json!([
        definition.owner.kind,
        definition.owner.subject,
        definition.record_id,
        source_id,
        definition.connection_ref,
        identity
    ]);
    // Retained identity lists can be larger than the custody helper's input limit.
    let digest = hash_secret(&context.to_string());
    let identity_scope = keys
        .custody_fingerprint(
            keys.derivation_kid(),
            "channel-configuration-source-v1",
            b"",
            digest.as_bytes(),
        )
        .ok_or_else(|| ManagementError::Internal("source identity scope unavailable".into()))?;
    let relay = matches!(source, Source::NyxidRelay { .. });
    let restriction = channel_restriction(definition);
    let management = match (admission.is_some(), relay) {
        (true, false) => SourceAdmissionManagement {
            authority: SourceAdmissionAuthority::Channel,
            can_edit: restriction.is_none(),
            reason_code: restriction.unwrap_or(ConfigurationReasonCode::ChannelAdmission),
        },
        (true, true) => SourceAdmissionManagement {
            authority: SourceAdmissionAuthority::Unknown,
            can_edit: restriction.is_none(),
            reason_code: restriction
                .unwrap_or(ConfigurationReasonCode::UpstreamAuthorityUnconfirmed),
        },
        (false, _) => SourceAdmissionManagement {
            authority: SourceAdmissionAuthority::Unknown,
            can_edit: false,
            reason_code: ConfigurationReasonCode::AdmissionNotApplicable,
        },
    };
    Ok(SourceConfigurationView {
        source_id,
        identity_scope,
        saved_admission: admission.cloned(),
        identity_verification,
        management,
        sync: SourceConfigurationSync {
            status: if relay {
                SourceConfigurationSyncStatus::Unknown
            } else {
                SourceConfigurationSyncStatus::NotRequired
            },
        },
        effectivity: SourceConfigurationEffectivity {
            status: SourceConfigurationEffectivityStatus::Unconfirmed,
        },
    })
}

fn source_facts(source: &Source) -> (Option<&AdmissionPolicy>, SourceIdentityVerification, Value) {
    use SourceIdentityVerification::{PlatformVerified, TrustedNormalized, Unavailable};
    match source {
        Source::NativeLark(source) => (
            Some(&source.admission),
            PlatformVerified,
            json!(source.identity),
        ),
        Source::Telegram {
            bot_id, admission, ..
        } => (
            Some(admission),
            PlatformVerified,
            json!(["telegram", bot_id]),
        ),
        Source::Discord {
            bot_id, admission, ..
        } => (
            Some(admission),
            PlatformVerified,
            json!(["discord", bot_id]),
        ),
        Source::Whatsapp {
            app_id,
            waba_id,
            phone_number_id,
            admission,
            ..
        } => (
            Some(admission),
            PlatformVerified,
            json!([app_id, waba_id, phone_number_id]),
        ),
        Source::NyxidRelay {
            issuer,
            route_ids,
            platform,
            bot_id,
            lark_resources,
            verify_raw_event,
            trust_normalized,
            admission,
            ..
        } => {
            let mut routes: Vec<_> = route_ids.iter().collect();
            routes.sort_unstable();
            let mode = if platform.verifies_raw_event()
                || (*verify_raw_event && matches!(platform, Platform::Discord | Platform::Whatsapp))
            {
                PlatformVerified
            } else if *trust_normalized {
                TrustedNormalized
            } else {
                Unavailable
            };
            (
                Some(admission),
                mode,
                json!([issuer, platform, routes, bot_id, lark_resources]),
            )
        }
        Source::Custom { auth, .. } => (None, Unavailable, json!(auth)),
        Source::Github {
            app_ref,
            installation_ids,
            repository_ids,
            ..
        } => (
            None,
            Unavailable,
            json!([app_ref, installation_ids, repository_ids]),
        ),
    }
}

fn profile_view(
    state: &ManagementState,
    definition: &ChannelDefinition,
) -> Result<ProfileRevisionConfigurationView, ManagementError> {
    use ConfigurationReasonCode as Reason;
    use ProfileRevisionAvailability as Availability;
    let consumer = definition
        .consumer(None)
        .ok_or_else(|| ManagementError::Internal("default consumer unavailable".into()))?;
    let history = definition.secrets.profile_revisions.as_ref();
    let (availability, reason_code) = if let Some(reason) = channel_restriction(definition) {
        (Availability::Restricted, reason)
    } else if !profile_revision::can_baseline(definition)
        || state
            .providers
            .require_allowlisted(&consumer.provider.slug)
            .is_err()
    {
        (
            Availability::Unsupported,
            Reason::ProfileRevisionUnsupported,
        )
    } else if !state.profile_revisions_enabled {
        (
            Availability::Disabled,
            Reason::ProfileRevisionWritesDisabled,
        )
    } else if !state.records.channel_mutation_custody()
        || state.resolver.profile_assignment_store().is_err()
        || consumer.credential.is_none()
    {
        (
            Availability::Unknown,
            Reason::ProfileRevisionCustodyUnavailable,
        )
    } else if !history.is_some_and(|value| value.baseline_complete) {
        (
            Availability::BaselineRequired,
            Reason::ProfileRevisionBaselineRequired,
        )
    } else if history
        .is_some_and(|value| value.retained.len() >= profile_revision::MAX_RETAINED_REVISIONS)
    {
        (
            Availability::Restricted,
            Reason::ProfileRevisionCapacityReached,
        )
    } else {
        (Availability::Ready, Reason::ProfileRevisionReady)
    };
    let ready = matches!(availability, Availability::Ready);
    Ok(ProfileRevisionConfigurationView {
        consumer_id: consumer.id.as_str().to_owned(),
        scope: ProfileRevisionScope::FuturePartitionAssignments,
        availability,
        reason_code,
        current_revision: history.map(|value| value.current_revision),
        profile_digest: consumer.profile_digest.to_owned(),
        baseline_complete: history.map(|value| value.baseline_complete),
        editable_fields: if ready {
            vec![
                "/context/system_prompt",
                "/context/skills",
                "/model",
                "/permission/service_scope",
            ]
        } else {
            Vec::new()
        },
        requires_new_agent_key: true,
        restrictions: if ready { Vec::new() } else { vec![reason_code] },
    })
}
