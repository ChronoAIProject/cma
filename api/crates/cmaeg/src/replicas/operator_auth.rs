//! Request-bound operator tickets for private peers. Replay state is process-local.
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
const TTL: i64 = 25;
const MAX_FORWARD_SKEW: i64 = 5;
const MAX_NONCES: usize = 4096;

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
    nonce: [u8; 16],
    issued_at: i64,
    expires_at: i64,
}

#[derive(Default)]
struct ReplayCache {
    checked_at: i64,
    nonces: HashMap<[u8; 16], i64>,
}

#[derive(Clone)]
pub(super) struct Verifier {
    keys: Arc<MasterKeyRing>,
    deployment: String,
    replay: Arc<Mutex<ReplayCache>>,
}

impl Verifier {
    pub fn new(keys: Arc<MasterKeyRing>, origin: &str) -> Self {
        Self {
            keys,
            deployment: digest(origin.as_bytes()),
            replay: Default::default(),
        }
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
            || ticket.nonce == [0; 16]
            || !(1..=TTL).contains(&lifetime)
            || ticket.issued_at > now.saturating_add(MAX_FORWARD_SKEW)
            || ticket.expires_at <= now
        {
            return None;
        }
        let mut replay = self.replay.lock().ok()?;
        replay.checked_at = replay.checked_at.max(now);
        let checked_at = replay.checked_at;
        if ticket.expires_at <= checked_at {
            return None;
        }
        replay.nonces.retain(|_, expiry| *expiry > checked_at);
        if replay.nonces.contains_key(&ticket.nonce) || replay.nonces.len() >= MAX_NONCES {
            return None;
        }
        replay.nonces.insert(ticket.nonce, ticket.expires_at);
        Some(opened.kid)
    }
}

pub(crate) fn ticket(
    keys: &MasterKeyRing,
    origin: &str,
    path: &str,
    body: &[u8],
    now: i64,
) -> Result<String, Error> {
    let ticket = Ticket {
        purpose: PURPOSE.into(),
        deployment: digest(origin.as_bytes()),
        method: "POST".into(),
        path: path.into(),
        body: digest(body),
        nonce: *uuid::Uuid::new_v4().as_bytes(),
        issued_at: now,
        expires_at: now.checked_add(TTL).ok_or(Error::Corrupt)?,
    };
    let bytes = seal_connection(
        keys,
        PURPOSE,
        &serde_json::to_vec(&ticket).map_err(|_| Error::Corrupt)?,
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
