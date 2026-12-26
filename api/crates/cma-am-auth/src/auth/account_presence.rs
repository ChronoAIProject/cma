//! Whether people can still sign in, asked of NyxID's server-to-server
//! check. The client presents its own credentials and no person's token.
//!
//! Only a complete answer counts: one entry for every person asked about,
//! in the order asked, each naming the person it is for. Anything else, a
//! refusal by a version that does not know the question included, is no
//! answer, and is never read as "cannot sign in".
//!
//! NyxID names when a person was last disabled once they can sign in
//! again. That time is read as an instant, to the millisecond, whatever
//! notation it is written in. One that cannot be read makes the whole
//! answer no answer: it is neither dropped nor guessed at.
use super::{AuthMode, AuthState};
use crate::provider::provider_http;
use async_trait::async_trait;
use layer2_core::account_presence::{
    AccountAnswer, AccountPresence, AccountPresenceUnknown, MAX_PRESENCE_SUBJECTS,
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
    /// Present only for a person who is active again after being disabled.
    #[serde(default)]
    last_disabled_at: Option<serde_json::Value>,
}

impl Person {
    /// `None` when the time named cannot be read.
    fn answer(&self) -> Option<AccountAnswer> {
        if !self.active {
            // NyxID names no such time for a person who is not active.
            // Whatever is there, they cannot sign in, and that is all.
            return Some(AccountAnswer::ABSENT);
        }
        let last_disabled_ms = match &self.last_disabled_at {
            None => None,
            Some(serde_json::Value::String(stamp)) => Some(
                bson::DateTime::parse_rfc3339_str(stamp)
                    .ok()?
                    .timestamp_millis(),
            ),
            Some(_) => return None,
        };
        Some(AccountAnswer {
            present: true,
            last_disabled_ms,
        })
    }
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

    async fn ask(&self, subjects: &[SubjectId]) -> Result<Vec<AccountAnswer>, &'static str> {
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
        let answers: Option<Vec<AccountAnswer>> =
            answer.people.iter().map(Person::answer).collect();
        answers.ok_or("unreadable")
    }
}

#[async_trait]
impl AccountPresence for IdentityPresence {
    async fn present(
        &self,
        subjects: &[SubjectId],
    ) -> Result<Vec<AccountAnswer>, AccountPresenceUnknown> {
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
    /// Where this process reaches the identity source it signs people in
    /// with: the in-cluster address when one is set, the configured one
    /// otherwise. Nothing when there is no such source.
    pub fn identity_origin(&self) -> Option<&str> {
        let AuthMode::Provider { base_url, .. } = &self.mode else {
            return None;
        };
        let origin = self.internal_base_url.as_deref().unwrap_or(base_url);
        Some(origin.trim_end_matches('/'))
    }

    /// The check against the identity source this process signs people in
    /// with, or nothing when there is no such source.
    pub fn account_presence(&self) -> Option<IdentityPresence> {
        let AuthMode::Provider {
            client_id,
            client_secret,
            ..
        } = &self.mode
        else {
            return None;
        };
        let origin = self.identity_origin()?;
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
