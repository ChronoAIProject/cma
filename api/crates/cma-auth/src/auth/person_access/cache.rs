//! Only the provider's named short refusals outlive the request.
use std::{collections::HashMap, sync::Mutex};

use layer2_core::SubjectId;
use tokio::time::Instant;

use crate::person_access::{may_ask, FetchAnswer};

const MAX_PEOPLE: usize = 1024;

#[derive(Default)]
pub(in crate::auth) struct Cache(Mutex<Entries>);

#[derive(Default)]
struct Entries {
    provider: Option<(FetchAnswer, Instant)>,
    consent: HashMap<SubjectId, (Instant, Option<String>)>,
}

impl Cache {
    // formal: core — Apply provider-wide and personal waiting periods separately. | person_access::may_ask
    pub(super) fn get(&self, subject: &SubjectId) -> Option<(FetchAnswer, Option<String>)> {
        let entries = self.0.lock().ok()?;
        if let Some((answer, time)) = entries.provider {
            if !may_ask(Some((answer, time.elapsed().as_secs()))) {
                return Some((answer, None));
            }
        }
        let (time, link) = entries.consent.get(subject)?;
        let answer = FetchAnswer::ConsentNeeded;
        (!may_ask(Some((answer, time.elapsed().as_secs())))).then(|| (answer, link.clone()))
    }

    // formal: core — Retain only the refusals with a waiting period and evict the oldest personal entry at capacity. | person_access::may_ask
    pub(super) fn remember(&self, subject: &SubjectId, answer: FetchAnswer, link: Option<&str>) {
        if may_ask(Some((answer, 0))) {
            return;
        }
        let Ok(mut entries) = self.0.lock() else {
            return;
        };
        let now = Instant::now();
        if answer == FetchAnswer::ConsentNeeded {
            if entries.consent.len() >= MAX_PEOPLE && !entries.consent.contains_key(subject) {
                if let Some(oldest) = entries
                    .consent
                    .iter()
                    .min_by_key(|(_, (at, _))| *at)
                    .map(|(owner, _)| owner.clone())
                {
                    entries.consent.remove(&oldest);
                }
            }
            entries
                .consent
                .insert(subject.clone(), (now, link.map(str::to_owned)));
        } else {
            entries.provider = Some((answer, now));
        }
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
