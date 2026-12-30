//! What one turn left, told from the rows of its Agent's record: the rows
//! from the turn's first to the next turn's first, taken in order. It is
//! how a record that keeps no index of its turns is read, and it tells a
//! turn the same way the index does.
use super::{
    runs::GuildTokens,
    turns::{GuildTurnAnswer, GuildTurnLeft},
};
use layer2_core::sandbox::{store::breaks_answer_turn, AgentLogKind};

/// The most rows of one turn that are read, its first among them, and the
/// most they may weigh together. They are the bounds one answer is read
/// within anywhere else.
pub(super) const MAX_ROWS: u64 = 2_048;
pub(super) const MAX_BYTES: usize = 4 * 1024 * 1024;

/// The rows of one turn after its first, as far as they were taken.
pub(super) struct TurnRows {
    turn: u64,
    /// What was said last in the turn, when the Agent said it and it is
    /// not empty.
    last: Option<String>,
    /// How the turn ended: `Some(true)` by itself.
    ended: Option<bool>,
    /// Part of what the turn put out was lost on its way.
    lost: bool,
    /// Something that is no part of a turn stands in the turn.
    broken: bool,
    tokens: Option<GuildTokens>,
}

impl TurnRows {
    pub(super) const fn of(turn: u64) -> Self {
        Self {
            turn,
            last: None,
            ended: None,
            lost: false,
            broken: false,
            tokens: None,
        }
    }

    /// Takes the next row. `false` once no later row belongs to the turn.
    ///
    /// What a turn used is counted up to where the next turn begins: it
    /// can be written a little after the turn's end.
    pub(super) fn take(&mut self, row: AgentLogKind) -> bool {
        let turn = self.turn;
        let used = match &row {
            AgentLogKind::Usage {
                input_tokens,
                output_tokens,
                ..
            } => Some((*input_tokens, *output_tokens)),
            AgentLogKind::UsageUpdated {
                turn_sequence: Some(of),
                turn_input_tokens,
                turn_output_tokens,
                ..
            } if *of == turn => Some((*turn_input_tokens, *turn_output_tokens)),
            _ => None,
        };
        if let Some((input, output)) = used {
            self.tokens = Some(GuildTokens { input, output });
            return true;
        }
        match row {
            AgentLogKind::TurnStarted { .. } => {
                self.broken |= self.ended.is_none();
                return false;
            }
            _ if self.ended.is_some() => {}
            AgentLogKind::OwnerMessage { .. } => self.last = None,
            AgentLogKind::AgentMessage { content } => {
                self.last = Some(content).filter(|said| !said.trim().is_empty());
            }
            AgentLogKind::ConversationGap { .. } => self.lost = true,
            AgentLogKind::TurnCompleted { turn_sequence } if turn_sequence == turn => {
                self.ended = Some(true);
            }
            AgentLogKind::TurnFailed { turn_sequence, .. }
            | AgentLogKind::TurnInterrupted { turn_sequence }
                if turn_sequence == turn =>
            {
                self.ended = Some(false);
            }
            row if breaks_answer_turn(&row) => {
                self.broken = true;
                return false;
            }
            _ => {}
        }
        true
    }

    /// What the turn left. `cut` when not every row was taken that the
    /// turn may have: a turn whose end was not reached is then not told
    /// at all.
    pub(super) fn left(self, cut: bool) -> GuildTurnLeft {
        let answer = match (self.ended, self.last) {
            _ if self.broken => GuildTurnAnswer::Broken,
            (None, _) if cut => GuildTurnAnswer::Unread,
            (Some(true), Some(said)) if !self.lost => GuildTurnAnswer::Whole(said),
            _ => GuildTurnAnswer::Broken,
        };
        let tokens = match answer {
            GuildTurnAnswer::Unread => None,
            _ => self.tokens,
        };
        GuildTurnLeft { answer, tokens }
    }
}
