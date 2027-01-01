pub use super::home_state::validate_reservation_finality;
use super::home_state::{validate_home, validate_home_reservation};
use super::*;
use crate::{
    outbox_debt_rules::historical_credential_evidence,
    outbox_retire_plan_rules::{
        retirement_guard_lineage, RetirementMintTarget, RetirementPlanLink,
    },
    outbox_row_state::{
        decode_row_targets, normalize_debt_targets, observe_historical_issuance,
        observe_historical_key_ids, observe_historical_payload, observe_native_payload,
        observe_source_guard, HistoricalKeyIds, NormalizedDebtTargetsError,
    },
    outbox_row_state_rules::{
        debt_resource_kind, outbox_row_class, positive_channel_binding_version, row_link_admission,
        row_link_identity, row_mint_included, stored_source_key_matches,
        HistoricalDebtPayloadRoute, NativeDebtPayloadRoute, OutboxRowClass,
    },
};

use cma_core_store::outbox_debt_state::{
    permits_resolution, permits_settlement, DebtClass, DebtPhase, DebtState,
};
pub use cma_core_store::outbox_debt_state::{GuardResolution, RetireLink};

// formal: no decision — Copy the original operation ID and fence into the stored link.
pub fn retirement_link_from_origin(origin: &Origin) -> RetireLink {
    RetireLink {
        op_id: origin.op_id.clone(),
        fence: origin.op_fence,
    }
}

// formal: no decision — Preserve the existing WriterError for the BSON target decoder.
fn targets<T: serde::de::DeserializeOwned>(payload: &Document) -> Result<Vec<T>, WriterError> {
    decode_row_targets(payload).ok_or(WriterError::Invalid("debt targets"))
}

// formal: blocked — Decode the original BSON payload through observe_native_payload and historical_debt_payload_route. | outbox_row_state::original_outbox_decoder_routes
pub fn decode_payload(
    row: &Document,
    kind: CompensationDebtKind,
    origin: Option<&Origin>,
) -> Result<DebtPayload, WriterError> {
    validate_state(row, kind, origin)?;
    let payload = row
        .get_document("payload")
        .map_err(|_| WriterError::Invalid("debt payload"))?;
    if let Some(origin) = origin {
        let intent = match observe_native_payload(kind, payload) {
            NativeDebtPayloadRoute::MintGuard => {
                let mint = origin
                    .mint_guard_key(payload)
                    .ok_or(WriterError::Invalid("guard mint identity"))?;
                let prepared =
                    prepared(row)?.ok_or(WriterError::Invalid("payable mint reservation"))?;
                PendingIntent::CredentialRevoke(vec![prepared.target(mint)])
            }
            NativeDebtPayloadRoute::CredentialTargets => {
                PendingIntent::CredentialRevoke(targets(payload)?)
            }
            NativeDebtPayloadRoute::ChannelTargets => {
                PendingIntent::ChannelUnbind(targets(payload)?)
            }
            NativeDebtPayloadRoute::HomeReservation => {
                let reservation = payload
                    .get_document("reservation")
                    .map_err(|_| WriterError::Invalid("home reservation"))?;
                PendingIntent::HomeReservationRelease(Box::new(decode(reservation)?))
            }
            NativeDebtPayloadRoute::HomeGroup => PendingIntent::HomeReleaseGroup(targets(payload)?),
            NativeDebtPayloadRoute::ConfirmedHome => {
                PendingIntent::HomeStorageRelease(Box::new(decode(payload)?))
            }
            NativeDebtPayloadRoute::PoolClaim => {
                let decoded: PoolClaimCleanupPayload = decode(payload)?;
                decoded.validate(origin)?;
                return Ok(DebtPayload::PoolClaimCleanup(Box::new(decoded)));
            }
        };
        return Ok(match intent.validated(origin)? {
            PendingIntent::CredentialRevoke(targets) => DebtPayload::Credentials(targets),
            PendingIntent::ChannelUnbind(targets) => DebtPayload::Channels(targets),
            PendingIntent::HomeStorageRelease(target) => DebtPayload::Home(target),
            PendingIntent::HomeReservationRelease(reservation) => {
                DebtPayload::HomeReservation(reservation)
            }
            PendingIntent::HomeReleaseGroup(targets) => DebtPayload::HomeGroup(targets),
        });
    }
    match observe_historical_payload(kind) {
        HistoricalDebtPayloadRoute::Credential => {
            let mint = if crate::outbox_row_state::observe_historical_mint(payload) {
                let prepared = PreparedMintIdentity {
                    provider_identity: string(payload, "provider_identity")?.to_owned(),
                    request_digest: string(payload, "request_digest")?.to_owned(),
                };
                prepared.validate()?;
                Some(prepared.target(string(payload, "mint_op_id")?))
            } else {
                None
            };
            let key_ids = match observe_historical_key_ids(payload) {
                HistoricalKeyIds::Empty => Vec::new(),
                HistoricalKeyIds::Decode(keys) => keys
                    .iter()
                    .map(|key| {
                        let key = key
                            .as_str()
                            .ok_or(WriterError::Invalid("historical key id"))?;
                        nonempty(key)?;
                        Ok(key.to_owned())
                    })
                    .collect::<Result<Vec<_>, WriterError>>()?,
                HistoricalKeyIds::Invalid => {
                    return Err(WriterError::Invalid("historical key ids"))
                }
            };
            let unobserved = observe_historical_issuance(payload)
                .ok_or(WriterError::Invalid("historical issuance evidence"))?;
            if !historical_credential_evidence(mint.is_some(), key_ids.len(), unobserved) {
                return Err(WriterError::Invalid("historical credential evidence"));
            }
            Ok(DebtPayload::MigratedCredential {
                mint,
                key_ids,
                unobserved,
            })
        }
        HistoricalDebtPayloadRoute::Home => {
            super::identity::validate_migrated_home(
                payload,
                string(row, "sandbox_id")?,
                string(row, "owner_id")?,
            )?;
            Ok(DebtPayload::MigratedHome(payload.clone()))
        }
        HistoricalDebtPayloadRoute::InvalidChannel => {
            Err(WriterError::Invalid("historical channel debt"))
        }
        HistoricalDebtPayloadRoute::InvalidPoolClaim => {
            Err(WriterError::Invalid("historical pool claim cleanup debt"))
        }
    }
}

