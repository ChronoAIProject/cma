const PREFIX: &str = "cma-cancel-observation-v1 ";
const MAX_RECORD: usize = 256;
const MAX_EVENTS: usize = 8192;

#[derive(Default)]
pub(super) struct Reader {
    line: Vec<u8>,
    discarded: bool,
    events: usize,
}

impl Reader {
    pub(super) fn observe(&mut self, bytes: &[u8]) {
        if tracing::enabled!(target: "cma::agent_output::terminal", tracing::Level::DEBUG) {
            self.read(bytes, |event| event.record());
        }
    }

    fn read(&mut self, bytes: &[u8], mut record: impl FnMut(Event<'_>)) {
        if self.events >= MAX_EVENTS {
            return;
        }
        for &byte in bytes {
            if byte == b'\n' {
                if !self.discarded {
                    if let Some(event) = parse(&self.line) {
                        self.events += 1;
                        record(event);
                    }
                }
                self.discarded = false;
                self.line.clear();
                if self.events >= MAX_EVENTS {
                    break;
                }
            } else if !self.discarded {
                if self.line.len() == MAX_RECORD {
                    self.discarded = true;
                } else {
                    self.line.push(byte);
                }
            }
        }
    }
}

struct Event<'a> {
    generation: uuid::Uuid,
    elapsed_us: u64,
    correlation: &'a str,
    cancel_session: &'a str,
    stage: &'a str,
    result: &'a str,
}

impl Event<'_> {
    fn record(self) {
        tracing::debug!(
            target: "cma::agent_output::terminal",
            parent: None,
            build = option_env!("CHRONO_BUILD_SHA").unwrap_or("development"),
            process_generation = %self.generation,
            elapsed_us = self.elapsed_us,
            boundary = "native_acp_bridge",
            correlation = self.correlation,
            cancel_session = self.cancel_session,
            stage = self.stage,
            result = self.result,
            "terminal delivery stage"
        );
    }
}

fn parse(line: &[u8]) -> Option<Event<'_>> {
    let mut fields = std::str::from_utf8(line)
        .ok()?
        .strip_prefix(PREFIX)?
        .split(' ');
    let generation = uuid::Uuid::parse_str(fields.next()?).ok()?;
    let elapsed_us = fields.next()?.parse().ok()?;
    let correlation = fields.next()?;
    let cancel_session = fields.next()?;
    let stage = fields.next()?;
    let result = fields.next()?;
    let valid = match (stage, result) {
        ("truncated", "ok") => correlation == "-" && cancel_session == "-",
        ("acp_cancel_received" | "native_interrupt_sent", "ok" | "target_unverified")
        | ("acp_notifications_drained", "ok")
        | ("native_interrupt_result", "ok" | "error" | "target_missing")
        | ("native_terminal_observed", "completed" | "interrupted" | "failed" | "other") => {
            is_digest(correlation) && is_digest(cancel_session)
        }
        _ => false,
    };
    if !valid || fields.next().is_some() {
        return None;
    }
    Some(Event {
        generation,
        elapsed_us,
        correlation,
        cancel_session,
        stage,
        result,
    })
}

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_observation_accepts_only_known_metadata() {
        let generation = "00000000-0000-4000-8000-000000000001";
        let correlation = "a".repeat(64);
        let session = "b".repeat(64);
        let line = format!(
            "{PREFIX}{generation} 17 {correlation} {session} native_terminal_observed interrupted"
        );
        let event = parse(line.as_bytes()).unwrap();
        assert_eq!(event.elapsed_us, 17);
        assert_eq!(event.correlation, correlation);
        assert_eq!(event.result, "interrupted");
        assert!(parse(line.replace("interrupted", "invalid").as_bytes()).is_none());
        assert!(parse(line.replace(&correlation, "unexpected-content").as_bytes()).is_none());
        assert!(parse(format!("{line} extra").as_bytes()).is_none());
        assert!(parse(format!("{PREFIX}{generation} 37 - - truncated ok").as_bytes()).is_some());
    }

    #[test]
    fn native_observation_retains_only_bounded_frames_across_reads() {
        let mut reader = Reader {
            events: MAX_EVENTS - 1,
            ..Reader::default()
        };
        let generation = "00000000-0000-4000-8000-000000000001";
        let valid = format!("{PREFIX}{generation} 37 - - truncated ok\n");
        let mut events = Vec::new();
        let mut collect = |event: Event<'_>| events.push(event.elapsed_us);

        reader.read(&[b'x'; MAX_RECORD + 1], &mut collect);
        reader.read(valid.as_bytes(), &mut collect);
        reader.read(&valid.as_bytes()[..10], &mut collect);
        assert_eq!(reader.events, MAX_EVENTS - 1);
        reader.read(&valid.as_bytes()[10..], &mut collect);
        reader.read(valid.as_bytes(), &mut collect);
        assert_eq!(events, [37]);
        assert!(reader.line.capacity() <= MAX_RECORD);
    }

    #[test]
    fn native_observation_uses_the_existing_debug_target() {
        let mut reader = Reader::default();
        let record = format!("{PREFIX}00000000-0000-4000-8000-000000000001 37 - - truncated ok\n");
        for (level, count) in [(tracing::Level::INFO, 0), (tracing::Level::DEBUG, 1)] {
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(level)
                .with_writer(std::io::sink)
                .finish();
            tracing::subscriber::with_default(subscriber, || reader.observe(record.as_bytes()));
            assert_eq!(reader.events, count);
        }
    }
}
