//! Only short refusals that apply to every caller outlive the request.
use std::sync::Mutex;
use tokio::time::Instant;

use crate::person_access::{may_ask, FetchAnswer};

#[derive(Default)]
pub(in crate::auth) struct Cache(Mutex<Option<(FetchAnswer, Instant)>>);

impl Cache {
    // formal: core — Honor the provider-wide waiting period. | person_access::may_ask
    pub(in crate::auth) fn get(&self) -> Option<FetchAnswer> {
        let (answer, time) = (*self.0.lock().ok()?)?;
        (!may_ask(Some((answer, time.elapsed().as_secs())))).then_some(answer)
    }

    // formal: core — Keep only refusals that apply to all callers. | person_access::may_ask
    pub(super) fn remember(&self, answer: FetchAnswer) {
        if !may_ask(Some((answer, 0))) {
            if let Ok(mut entry) = self.0.lock() {
                *entry = Some((answer, Instant::now()));
            }
        }
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
