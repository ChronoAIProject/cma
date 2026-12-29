pub(super) use super::home_state::validate_reservation_finality;
use super::home_state::{validate_home, validate_home_reservation};
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum GuardResolution {
    GuardClearedOnSuccess,
    RollbackActivated,
    DispatchNeverReserved {
        retirement: Option<RetireLink>,
    },
    TransferredTo {
        retirement: RetireLink,
        successor_key: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RetireLink {
    pub op_id: String,
    pub fence: u64,
}

impl From<&Origin> for RetireLink {
    fn from(origin: &Origin) -> Self {
        Self {
            op_id: origin.op_id.clone(),
            fence: origin.op_fence,
        }
    }
}

fn targets<T: serde::de::DeserializeOwned>(payload: &Document) -> Result<Vec<T>, WriterError> {
    if payload.len() != 1 {
        return Err(WriterError::Invalid("debt targets"));
    }
    mongodb::bson::deserialize_from_bson(
        payload
            .get("targets")
            .cloned()
            .ok_or(WriterError::Invalid("debt targets"))?,
    )
    .map_err(|_| WriterError::Invalid("debt targets"))
}

pub(super) fn decode_payload(
    row: &Document,
    kind: CompensationDebtKind,
    origin: Option<&Origin>,
) -> Result<DebtPayload, WriterError> {
    validate_state(row, kind, origin)?;
    let payload = row
        .get_document("payload")
        .map_err(|_| WriterError::Invalid("debt payload"))?;
    if let Some(origin) = origin {
        let intent = match kind {
            CREDENTIAL if payload.contains_key("mint_op_id") => {
                let mint = origin
                    .mint_guard_key(payload)
                    .ok_or(WriterError::Invalid("guard mint identity"))?;
                let prepared = super::settlement::prepared(row)?
                    .ok_or(WriterError::Invalid("payable mint reservation"))?;
                PendingIntent::CredentialRevoke(vec![prepared.target(mint)])
            }
            CREDENTIAL => PendingIntent::CredentialRevoke(targets(payload)?),
            CompensationDebtKind::ChannelUnbind => PendingIntent::ChannelUnbind(targets(payload)?),
            CompensationDebtKind::HomeStorageRelease
                if payload.len() == 1 && payload.contains_key("reservation") =>
            {
                let reservation = payload
                    .get_document("reservation")
                    .map_err(|_| WriterError::Invalid("home reservation"))?;
                PendingIntent::HomeReservationRelease(Box::new(decode(reservation)?))
            }
            CompensationDebtKind::HomeStorageRelease if payload.contains_key("targets") => {
                PendingIntent::HomeReleaseGroup(targets(payload)?)
            }
            CompensationDebtKind::HomeStorageRelease => {
                PendingIntent::HomeStorageRelease(Box::new(decode(payload)?))
            }
            CompensationDebtKind::PoolClaimCleanup => {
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
    match kind {
        CREDENTIAL => {
            let mint_fields = ["mint_op_id", "provider_identity", "request_digest"];
            let mint = if mint_fields.iter().any(|field| payload.contains_key(field)) {
                let prepared = PreparedMintIdentity {
                    provider_identity: string(payload, "provider_identity")?.to_owned(),
                    request_digest: string(payload, "request_digest")?.to_owned(),
                };
                prepared.validate()?;
                Some(prepared.target(string(payload, "mint_op_id")?))
            } else {
                None
            };
            let key_ids = match payload.get("legacy_provider_key_ids") {
                None => Vec::new(),
                Some(Bson::Array(keys)) => keys
                    .iter()
                    .map(|key| {
                        let key = key
                            .as_str()
                            .ok_or(WriterError::Invalid("historical key id"))?;
                        nonempty(key)?;
                        Ok(key.to_owned())
                    })
                    .collect::<Result<Vec<_>, WriterError>>()?,
                _ => return Err(WriterError::Invalid("historical key ids")),
            };
            let unobserved = match payload.get("legacy_unobserved") {
                None => false,
                Some(Bson::Boolean(value)) => *value,
                _ => return Err(WriterError::Invalid("historical issuance evidence")),
            };
            if mint.is_none() && key_ids.is_empty() && !unobserved {
                return Err(WriterError::Invalid("historical credential evidence"));
            }
            Ok(DebtPayload::MigratedCredential {
                mint,
                key_ids,
                unobserved,
            })
        }
        CompensationDebtKind::HomeStorageRelease => {
            super::identity::validate_migrated_home(
                payload,
                string(row, "sandbox_id")?,
                string(row, "owner_id")?,
            )?;
            Ok(DebtPayload::MigratedHome(payload.clone()))
        }
        CompensationDebtKind::ChannelUnbind => Err(WriterError::Invalid("historical channel debt")),
        CompensationDebtKind::PoolClaimCleanup => {
            Err(WriterError::Invalid("historical pool claim cleanup debt"))
        }
    }
}

fn normalized_targets<T: Eq, K: Ord>(
    targets: Vec<T>,
    identity: impl Fn(&T) -> Result<K, WriterError>,
) -> Result<Vec<T>, WriterError> {
    let mut unique = std::collections::BTreeMap::new();
    for target in targets {
        match unique.entry(identity(&target)?) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(target);
            }
            std::collections::btree_map::Entry::Occupied(entry) if entry.get() != &target => {
                return Err(WriterError::Invalid("conflicting targets"));
            }
            std::collections::btree_map::Entry::Occupied(_) => {}
        }
    }
    if unique.is_empty() {
        return Err(WriterError::Invalid("empty payable obligation"));
    }
    Ok(unique.into_values().collect())
}

impl PendingIntent {
    /// The same target invariants govern publication, dispatch, and settlement.
    pub(super) fn validated(self, origin: &Origin) -> Result<Self, WriterError> {
        if !matches!(self, Self::ChannelUnbind(_))
            && !matches!(origin.resource, DebtResource::Sandbox(_))
        {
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
                    if target.version == 0 {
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

pub(super) fn guard_resolution(row: &Document) -> Result<Option<GuardResolution>, WriterError> {
    optional_document(row, "guard_resolution")?
        .map(decode)
        .transpose()
}

pub(super) fn source_guard(row: &Document) -> Result<Option<&str>, WriterError> {
    match row.get("source_guard") {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::String(key)) if digest(key) => Ok(Some(key)),
        _ => Err(WriterError::Invalid("source guard key")),
    }
}

pub(super) fn validate_state(
    row: &Document,
    kind: CompensationDebtKind,
    origin: Option<&Origin>,
) -> Result<(), WriterError> {
    use GuardResolution::*;
    let payload = row
        .get_document("payload")
        .map_err(|_| WriterError::Invalid("stored debt payload"))?;
    let resolution = guard_resolution(row)?;
    let reservation = super::settlement::prepared(row)?;
    let successor = optional_document(row, "retirement_successor")?;
    let source = source_guard(row)?;
    let state = status(row)?;
    let has_settlement = row.contains_key("settlement");
    if state != SETTLED && has_settlement {
        return Err(WriterError::Invalid(
            "settlement outside terminal debt phase",
        ));
    }
    let mint_guard =
        kind == CREDENTIAL && origin.is_some_and(|origin| origin.mint_guard_key(payload).is_some());
    let valid = if mint_guard {
        source.is_none()
            && match (state, resolution) {
                (GUARD, None) => successor.is_none(),
                (SETTLED, Some(GuardClearedOnSuccess)) => reservation.is_some() && !has_settlement,
                (SETTLED, Some(TransferredTo { .. })) => {
                    reservation.is_some() && successor.is_none() && !has_settlement
                }
                (SETTLED, Some(DispatchNeverReserved { .. })) => {
                    reservation.is_none() && successor.is_none() && !has_settlement
                }
                (PENDING | SETTLED | OutboxStatus::DeadLetter, Some(RollbackActivated)) => {
                    reservation.is_some() && successor.is_none()
                }
                _ => false,
            }
    } else if kind == CompensationDebtKind::PoolClaimCleanup {
        origin.is_some_and(|origin| matches!(origin.resource, DebtResource::Sandbox(_)))
            && source.is_none()
            && resolution.is_none()
            && reservation.is_none()
            && successor.is_none()
            && (state != SETTLED || has_settlement)
    } else {
        state != GUARD
            && resolution.is_none()
            && reservation.is_none()
            && successor.is_none()
            && (source.is_none()
                || (kind == CREDENTIAL
                    && origin
                        .is_some_and(|origin| matches!(origin.resource, DebtResource::Sandbox(_)))))
    };
    if !valid {
        return Err(WriterError::Invalid("stored debt phase and resolution"));
    }
    Ok(())
}

pub(super) fn linked_guard_matches(
    source: &Document,
    successor: &Document,
) -> Result<bool, WriterError> {
    use super::settlement::{native_origin, prepared, verify_stored_identity};
    use super::worker::kind;
    verify_stored_identity(source)?;
    verify_stored_identity(successor)?;
    let (Some(from), Some(to)) = (native_origin(source)?, native_origin(successor)?) else {
        return Ok(false);
    };
    if kind(source)? != CREDENTIAL
        || kind(successor)? != CREDENTIAL
        || from.resource != to.resource
        || from.owner_id != to.owner_id
        || from.sandbox_id != to.sandbox_id
        || from.op_fence >= to.op_fence
        || source_guard(successor)? != Some(string(source, "_id")?)
    {
        return Ok(false);
    }
    validate_state(source, CREDENTIAL, Some(&from))?;
    let expected_link = RetireLink::from(&to);
    let successor_key = string(successor, "_id")?;
    let linked = match guard_resolution(source)? {
        Some(GuardResolution::TransferredTo {
            retirement,
            successor_key: recorded,
        }) => retirement == expected_link && recorded == successor_key,
        Some(GuardResolution::GuardClearedOnSuccess) => {
            optional_document(source, "retirement_successor")?.is_some_and(|link| {
                link.get_str("key").ok() == Some(successor_key)
                    && link
                        .get_document("retirement")
                        .ok()
                        .and_then(|value| decode::<RetireLink>(value).ok())
                        .as_ref()
                        == Some(&expected_link)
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
    let Some(prepared) = prepared(source)? else {
        return Ok(false);
    };
    let DebtPayload::Credentials(targets) = decode_payload(successor, CREDENTIAL, Some(&to))?
    else {
        return Ok(false);
    };
    Ok(linked && targets.contains(&prepared.target(mint)))
}

impl AttemptError {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::ReauthorizationRequired => "reauthorization_required",
            Self::AuthorityMismatch => "authority_mismatch",
            Self::ProofUnavailable => "proof_unavailable",
            Self::InvalidPayload => "invalid_payload",
            Self::InvalidEnvelope => "invalid_envelope",
            Self::CounterExhausted => "counter_exhausted",
        }
    }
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
