//! Select the decoded evidence that an open-completion request may publish.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("open_admission_spec.rs");

use super::open_completion_challenge::is_valid_open_completion_challenge;
use super::wire_ids::is_valid_digest;
use super::session_rules::first_exact_name;
use super::session_open_plan::{queued_session_valid, record_workspace_matches, SessionVersion};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReadOpenRefusal {
    Session,
    Binding,
    Challenge,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_read_fields_rule(session, digest, challenge, result)))]
pub fn open_read_fields<'a>(
    session: Option<&'a str>,
    digest: Option<&'a str>,
    challenge: Option<&'a str>,
) -> Result<(&'a str, &'a str, &'a str), ReadOpenRefusal> {
    let session = open_read_session(session).ok_or(ReadOpenRefusal::Session)?;
    let digest = open_read_binding(digest).ok_or(ReadOpenRefusal::Binding)?;
    let challenge = open_read_challenge(challenge).ok_or(ReadOpenRefusal::Challenge)?;
    Ok((session, digest, challenge))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_read_session_rule(observed, result)))]
pub fn open_read_session(observed: Option<&str>) -> Option<&str> {
    match observed {
        Some(session) => {
            let bytes = session.as_bytes();
            if (1..=256).contains(&bytes.len()) { Some(session) } else { None }
        },
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_read_binding_rule(observed, result)))]
pub fn open_read_binding(observed: Option<&str>) -> Option<&str> {
    match observed {
        Some(digest) if is_valid_digest(digest) => Some(digest),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_read_challenge_rule(observed, result)))]
pub fn open_read_challenge(observed: Option<&str>) -> Option<&str> {
    match observed {
        Some(challenge) if is_valid_open_completion_challenge(challenge) => Some(challenge),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingInventory<'a, T> {
    Absent,
    Array(&'a [T]),
    Malformed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_binding_inventory_rule(&observed, result)))]
pub fn open_binding_inventory<T>(observed: BindingInventory<'_, T>) -> Option<&[T]> {
    match observed {
        BindingInventory::Absent => Some(&[]),
        BindingInventory::Array(servers) if servers.len() <= 32 => Some(servers),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_binding_encoded_rule(encoded, result)))]
pub fn open_binding_encoded_size(encoded: usize) -> bool {
    encoded <= 65_536
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures match_sent_server_rule(sent, expected, result)))]
pub fn match_sent_server(sent: Option<&str>, expected: Option<&str>) -> bool {
    match (sent, expected) {
        (None, None) => true,
        (Some(sent), Some(expected)) => sent == expected,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QueuedTarget {
    pub ticket_id: u64,
    pub session_id: String,
    pub instance_id: u64,
    pub generation: u64,
    pub invalid: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_ticket_index_rule(targets@, ticket, result)))]
pub fn queued_ticket_index(targets: &[QueuedTarget], ticket: u64) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= targets.len(),
            forall |j: int| 0 <= j < index ==> (#[trigger] targets@[j]).ticket_id != ticket,
        decreases targets.len() - index
    ))]
    while index < targets.len() {
        if targets[index].ticket_id == ticket {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_server_observation_rule(name, configured@, sent@, result)))]
pub fn open_server_observation<'a, T>(
    name: Option<&str>, configured: &[&str], sent: &[(&str, &'a T)],
) -> Option<&'a T> {
    let Some(requested) = name else { return None; };
    if first_exact_name(configured, requested).is_some() {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= sent.len(),
            name == Some(requested),
            name_present_and_unconfigured(requested, configured@),
            forall |j: int| 0 <= j < index ==> (#[trigger] sent@[j]).0@ != requested@,
        decreases sent.len() - index
    ))]
    while index < sent.len() {
        if sent[index].0 == requested {
            let selected = sent[index].1;
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |offset: int| 0 <= offset < sent@.len()
                    && (#[trigger] sent@[offset]).0@ == requested@) by {
                    assert(sent@[index as int].0@ == requested@);
                };
                assert(exists |offset: int| 0 <= offset < sent@.len()
                    && (#[trigger] sent@[offset]).1 == selected
                    && sent@[offset].0@ == requested@
                    && forall |earlier: int| 0 <= earlier < offset
                        ==> (#[trigger] sent@[earlier]).0@ != requested@) by {
                    assert(sent@[index as int].1 == selected);
                };
            }
            return Some(selected);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_queue_binding_rule(session, ticket, result)))]
pub fn open_queue_binding(session: Option<&str>, ticket: Option<u64>) -> Option<(&str, u64)> {
    match (session, ticket) {
        (Some(session), Some(ticket)) => Some((session, ticket)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_workspace_config_rule(wanted, actual, &config, &result)))]
pub fn matching_open_config<T>(wanted: &str, actual: &str, config: Option<T>) -> Option<T> {
    if wanted == actual {
        config
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpenInventoryEvidence<'a, T> {
    Refuse,
    Read(&'a T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_inventory_evidence_rule(reply, result)))]
pub fn open_inventory_evidence<T>(reply: Option<&T>) -> OpenInventoryEvidence<'_, T> {
    match reply {
        Some(reply) => OpenInventoryEvidence::Read(reply),
        None => OpenInventoryEvidence::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_advance_evidence_rule(config, loaded_empty, result)))]
pub fn open_advance_evidence<T>(config: Option<&T>, loaded_empty: bool) -> Option<&T> {
    if loaded_empty { config } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TicketReservation<'a> {
    Untargeted,
    Targeted { session: &'a str, ticket: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_ticket_reservation_rule(session, next, result)))]
pub fn open_ticket_reservation(session: Option<&str>, next: u64) -> TicketReservation<'_> {
    match session {
        Some(session) => TicketReservation::Targeted { session, ticket: next },
        None => TicketReservation::Untargeted,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BoundOpenProbe<'a> {
    pub exists: bool,
    pub closing: bool,
    pub version: SessionVersion,
    pub cwd: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_bound_probe_rule(expected, cwd, &observed, result)))]
pub fn open_bound_probe(expected: SessionVersion, cwd: &str, observed: BoundOpenProbe<'_>) -> bool {
    queued_session_valid(!observed.exists, observed.closing, expected, observed.version)
        && record_workspace_matches(cwd, observed.cwd)
}

#[cfg(test)]
#[path = "open_admission_tests.rs"]
mod tests;