// formal: no decision — Translate the original target selection errors.
fn normalized_targets<T: Eq, K: Ord>(
    targets: Vec<T>,
    identity: impl Fn(&T) -> Result<K, WriterError>,
) -> Result<Vec<T>, WriterError> {
    normalize_debt_targets(targets, identity).map_err(|error| match error {
        NormalizedDebtTargetsError::Identity(error) => error,
        NormalizedDebtTargetsError::Conflict => WriterError::Invalid("conflicting targets"),
        NormalizedDebtTargetsError::Empty => WriterError::Invalid("empty payable obligation"),
    })
}

impl PendingIntent {
    /// The same target invariants govern publication, dispatch, and settlement.
    // formal: blocked — Validate original typed targets and BSON write range after debt_resource_kind and normalize_debt_targets. | outbox_row_state::outbox_targets_keep_sorted_identity_and_first_refusal
    pub fn validated(self, origin: &Origin) -> Result<Self, WriterError> {
        let kind = match &self {
            Self::ChannelUnbind(_) => CompensationDebtKind::ChannelUnbind,
            Self::CredentialRevoke(_) => CompensationDebtKind::CredentialRevoke,
            Self::HomeStorageRelease(_)
            | Self::HomeReservationRelease(_)
            | Self::HomeReleaseGroup(_) => CompensationDebtKind::HomeStorageRelease,
        };
        if !debt_resource_kind(kind, matches!(origin.resource, DebtResource::Sandbox(_))) {
            return Err(WriterError::Invalid("debt kind for origin resource"));
        }
        Ok(match self {
            Self::CredentialRevoke(targets) => {
                Self::CredentialRevoke(normalized_targets(targets, |target| {
                    Ok(match target {
                        CredentialTarget::Mint {
                            mint_op_id,
                            provider_identity,
                            request_digest,
                        } => {
                            nonempty(mint_op_id)?;
                            PreparedMintIdentity {
                                provider_identity: provider_identity.clone(),
                                request_digest: request_digest.clone(),
                            }
                            .validate()?;
                            (0, mint_op_id.clone(), String::new())
                        }
                        CredentialTarget::Key {
                            provider_identity,
                            provider_key_id,
                        } => {
                            nonempty(provider_identity)?;
                            nonempty(provider_key_id)?;
                            (1, provider_identity.clone(), provider_key_id.clone())
                        }
                    })
                })?)
            }
            Self::ChannelUnbind(targets) => {
                Self::ChannelUnbind(normalized_targets(targets, |target| {
                    for value in [
                        &target.channel_id,
                        &target.connection_ref,
                        &target.binding_id,
                    ] {
                        nonempty(value)?;
                    }
                    if !positive_channel_binding_version(target.version) {
                        return Err(WriterError::Invalid("binding version"));
                    }
                    signed(target.version)?;
                    Ok((
                        target.channel_id.clone(),
                        target.connection_ref.clone(),
                        target.binding_id.clone(),
                    ))
                })?)
            }
            Self::HomeStorageRelease(target) => {
                validate_home(&target, origin)?;
                Self::HomeStorageRelease(target)
            }
            Self::HomeReservationRelease(reservation) => {
                validate_home_reservation(&reservation, origin)?;
                Self::HomeReservationRelease(reservation)
            }
            Self::HomeReleaseGroup(targets) => {
                Self::HomeReleaseGroup(normalized_targets(targets, |target| {
                    target.validated_identity(origin)
                })?)
            }
        })
    }
}

