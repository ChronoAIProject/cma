//! Whether people can still sign in, asked of NyxID's server-to-server
//! check. The client presents its own credentials and no person's token.
//!
//! Only a complete answer counts: one entry for every person asked about,
//! in the order asked, each naming the person it is for. Anything else, a
//! refusal by a version that does not know the question included, is no
//! answer, and is never read as "cannot sign in".
use super::{AuthMode, AuthState};
use crate::provider::provider_http;
use async_trait::async_trait;
use layer2_core::account_presence::{
    AccountPresence, AccountPresenceUnknown, MAX_PRESENCE_SUBJECTS,
};
use layer2_core::SubjectId;
use serde::Deserialize;
use std::time::Duration;
use zeroize::Zeroizing;

const CHECK_PATH: &str = "/oauth/organization-memberships";
const MAX_SUBJECT_BYTES: usize = 128;
/// A hundred answers fit several times over.
const MAX_ANSWER_BYTES: usize = 64 * 1024;
/// How long one question may take, sending and reading each.
const BUDGET: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
struct Answer {
    people: Vec<Person>,
}

#[derive(Deserialize)]
struct Person {
    subject: String,
    active: bool,
}

/// Asks NyxID about people as one OAuth client.
pub struct IdentityPresence {
    http: reqwest::Client,
    endpoint: String,
    client_id: String,
    client_secret: Zeroizing<String>,
    budget: Duration,
}

impl IdentityPresence {
    /// `origin` is where NyxID is reached from this process, without a
    /// trailing slash.
    pub fn new(http: reqwest::Client, origin: &str, client_id: &str, client_secret: &str) -> Self {
        Self {
            http,
            endpoint: format!("{origin}{CHECK_PATH}"),
            client_id: client_id.to_owned(),
            client_secret: Zeroizing::new(client_secret.to_owned()),
            budget: BUDGET,
        }
    }

    async fn ask(&self, subjects: &[SubjectId]) -> Result<Vec<bool>, &'static str> {
        let askable = |subject: &&SubjectId| {
            let id = subject.as_str();
            !id.trim().is_empty() && id.len() <= MAX_SUBJECT_BYTES
        };
        if subjects.is_empty()
            || subjects.len() > MAX_PRESENCE_SUBJECTS
            || !subjects.iter().all(|subject| askable(&subject))
        {
            return Err("unaskable");
        }
        let people: Vec<&str> = subjects.iter().map(SubjectId::as_str).collect();
        let response = self
            .http
            .post(&self.endpoint)
            .basic_auth(&self.client_id, Some(self.client_secret.as_str()))
            .timeout(self.budget)
            .json(&serde_json::json!({"checks": [], "people": people}))
            .send()
            .await
            .map_err(|_| "unreachable")?;
        if response.status() != reqwest::StatusCode::OK {
            return Err("refused");
        }
        let read = provider_http::read_json_limited::<Answer>(response, MAX_ANSWER_BYTES);
        let answer = tokio::time::timeout(self.budget, read).await;
        let answer = answer
            .map_err(|_| "unreachable")?
            .map_err(|_| "unreadable")?;
        let matched = answer.people.len() == people.len()
            && answer
                .people
                .iter()
                .zip(&people)
                .all(|(person, asked)| person.subject == *asked);
        if !matched {
            return Err("mismatched");
        }
        Ok(answer.people.iter().map(|person| person.active).collect())
    }
}

#[async_trait]
impl AccountPresence for IdentityPresence {
    async fn present(&self, subjects: &[SubjectId]) -> Result<Vec<bool>, AccountPresenceUnknown> {
        let answer = self.ask(subjects).await;
        let outcome = answer
            .as_ref()
            .map_or_else(|reason| *reason, |_| "answered");
        metrics::counter!("cma_identity_presence_requests_total", "outcome" => outcome)
            .increment(1);
        answer.map_err(|_| AccountPresenceUnknown)
    }
}

impl AuthState {
    /// The check against the identity source this process signs people in
    /// with, or nothing when there is no such source.
    pub fn account_presence(&self) -> Option<IdentityPresence> {
        let AuthMode::Provider {
            base_url,
            client_id,
            client_secret,
            ..
        } = &self.mode
        else {
            return None;
        };
        let origin = self.internal_base_url.as_deref().unwrap_or(base_url);
        let origin = origin.trim_end_matches('/');
        let http = self.http.clone();
        Some(IdentityPresence::new(
            http,
            origin,
            client_id,
            client_secret,
        ))
    }
}

#[cfg(test)]
#[path = "account_presence_tests.rs"]
mod tests;
