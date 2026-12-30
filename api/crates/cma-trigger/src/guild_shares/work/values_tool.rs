//! Taking the values a turn gives for its work. The turn that does the
//! work gives them while it runs, is told at once what does not fit, and
//! may put that right once. What was taken leaves with the turn's answer.
//!
//! What the workspace asks for is read from the workspace each time, so
//! that a set is held against the list as it stands, and none of the
//! workspace's text is kept here. Only values that are asked for leave,
//! and each text among them is looked through for credentials first. A
//! text the look would change does not leave changed: a program reads
//! it, and a changed value is a wrong one.
use super::{GuildRunPhase, GuildRunner};
use crate::guild_shares::work::{
    desk::GuildWantedAnswer,
    values::{
        sorted, wanted_readable, written, GuildValueKind, GuildValues, GuildWantedValue, Sorted,
        MAX_UNFIT_SETS,
    },
};
use layer2_core::guild_shares::work::{
    GuildQuestionCaller, GuildValueFault, GuildValuesError as Error, GuildValuesTaken,
    GuildValuesTool,
};
use serde_json::{Map, Value};
use std::time::Duration;

/// The text of `value` that is looked through, when it has any: a number
/// and a yes or no have none, and a choice is the workspace's own text.
fn looked_through(want: &GuildWantedValue, value: &Value) -> Option<String> {
    match (&want.kind, value) {
        (GuildValueKind::Text | GuildValueKind::Other(_), Value::String(text)) => {
            Some(text.clone())
        }
        (GuildValueKind::Other(_), Value::Array(_) | Value::Object(_)) => Some(value.to_string()),
        _ => None,
    }
}

impl GuildRunner {
    /// `None` when the values could not be looked through.
    async fn credentials(
        &self,
        wanted: &[GuildWantedValue],
        kept: &Map<String, Value>,
    ) -> Option<Vec<GuildValueFault>> {
        let mut found = Vec::new();
        for want in wanted {
            let text = kept
                .get(&want.name)
                .and_then(|value| looked_through(want, value));
            let Some(text) = text else {
                continue;
            };
            if self.screen.screened(&text).await? != text {
                found.push(GuildValueFault::Credential(want.name.clone()));
            }
        }
        Some(found)
    }
}

#[async_trait::async_trait]
impl GuildValuesTool for GuildRunner {
    async fn give_values(
        &self,
        caller: &GuildQuestionCaller,
        reference: &str,
        given: &Map<String, Value>,
    ) -> Result<GuildValuesTaken, Error> {
        let run = self.turn_run(caller, reference).await?;
        if run.question.is_some() {
            return Err(Error::Asked);
        }
        let before = run.values.clone().unwrap_or_default();
        if before.unfit >= MAX_UNFIT_SETS {
            return Err(Error::Closed);
        }
        let wanted = match self.desk.wanted(&run).await {
            GuildWantedAnswer::Listed(wanted) if wanted_readable(&wanted) => wanted,
            GuildWantedAnswer::Listed(_) | GuildWantedAnswer::Later => {
                return Err(Error::Unavailable)
            }
            GuildWantedAnswer::Over => return Err(Error::Lost),
        };
        if wanted.is_empty() {
            return Err(Error::NotWanted);
        }
        let Sorted {
            kept,
            unasked,
            mut faults,
        } = sorted(&wanted, given);
        let mut looked = true;
        if faults.is_empty() {
            match self.credentials(&wanted, &kept).await {
                Some(found) => faults = found,
                None => looked = false,
            }
        }
        // Reading the list and looking through the values can outlive a
        // turn.
        self.check_question(caller, &run).await?;
        let required = wanted.iter().any(|want| want.required);
        let fits = looked && faults.is_empty();
        let next = GuildValues {
            required,
            taken: match fits {
                true => Some(written(&kept)),
                false => before.taken.clone(),
            },
            unfit: before.unfit + u32::from(looked && !fits),
            withheld: !looked || matches!(faults.first(), Some(GuildValueFault::Credential(_))),
        };
        let Some(claimed) = self.rows.record_values(&run, &next).await? else {
            // The record is no longer this turn's, or another call of the
            // turn wrote first and this one is to be made again.
            let latest = self.rows.get(&run.share_id).await?;
            let same = latest.is_some_and(|latest| {
                latest.ask_key == run.ask_key
                    && latest.phase == GuildRunPhase::Held
                    && latest.question.is_none()
            });
            return Err(if same {
                Error::Unavailable
            } else {
                Error::Lost
            });
        };
        // The set is written. Whether the claim it took is given up now
        // or runs out by itself changes nothing of that.
        let _ = self.rows.rest(&claimed, Duration::ZERO, false).await;
        let stands = next.taken.is_some();
        if !looked {
            return Err(Error::Screen { stands });
        }
        if fits {
            return Ok(GuildValuesTaken { unasked });
        }
        Err(Error::Unfit {
            faults,
            last: next.unfit >= MAX_UNFIT_SETS,
            stands,
        })
    }
}
