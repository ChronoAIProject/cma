//! A saved reservation bounds every mutation send after asynchronous preparation.
use crate::rules::{
    activity_admission::effect_duration_allowed, effect_is_current, effect_protocol,
    ReservationProtocol,
};
use layer2_core::bots::{Bot, BotError, BotWork};
use std::time::{Duration, SystemTime};

pub struct EffectAdmission {
    bot_id: String,
    work: BotWork,
    deadline: SystemTime,
    monotonic_deadline: tokio::time::Instant,
}

impl EffectAdmission {
    // Proof open — Prove the refusal order for the saved work, effect and expiration, and the two deadline projections through SystemTime and Tokio Instant.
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
        let remaining = deadline.duration_since(SystemTime::now()).ok();
        if !effect_duration_allowed(remaining.map(|duration| duration.as_nanos())) {
            return Err(BotError::Conflict);
        }
        let remaining = remaining.ok_or(BotError::Conflict)?;
        Ok(Some(Self {
            bot_id: bot.bot_id.clone(),
            work: work.clone(),
            deadline,
            // A wall-clock rollback cannot extend this invocation's window.
            monotonic_deadline: tokio::time::Instant::now() + remaining,
        }))
    }

    // Proof open — Bind both comparisons to the saved Bot ID and complete BotWork record and map the SystemTime and Tokio Instant deadlines to the verified conjunction.
    pub fn check(&self, bot: &Bot) -> Result<(), BotError> {
        if !effect_is_current(
            &self.bot_id,
            &bot.bot_id,
            bot.work.as_ref() == Some(&self.work),
            SystemTime::now() < self.deadline,
            tokio::time::Instant::now() < self.monotonic_deadline,
        ) {
            return Err(BotError::Conflict);
        }
        Ok(())
    }
}
