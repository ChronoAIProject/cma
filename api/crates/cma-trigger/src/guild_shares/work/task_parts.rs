//! How each part of a task is worded, and how one is made to fit the room
//! it is given. Whatever is cut or left out is said to be, where it was.
use super::task::{GuildAttempt, GuildRelatedWork, GuildReplied, GuildResource, GuildTaskReply};
use super::values::{GuildValueKind, GuildWantedValue};
use std::borrow::Cow;

pub(super) const CUT: &str = "\n[The rest was left out because it was too long.]";
pub(super) const EARLIER: &str = "[Earlier ones were left out because they were too long.]\n";
/// What stands where a name on one line was cut.
const SHORTENED: &str = "…";
/// The most of a question that is shown before its answer.
pub(super) use crate::rules::GUILD_QUESTION_BYTES as QUESTION_BYTES;
/// The most pieces of related work that are shown, and the most of each
/// one's names.
pub(super) const MAX_RELATED: usize = 24;
const LABEL_BYTES: usize = 48;
const STATE_BYTES: usize = 24;
const WORK_TITLE_BYTES: usize = 160;
/// The most of each thing said of a resource. An address is never cut,
/// since a cut one leads somewhere else: one too long is left out.
const KIND_BYTES: usize = 48;
const NAME_BYTES: usize = 200;
pub(super) const ADDRESS_BYTES: usize = 2048;
const VERSION_BYTES: usize = 200;
pub(super) const NO_ADDRESS: &str = "[its address was left out because it was too long]";
const INHERITED: &str = " (from the project or from work above this task)";

/// As much of `text` as fits in `bytes`, and whether any was left out.
pub(super) fn fitted(text: &str, bytes: usize) -> (&str, bool) {
    if text.len() <= bytes {
        return (text, false);
    }
    let mut end = bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}

/// `text` in no more than `bytes`, saying so when not all of it is there.
pub(super) fn clipped(text: &str, bytes: usize) -> String {
    let text = text.trim();
    if text.len() <= bytes {
        return text.to_owned();
    }
    let (kept, _) = fitted(text, bytes.saturating_sub(CUT.len()));
    format!("{kept}{CUT}")
}

/// `text` on one line of no more than `bytes`.
fn line(text: &str, bytes: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.len() <= bytes {
        return line;
    }
    let (kept, _) = fitted(&line, bytes.saturating_sub(SHORTENED.len()));
    format!("{kept}{SHORTENED}")
}

/// `items` as the lines of a list, the blank ones passed over.
pub(super) fn lines(items: &[String]) -> Vec<String> {
    let items = items.iter().map(|item| item.trim());
    let items = items.filter(|item| !item.is_empty());
    items.map(|item| format!("- {item}")).collect()
}

/// As many of `blocks` as fit in `bytes` with `gap` between them: the
/// last of them with `latest`, and the first without. The one that
/// matters most, the last or the first, is cut short sooner than left
/// out.
pub(super) fn kept(blocks: &[String], gap: &str, bytes: usize, latest: bool) -> String {
    let mut left = bytes.saturating_sub(EARLIER.len() + CUT.len());
    let mut kept: Vec<Cow<'_, str>> = Vec::new();
    let mut cut = false;
    let ordered: Box<dyn Iterator<Item = &String>> = if latest {
        Box::new(blocks.iter().rev())
    } else {
        Box::new(blocks.iter())
    };
    for block in ordered {
        let room = left.saturating_sub(gap.len());
        if block.len() > room {
            if kept.is_empty() {
                kept.push(format!("{}{CUT}", fitted(block, room).0).into());
                cut = true;
            }
            break;
        }
        left = room - block.len();
        kept.push(block.as_str().into());
    }
    let short = kept.len() < blocks.len();
    if latest {
        kept.reverse();
        let earlier = if short { EARLIER } else { "" };
        format!("{earlier}{}", kept.join(gap))
    } else {
        // What follows a block that was cut is part of the rest it names.
        let rest = if short && !cut { CUT } else { "" };
        format!("{}{rest}", kept.join(gap))
    }
}

impl GuildTaskReply {
    pub(super) fn block(&self) -> String {
        let said = self.said.trim();
        let block = match self.replied {
            GuildReplied::Answered => {
                let asked = self.asked.as_deref().unwrap_or_default().trim();
                let (asked, cut) = fitted(asked, QUESTION_BYTES);
                let cut = if cut { CUT } else { "" };
                format!("- A question was answered.\nQuestion: {asked}{cut}\nAnswer: {said}")
            }
            GuildReplied::Accepted => format!("- A review took an earlier answer.\n{said}"),
            GuildReplied::ChangesAsked => {
                format!("- A review asked for an earlier answer to be changed.\n{said}")
            }
            GuildReplied::Noted => format!("- A note on where this task goes.\n{said}"),
        };
        block.trim_end().to_owned()
    }
}