impl PendingIntent {
    // formal: blocked — Encode the validated targets under the stored field names of their kind. | BSON boundary | The stored document is outside the proof. | outbox::debt_store_mongo_tests::outbox_writer_pins_ws0_wire_key_and_shard_vectors
    pub fn immutable_payload(
        &self,
        origin: &Origin,
    ) -> Result<(CompensationDebtKind, Document), WriterError> {
        let (kind, targets) = match self.clone().validated(origin)? {
            Self::CredentialRevoke(targets) => (CREDENTIAL, bson::serialize_to_bson(&targets)),
            Self::ChannelUnbind(targets) => (
                CompensationDebtKind::ChannelUnbind,
                bson::serialize_to_bson(&targets),
            ),
            Self::HomeStorageRelease(target) => {
                return Ok((
                    CompensationDebtKind::HomeStorageRelease,
                    encode(target.as_ref())?,
                ));
            }
            Self::HomeReservationRelease(reservation) => {
                return Ok((
                    CompensationDebtKind::HomeStorageRelease,
                    doc! {"reservation": encode(reservation.as_ref())?},
                ));
            }
            Self::HomeReleaseGroup(targets) => (
                CompensationDebtKind::HomeStorageRelease,
                bson::serialize_to_bson(&targets),
            ),
        };
        Ok((
            kind,
            doc! {"targets": targets.map_err(|_| WriterError::Invalid("target BSON"))?},
        ))
    }
}

// formal: no decision — Decode the optional stored resolution.
pub fn guard_resolution(row: &Document) -> Result<Option<GuardResolution>, WriterError> {
    optional_document(row, "guard_resolution")?
        .map(decode)
        .transpose()
}

// formal: no decision — Translate the original source-guard decoder refusal.
pub fn source_guard(row: &Document) -> Result<Option<&str>, WriterError> {
    observe_source_guard(row).ok_or(WriterError::Invalid("source guard key"))
}

// formal: blocked — Read the original BSON fields and apply Core Store phase rules around outbox_row_class. | state_tests::settlement_outside_the_terminal_phase_wins_over_invalid_resolution
pub fn validate_state(
    row: &Document,
    kind: CompensationDebtKind,
    origin: Option<&Origin>,
) -> Result<(), WriterError> {
    let payload = row
        .get_document("payload")
        .map_err(|_| WriterError::Invalid("stored debt payload"))?;
    let resolution = guard_resolution(row)?;
    let reservation = prepared(row)?;
    let successor = optional_document(row, "retirement_successor")?;
    let source = source_guard(row)?;
    let phase = match status(row)? {
        OutboxStatus::GuardPending => DebtPhase::GuardPending,
        OutboxStatus::Pending => DebtPhase::Pending,
        OutboxStatus::Settled => DebtPhase::Settled,
        OutboxStatus::DeadLetter => DebtPhase::DeadLetter,
    };
    let has_settlement = row.contains_key("settlement");
    if !permits_settlement(phase, has_settlement) {
        return Err(WriterError::Invalid(
            "settlement outside terminal debt phase",
        ));
    }

    let native_mint =
        kind == CREDENTIAL && origin.is_some_and(|origin| origin.mint_guard_key(payload).is_some());
    let class = match outbox_row_class(kind, native_mint) {
        OutboxRowClass::MintGuard => DebtClass::MintGuard,
        OutboxRowClass::CredentialRevoke => DebtClass::CredentialRevoke,
        OutboxRowClass::PoolClaimCleanup => DebtClass::PoolClaimCleanup,
        OutboxRowClass::Other => DebtClass::Other,
    };
    let valid = permits_resolution(DebtState {
        class,
        phase,
        resolution: resolution.as_ref(),
        sandbox_origin: origin
            .is_some_and(|origin| matches!(origin.resource, DebtResource::Sandbox(_))),
        has_source_guard: source.is_some(),
        has_reservation: reservation.is_some(),
        has_successor: successor.is_some(),
        has_settlement,
    });
    if !valid {
        return Err(WriterError::Invalid("stored debt phase and resolution"));
    }
    Ok(())
}

