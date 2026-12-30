//! Storage admission after decoding the existing Agent Access record values.

use super::collections;
use super::owner_authority;
use super::phase::{self, AgentAccessPhase, DecisionKind, LeaseObservation, PhaseEvidence};
use super::record_checks::{self, HeaderIdentity, HotRuntimeEvidence};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RuntimeIdentity<'a> {
    pub boot: Option<&'a str>,
    pub id: &'a str,
    pub version: &'a str,
    pub generation: Option<u64>,
    pub bound_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HotUpdate<'a> {
    pub authority: u64,
    pub runtime: RuntimeIdentity<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Notification<'a> {
    pub attempt: u32,
    pub revision: u64,
    pub turn: Option<u64>,
    pub previous: &'a [&'a str],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecordEvidence<'a> {
    pub id: &'a str,
    pub revision: u64,
    pub calculated_id: &'a str,
    pub retry_of: Option<&'a str>,
    pub header: HeaderIdentity<'a>,
    pub conversation: &'a [u8],
    pub created: &'a str,
    pub updated: &'a str,
    pub phase: AgentAccessPhase,
    pub approval_time: bool,
    pub lease: Option<LeaseObservation<'a>>,
    pub fence: Option<u64>,
    pub hot: Option<HotUpdate<'a>>,
    pub pause: bool,
    pub grant: bool,
    pub revive: bool,
    pub credential: bool,
    pub delivered_runtime: Option<RuntimeIdentity<'a>>,
    pub delivered_generation: Option<u64>,
    pub command: Option<&'a str>,
    pub notification: Option<Notification<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RequestDecision<A> {
    Undecided,
    Approved(A),
    Denied,
}

// Rule — Refuse inconsistent evidence and take the exact approved payload only from a valid approved record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_record_evidence_rule(&evidence, decision, result)))]
pub fn record_validation<A>(
    evidence: RecordEvidence<'_>,
    decision: RequestDecision<A>,
) -> Result<Option<A>, ()> {
    let decision_kind = match &decision {
        RequestDecision::Undecided => DecisionKind::None,
        RequestDecision::Approved(_) => DecisionKind::Approved,
        RequestDecision::Denied => DecisionKind::Denied,
    };
    let has_hot = evidence.hot.is_some();
    let has_runtime = evidence.delivered_runtime.is_some();
    let valid = record_checks::record_revision_is_valid(evidence.revision)
        && record_checks::stored_identity_is_valid(
            evidence.id,
            evidence.calculated_id,
            evidence.retry_of,
        )
        && record_checks::header_evidence_is_valid(
            evidence.header,
            evidence.conversation,
            (evidence.created, evidence.updated),
        )
        && phase::decision_is_valid(evidence.phase, decision_kind, evidence.approval_time)
        && phase::record_lease_is_valid(evidence.id, evidence.phase, evidence.lease)
        && phase::evidence_is_valid(
            evidence.phase,
            PhaseEvidence {
                hot_update: has_hot,
                pause: evidence.pause,
                grant: evidence.grant,
                revive: evidence.revive,
                credential: evidence.credential,
                runtime: has_runtime,
                notification: evidence.command.is_some(),
            },
        )
        && record_checks::delivered_runtime_is_valid(evidence.delivered_generation, has_runtime)
        && match evidence.notification {
            None => true,
            Some(ref intent) => {
                record_checks::notification_is_valid_for_phase(evidence.phase, has_hot)
                    && phase::notification_history_is_valid(
                        intent.attempt,
                        intent.revision,
                        intent.turn,
                        intent.previous.len(),
                    )
                    && collections::command_history_is_valid(intent.previous, evidence.command)
            }
        }
        && record_checks::runtime_custody_is_valid(
            evidence.phase,
            evidence.fence,
            evidence.pause,
            evidence.revive,
            evidence.grant,
            match evidence.hot {
                None => None,
                Some(ref hot) => Some(HotRuntimeEvidence {
                    next_authority: hot.authority,
                    provision_generation: hot.runtime.generation,
                    delivered_runtime_matches_or_absent: match evidence.delivered_runtime {
                        None => true,
                        Some(runtime) => {
                            let expected = hot.runtime;
                            let boot = match (runtime.boot, expected.boot) {
                                (None, None) => true,
                                (Some(left), Some(right)) => left == right,
                                _ => false,
                            };
                            boot && runtime.id == expected.id
                                && runtime.version == expected.version
                                && runtime.generation == expected.generation
                                && runtime.bound_at == expected.bound_at
                        }
                    },
                }),
            },
        );
    if !valid {
        return Err(());
    }
    match decision {
        RequestDecision::Approved(payload) => Ok(Some(payload)),
        RequestDecision::Undecided | RequestDecision::Denied => Ok(None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Connection<'a> {
    pub service: &'a str,
    pub id: &'a [u8],
}

// Rule — A selected connection must belong to the approved service scope and the retained binding must match.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures access_connection_scope_rule(connection, services@, sandbox, scope, binding, valid)))]
pub fn connection_scope_is_valid(
    connection: Option<Connection<'_>>,
    services: &[&str],
    sandbox: &str,
    scope: Option<u64>,
    binding: Option<(&str, u64)>,
) -> bool {
    if let Some(selected) = connection {
        let id = selected.id;
        if !collections::contains_text(services, services.len(), selected.service)
            || id.is_empty()
            || id.len() > 128
        {
            return false;
        }
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= id.len(), 1 <= id.len() <= 128,
                connection.is_some(), connection.unwrap().id@ == id@,
                forall |i: int| 0 <= i < index ==> connection_byte(#[trigger] id@[i]),
            decreases id.len() - index
        ))]
        while index < id.len() {
            let byte = id[index];
            if !(byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')) {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!connection_byte(id@[index as int]));
                    assert(!access_connection_id_rule(id@, true));
                    assert(!access_connection_id_rule(connection.unwrap().id@, true));
                    assert(!access_connection_scope_rule(connection, services@, sandbox, scope, binding, true));
                }
                return false;
            }
            index += 1;
        }
    }
    record_checks::binding_matches(sandbox, scope, connection.is_some(), binding)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Approval<'a> {
    pub key_bytes: usize,
    pub policy: u64,
    pub grant: Option<u64>,
    pub replay: bool,
    pub authority: &'a [u8],
}

