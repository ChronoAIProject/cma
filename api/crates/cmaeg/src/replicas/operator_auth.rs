//! Single-use operator tickets bound to this verifier incarnation and a server challenge.
use super::Error;
use axum::{
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use cmaeg_core::seal::{open_connection, seal_connection, MasterKeyRing};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
};

const PURPOSE: &str = "cmaeg_replica_operator_v2";
pub(super) const TTL: i64 = 25;
const MAX_FORWARD_SKEW: i64 = 5;
pub(super) const MAX_CHALLENGES: usize = 4096;
const CHALLENGE_PURPOSE: &str = "cmaeg_replica_operator_challenge_v2";

pub(super) fn reject_forwarded(headers: &HeaderMap) -> Option<Response> {
    [
        "x-forwarded-for",
        "forwarded",
        "via",
        "x-real-ip",
        "x-forwarded-host",
        "x-forwarded-proto",
    ]
    .iter()
    .any(|name| headers.contains_key(*name))
    .then(|| {
        (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"code":"forwarded_operator_request_forbidden"})),
        )
            .into_response()
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ticket {
    purpose: String,
    deployment: String,
    method: String,
    path: String,
    body: String,
    incarnation: [u8; 16],
    nonce: [u8; 16],
    issued_at: i64,
    expires_at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChallengeRequest {
    purpose: String,
    deployment: String,
    method: String,
    path: String,
    issued_at: i64,
    expires_at: i64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Challenge {
    pub incarnation: [u8; 16],
    pub challenge: [u8; 16],
    pub expires_at: i64,
}

impl Challenge {
    pub fn valid_at(&self, now: i64) -> bool {
        self.incarnation != [0; 16]
            && self.challenge != [0; 16]
            && self.expires_at > now
            && self.expires_at <= now.saturating_add(TTL + MAX_FORWARD_SKEW)
    }
}

struct ChallengeEntry {
    path: String,
    expires_at: i64,
}

#[derive(Default)]
struct ChallengeTable {
    checked_at: i64,
    pending: HashMap<[u8; 16], ChallengeEntry>,
}

#[derive(Clone)]
pub(super) struct Verifier {
    keys: Arc<MasterKeyRing>,
    deployment: String,
    incarnation: [u8; 16],
    challenges: Arc<Mutex<ChallengeTable>>,
}

impl Verifier {
    pub fn new(keys: Arc<MasterKeyRing>, origin: &str) -> Self {
        Self {
            keys,
            deployment: digest(origin.as_bytes()),
            incarnation: *uuid::Uuid::new_v4().as_bytes(),
            challenges: Default::default(),
        }
    }

    pub fn issue_challenge(
        &self,
        peer: SocketAddr,
        raw: &str,
        target_path: &str,
        now: i64,
    ) -> Option<(Challenge, u8)> {
        if !private_peer(peer.ip()) || raw.len() > 4096 {
            return None;
        }
        let opened = open_connection(&self.keys, CHALLENGE_PURPOSE, raw.as_bytes()).ok()?;
        let request: ChallengeRequest = serde_json::from_slice(&opened.payload).ok()?;
        let lifetime = request.expires_at.checked_sub(request.issued_at)?;
        if request.purpose != CHALLENGE_PURPOSE
            || request.deployment != self.deployment
            || request.method != "POST"
            || request.path != target_path
            || !(1..=TTL).contains(&lifetime)
            || request.issued_at > now.saturating_add(MAX_FORWARD_SKEW)
            || request.expires_at <= now
        {
            return None;
        }
        let mut state = self.challenges.lock().ok()?;
        state.checked_at = state.checked_at.max(now);
        let checked_at = state.checked_at;
        let expires_at = request.expires_at.min(now.saturating_add(TTL));
        if expires_at <= checked_at {
            return None;
        }
        state
            .pending
            .retain(|_, entry| entry.expires_at > checked_at);
        if state.pending.len() >= MAX_CHALLENGES {
            return None;
        }
        let challenge = *uuid::Uuid::new_v4().as_bytes();
        if state.pending.contains_key(&challenge) {
            return None;
        }
        state.pending.insert(
            challenge,
            ChallengeEntry {
                path: target_path.into(),
                expires_at,
            },
        );
        Some((
            Challenge {
                incarnation: self.incarnation,
                challenge,
                expires_at,
            },
            opened.kid,
        ))
    }

    pub fn authorize(
        &self,
        peer: SocketAddr,
        raw: &str,
        path: &str,
        body: &[u8],
        now: i64,
    ) -> Option<u8> {
        if !private_peer(peer.ip()) || body.len() > 8192 || raw.len() > 4096 {
            return None;
        }
        let opened = open_connection(&self.keys, PURPOSE, raw.as_bytes()).ok()?;
        let ticket: Ticket = serde_json::from_slice(&opened.payload).ok()?;
        let lifetime = ticket.expires_at.checked_sub(ticket.issued_at)?;
        if ticket.purpose != PURPOSE
            || ticket.deployment != self.deployment
            || ticket.method != "POST"
            || ticket.path != path
            || ticket.body != digest(body)
            || ticket.incarnation != self.incarnation
            || ticket.nonce == [0; 16]
            || !(1..=TTL).contains(&lifetime)
            || ticket.issued_at > now.saturating_add(MAX_FORWARD_SKEW)
            || ticket.expires_at <= now
        {
            return None;
        }
        let mut state = self.challenges.lock().ok()?;
        state.checked_at = state.checked_at.max(now);
        let checked_at = state.checked_at;
        if ticket.expires_at <= checked_at {
            return None;
        }
        let entry = state.pending.remove(&ticket.nonce)?;
        if entry.path != path || entry.expires_at <= checked_at {
            return None;
        }
        Some(opened.kid)
    }
}

pub(crate) fn ticket(
    keys: &MasterKeyRing,
    origin: &str,
    path: &str,
    body: &[u8],
    now: i64,
    challenge: &Challenge,
) -> Result<String, Error> {
    let ticket = Ticket {
        purpose: PURPOSE.into(),
        deployment: digest(origin.as_bytes()),
        method: "POST".into(),
        path: path.into(),
        body: digest(body),
        incarnation: challenge.incarnation,
        nonce: challenge.challenge,
        issued_at: now,
        expires_at: now
            .checked_add(TTL)
            .ok_or(Error::Corrupt)?
            .min(challenge.expires_at),
    };
    let bytes = seal_connection(
        keys,
        PURPOSE,
        &serde_json::to_vec(&ticket).map_err(|_| Error::Corrupt)?,
    )
    .map_err(|_| Error::Corrupt)?;
    String::from_utf8(bytes).map_err(|_| Error::Corrupt)
}

pub(crate) fn challenge_request(
    keys: &MasterKeyRing,
    origin: &str,
    path: &str,
    now: i64,
) -> Result<String, Error> {
    let request = ChallengeRequest {
        purpose: CHALLENGE_PURPOSE.into(),
        deployment: digest(origin.as_bytes()),
        method: "POST".into(),
        path: path.into(),
        issued_at: now,
        expires_at: now.checked_add(TTL).ok_or(Error::Corrupt)?,
    };
    let bytes = seal_connection(
        keys,
        CHALLENGE_PURPOSE,
        &serde_json::to_vec(&request).map_err(|_| Error::Corrupt)?,
    )
    .map_err(|_| Error::Corrupt)?;
    String::from_utf8(bytes).map_err(|_| Error::Corrupt)
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn private_peer(peer: IpAddr) -> bool {
    match peer {
        IpAddr::V4(ip) => {
            let octets = ip.octets();
            ip.is_loopback()
                || ip.is_private()
                || (octets[0] == 100 && (64..=127).contains(&octets[1]))
        }
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or_else(
            || ip.is_loopback() || ip.is_unique_local(),
            |ip| private_peer(IpAddr::V4(ip)),
        ),
    }
}

#[cfg(test)]
#[path = "operator_auth_tests.rs"]
mod tests;
