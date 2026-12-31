//! When a queued message may take the place directly after an interrupted turn.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("queued_promotion_spec.rs");

/// The version of the retained promotion record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const QUEUED_PROMOTION_VERSION: u16 = 1;

/// The retained promotion, compared with the interrupt, the new message and the queued one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueuedPromotion {
    pub version: u16,
    /// Every recorded ID names its own command or response.
    pub named: bool,
    /// The three commands and their responses are different ones.
    pub distinct: bool,
    /// All three commands have the same Agent, owner and actor.
    pub same_actor: bool,
    /// The queued message was cancelled before any work started.
    pub cancelled_unstarted: bool,
    /// The revision that the promotion was requested for.
    pub expected: u64,
    /// The revision of the queued message now.
    pub revision: u64,
    /// The revision of its last edit.
    pub edited: Option<u64>,
}

// Rule — A queued message may be promoted when its author can still edit it, as an ordinary message without startup authority or a task acceptance.
#[cfg_attr(verus_keep_ghost, verus_spec(promotable =>
    ensures promotable_input_rule(editable, ordinary, startup, accepts_task, promotable),
))]
pub fn input_is_promotable(
    editable: bool,
    ordinary: bool,
    startup: bool,
    accepts_task: bool,
) -> bool {
    editable && ordinary && !startup && !accepts_task
}

// Rule — A promotion cancels the unstarted queued message in exactly the next revision after the requested one, and that message was not edited later.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures queued_promotion_rule(promotion, valid),
))]
pub fn valid_queued_promotion(promotion: QueuedPromotion) -> bool {
    let unedited = match promotion.edited {
        Some(edited) => edited <= promotion.expected,
        None => true,
    };
    promotion.version == QUEUED_PROMOTION_VERSION
        && promotion.named
        && promotion.distinct
        && promotion.same_actor
        && promotion.cancelled_unstarted
        && promotion.expected.checked_add(1) == Some(promotion.revision)
        && unedited
}
