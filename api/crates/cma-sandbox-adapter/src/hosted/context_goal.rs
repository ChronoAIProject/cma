//! Keep context identity tied to its admitted frame instead of copying its string.

use crate::hosted_context_goal_policy::{
    context_goal_safe, context_goal_update, context_goal_update_kind, ContextGoalState,
};
use serde_json::Value;

/// A retained frame can return another charged reference to the same tree.
pub trait ContextGoalFrame: std::ops::Deref<Target = Value> + Sized {
    fn shared_context_frame(&self) -> Option<Self>;
}

enum Session<F> {
    Legacy(String),
    // The entire original tree stays charged, including unused siblings.
    Admitted(F),
}

pub struct ContextGoal<F> {
    session: Session<F>,
    safe: bool,
}

impl<F: ContextGoalFrame> ContextGoal<F> {
    // formal: blocked — Borrow the exact retained frame session and safety flag. | Serde JSON and frame dereference | Preserve the original optional session field for the exact checked identity decision. | context_goal_policy::actual_goal_owner_keeps_original_frame_and_sticky_veto
    fn state(&self) -> ContextGoalState<'_> {
        let session = match &self.session {
            Session::Legacy(id) => Some(id.as_str()),
            Session::Admitted(frame) => frame
                .get("params")
                .and_then(|params| params.get("sessionId"))
                .and_then(Value::as_str),
        };
        ContextGoalState {
            session,
            safe: self.safe,
        }
    }

    // formal: core — Project the retained frame before checking the current session. | hosted_context_goal_policy::context_goal_safe
    pub fn is_safe_for(&self, session: &str) -> bool {
        context_goal_safe(self.state(), session)
    }
}

// Borrow the fields before taking shared state so unrelated updates never wait
// for a context-goal reader or writer, including with retention disabled.
pub struct Observation<'a, F> {
    frame: &'a F,
    session: &'a str,
    absent: bool,
}

impl<'a, F: ContextGoalFrame> Observation<'a, F> {
    // formal: blocked — Read the original JSON session, update tag and goal node. | Serde JSON projection | Apply context_goal_update_kind to the actual optional tag and preserve the actual null marker. | context_goal_policy::actual_goal_owner_keeps_original_frame_and_sticky_veto
    pub fn read(frame: &'a F) -> Option<Self> {
        let params = frame.get("params")?;
        let session = params.get("sessionId")?.as_str()?;
        let update = params.get("update")?;
        if !context_goal_update_kind(update.get("sessionUpdate").and_then(Value::as_str)) {
            return None;
        }
        let goal = update.get("_meta")?.get("goal")?;
        Some(Self {
            frame,
            session,
            absent: goal.is_null(),
        })
    }

    // formal: blocked — Apply the checked session update and retain the original charged frame. | Charged frame sharing and legacy String custody | Use the exact session update rule, then preserve the provided frame's corresponding owner without copying an admitted tree. | context_goal_policy::actual_goal_owner_keeps_original_frame_and_sticky_veto
    pub fn record(self, observed: &mut Option<ContextGoal<F>>) {
        let Self {
            frame,
            session,
            absent,
        } = self;
        let Some(safe) =
            context_goal_update(observed.as_ref().map(ContextGoal::state), session, absent)
        else {
            return;
        };
        let session = match frame.shared_context_frame() {
            Some(frame) => Session::Admitted(frame),
            None => Session::Legacy(session.to_owned()),
        };
        *observed = Some(ContextGoal { session, safe });
    }
}
