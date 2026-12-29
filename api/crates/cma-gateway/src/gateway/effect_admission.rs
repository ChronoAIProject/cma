//! A saved reservation bounds every mutation send after asynchronous preparation.
use crate::rules::{effect_is_current, effect_protocol, ReservationProtocol};
use layer2_core::bots::{Bot, BotError, BotWork};
use std::time::{Duration, SystemTime};

pub struct EffectAdmission {
    bot_id: String,
    work: BotWork,
    deadline: SystemTime,
    monotonic_deadline: tokio::time::Instant,
}

impl EffectAdmission {
    // formal: blocked — Convert the reserved expiry to wall and monotonic deadlines and preserve the recorded work. | observed_binding::effect_reservation_requires_exact_work_and_a_live_deadline
    pub fn from_bot(bot: &Bot) -> Result<Option<Self>, BotError> {
        let work = bot.work.as_ref().ok_or(BotError::Conflict)?;
        match effect_protocol(Some(work.effect_protocol)) {
            ReservationProtocol::Legacy => return Ok(None),
            ReservationProtocol::Conflict => return Err(BotError::Conflict),
            ReservationProtocol::Bounded => {}
        }
        let effect = work.effect.as_ref().ok_or(BotError::Conflict)?;
        let seconds =
            layer2_core::seconds_from_rfc3339(&effect.deadline).ok_or(BotError::Conflict)?;
        let deadline = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        let remaining = deadline
            .duration_since(SystemTime::now())
            .map_err(|_| BotError::Conflict)?;
        if remaining.is_zero() {
            return Err(BotError::Conflict);
        }
        Ok(Some(Self {
            bot_id: bot.bot_id.clone(),
            work: work.clone(),
            deadline,
            // A wall-clock rollback cannot extend this invocation's window.
            monotonic_deadline: tokio::time::Instant::now() + remaining,
        }))
    }

    // formal: blocked — The clock and record wrapper must pass both exact custody comparisons and both clock samples. | observed_binding::effect_reservation_requires_exact_work_and_a_live_deadline
    pub fn check(&self, bot: &Bot) -> Result<(), BotError> {
        if !effect_is_current(
            bot.bot_id == self.bot_id,
            bot.work.as_ref() == Some(&self.work),
            SystemTime::now() < self.deadline,
            tokio::time::Instant::now() < self.monotonic_deadline,
        ) {
            return Err(BotError::Conflict);
        }
        Ok(())
    }
}