// Rule — Approval retains all requested services in a strictly ascending scope and holds direct owner authority.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures access_approval_evidence_rule(&approval, proposed@, approved@, valid)))]
pub fn approval_is_valid(approval: Approval<'_>, proposed: &[&str], approved: &[&str]) -> bool {
    if approved.is_empty() || approved.len() > 32 {
        return false;
    }
    let mut service_bytes = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= approved.len(), service_bytes.len() == index,
            1 <= approved.len() <= 32,
            forall |i: int| 0 <= i < index
                ==> #[trigger] service_bytes@[i]@ == vstd::utf8::encode_utf8(approved@[i]@),
            forall |i: int| 0 <= i < index ==> #[trigger] approved_name_is_valid(approved@[i]),
        decreases approved.len() - index
    ))]
    while index < approved.len() {
        let service = approved[index];
        let name = service.as_bytes();
        if name.is_empty() || name.len() > 128 || !name.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == connection_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_'),
        ) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!approved_name_is_valid(approved@[index as int]));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(approved_name_is_valid(approved@[index as int]));
        }
        service_bytes.push(name);
        index += 1;
    }
    if !collections::approval_key_hash_is_valid(approval.key_bytes)
        || !owner_authority::owner_authority_allows(
            approval.policy,
            approval.grant,
            approval.replay,
            approval.authority,
        )
        || !collections::approved_services_cover(proposed, approved)
    {
        return false;
    }
    let sorted = collections::approved_services_are_sorted(&service_bytes);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if sorted {
            assert forall |i: int| 1 <= i < approved@.len()
                implies #[trigger] approved_in_order(approved@, i) by {
                assert(collections::in_service_order(service_bytes@, i));
            }
        } else {
            let i = choose |i: int| 1 <= i < service_bytes@.len()
                && !#[trigger] collections::in_service_order(service_bytes@, i);
            assert(!approved_in_order(approved@, i));
        }
    }
    sorted
}