// formal: no decision — Borrow the original recorded operation and admitted fence.
fn retirement_link(link: &RetireLink) -> RetirementPlanLink<'_> {
    RetirementPlanLink {
        operation: &link.op_id,
        fence: link.fence,
    }
}

// formal: blocked — Decode and validate the exact persisted source and successor through retirement_guard_lineage, row_link_identity and row_mint_included. | outbox_row_state::outbox_targets_keep_sorted_identity_and_first_refusal
pub fn linked_guard_matches(
    source: &Document,
    successor: &Document,
    verify_identity: impl Fn(&Document) -> Result<(), WriterError>,
) -> Result<bool, WriterError> {
    verify_identity(source)?;
    verify_identity(successor)?;
    let (Some(from), Some(to)) = (native_origin(source)?, native_origin(successor)?) else {
        return Ok(false);
    };
    if kind(source)? != CREDENTIAL
        || kind(successor)? != CREDENTIAL
        || !retirement_guard_lineage(
            origin_identity(&from),
            origin_identity(&to),
            from.op_fence,
            to.op_fence,
            Some(true),
        )
        || !stored_source_key_matches(source_guard(successor)?, string(source, "_id")?)
    {
        return Ok(false);
    }
    validate_state(source, CREDENTIAL, Some(&from))?;
    let expected_link = retirement_link_from_origin(&to);
    let successor_key = string(successor, "_id")?;
    let linked = match guard_resolution(source)? {
        Some(GuardResolution::TransferredTo {
            retirement,
            successor_key: recorded,
        }) => row_link_identity(
            Some(&recorded),
            Some(retirement_link(&retirement)),
            successor_key,
            retirement_link(&expected_link),
        ),
        Some(GuardResolution::GuardClearedOnSuccess) => {
            optional_document(source, "retirement_successor")?.is_some_and(|link| {
                let key = link.get_str("key").ok();
                let retirement = if stored_source_key_matches(key, successor_key) {
                    link.get_document("retirement")
                        .ok()
                        .and_then(|value| decode::<RetireLink>(value).ok())
                } else {
                    None
                };
                row_link_identity(
                    key,
                    retirement.as_ref().map(retirement_link),
                    successor_key,
                    retirement_link(&expected_link),
                )
            })
        }
        _ => false,
    };
    let Some(mint) = from.mint_guard_key(
        source
            .get_document("payload")
            .map_err(|_| WriterError::Invalid("guard payload"))?,
    ) else {
        return Ok(false);
    };
    let Some(prepared) = super::prepared(source)? else {
        return Ok(false);
    };
    let DebtPayload::Credentials(targets) = decode_payload(successor, CREDENTIAL, Some(&to))?
    else {
        return Ok(false);
    };
    let targets = if linked {
        targets.iter().map(mint_projection).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    Ok(row_link_admission(
        linked,
        row_mint_included(
            RetirementMintTarget {
                operation: mint,
                provider: &prepared.provider_identity,
                digest: &prepared.request_digest,
            },
            &targets,
        ),
    ))
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn settlement_outside_the_terminal_phase_wins_over_invalid_resolution() {
        let row = doc! {
            "status": "pending", "payload": {}, "settlement": {},
            "guard_resolution": { "kind": "guard_cleared_on_success" },
        };
        assert!(matches!(
            validate_state(&row, CompensationDebtKind::ChannelUnbind, None),
            Err(WriterError::Invalid(
                "settlement outside terminal debt phase"
            ))
        ));

        let mut row = row;
        row.insert("status", "settled");
        assert!(matches!(
            validate_state(&row, CompensationDebtKind::ChannelUnbind, None),
            Err(WriterError::Invalid("stored debt phase and resolution"))
        ));
        row.remove("guard_resolution");
        assert!(validate_state(&row, CompensationDebtKind::ChannelUnbind, None).is_ok());
    }
}