impl GuildAttempt {
    pub(super) fn block(&self) -> String {
        let mut block = match line(&self.state, STATE_BYTES) {
            state if state.is_empty() => "- An earlier attempt.".to_owned(),
            state => format!("- An earlier attempt ({state})."),
        };
        let (outcome, note) = (self.outcome.trim(), self.note.trim());
        if !outcome.is_empty() {
            block.push('\n');
            block.push_str(outcome);
        }
        if !note.is_empty() {
            block.push_str("\nNote: ");
            block.push_str(note);
        }
        block
    }
}

impl GuildResource {
    /// The one line a resource has.
    pub(super) fn line(&self) -> String {
        let kind = line(&self.kind, KIND_BYTES);
        let name = line(&self.name, NAME_BYTES);
        let address = line(&self.address, usize::MAX);
        let address = match address.len() {
            0..=ADDRESS_BYTES => address.as_str(),
            _ => NO_ADDRESS,
        };
        let mut shown = format!("- {kind}: {name}, at {address}");
        let version = line(&self.version, VERSION_BYTES);
        if !version.is_empty() {
            shown.push_str(", version ");
            shown.push_str(&version);
        }
        if self.inherited {
            shown.push_str(INHERITED);
        }
        shown
    }
}

/// The related work in no more than `bytes`: each piece's names, and as
/// much of what each came to as an even share of the room allows. What a
/// short one does not need of its share goes to the longer ones.
pub(super) fn related(related: &[GuildRelatedWork], bytes: usize) -> String {
    let shown = &related[..related.len().min(MAX_RELATED)];
    let more = match related.len() - shown.len() {
        0 => String::new(),
        more => format!("\n\n[{more} more were left out.]"),
    };
    let heads: Vec<String> = shown
        .iter()
        .map(|work| {
            let label = line(&work.label, LABEL_BYTES);
            let state = line(&work.state, STATE_BYTES);
            let title = line(&work.title, WORK_TITLE_BYTES);
            format!("- {label} ({state}): {title}")
        })
        .collect();
    let named: usize = heads.iter().map(|head| head.len() + 3 + CUT.len()).sum();
    let mut left = bytes.saturating_sub(named + more.len());
    let mut shortest: Vec<usize> = (0..shown.len()).collect();
    shortest.sort_by_key(|at| shown[*at].outcome.trim().len());
    let mut outcomes = vec![String::new(); shown.len()];
    for (done, at) in shortest.into_iter().enumerate() {
        let share = left / (shown.len() - done);
        let (text, cut) = fitted(shown[at].outcome.trim(), share);
        left -= text.len();
        outcomes[at] = match (text.is_empty(), cut) {
            (true, false) => String::new(),
            (_, false) => format!("\n{text}"),
            (_, true) => format!("\n{text}{CUT}"),
        };
    }
    let pieces: Vec<String> = heads
        .iter()
        .zip(&outcomes)
        .map(|(head, outcome)| format!("{head}{outcome}"))
        .collect();
    format!("{}{more}", pieces.join("\n\n"))
}

impl GuildWantedValue {
    /// The one line a value has: the name it is given by, what kind of
    /// value it is, whether the workspace takes a result without it, and
    /// what the workspace says it means. None of it is cut.
    fn line(&self) -> String {
        let quoted = |text: &str| serde_json::Value::from(text).to_string();
        let kind = match &self.kind {
            GuildValueKind::Number => "a number".to_owned(),
            GuildValueKind::Text => "a text".to_owned(),
            GuildValueKind::Boolean => "true or false".to_owned(),
            GuildValueKind::Choice => {
                let choices: Vec<String> = self.choices.iter().map(|one| quoted(one)).collect();
                format!("one of [{}]", choices.join(","))
            }
            // A kind this version does not know, named as the workspace
            // names it.
            GuildValueKind::Other(word) => format!("of the kind {}", quoted(word)),
        };
        let needed = if self.required {
            "required"
        } else {
            "optional"
        };
        let mut shown = format!("- {} ({kind}, {needed})", self.name);
        let meant = line(&self.description, usize::MAX);
        if !meant.is_empty() {
            shown.push_str(": ");
            shown.push_str(&meant);
        }
        shown
    }
}

/// The values a task asks for, each on its line, in the workspace's order.
pub(super) fn wanted(wanted: &[GuildWantedValue]) -> String {
    let lines: Vec<String> = wanted.iter().map(GuildWantedValue::line).collect();
    lines.join("\n")
}
