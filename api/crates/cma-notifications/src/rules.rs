//! Decisions shared by the notification inbox and its write paths.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NOTIFICATION_ITEMS: &str = "notifications";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NOTIFICATION_COMMANDS: &str = "notification_commands";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NOTIFICATION_USER_STATE: &str = "notification_user_state";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NOTIFICATION_RECEIPTS: &str = "notification_receipts";

/// Collection names and index fields shared by store construction and migrations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NotificationSchema {
    pub items: &'static str,
    pub commands: &'static str,
    pub expiry: (&'static str, i32),
    pub expire_after_seconds: u64,
    pub inbox: [(&'static str, i32); 3],
    pub sender: (&'static str, i32),
    pub actor: (&'static str, i32),
    pub recipient: (&'static str, i32),
}

/// Bind the collection handles and their migration index definitions to one schema.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_schema_result(result)))]
pub fn notification_schema() -> NotificationSchema {
    NotificationSchema {
        items: NOTIFICATION_ITEMS,
        commands: NOTIFICATION_COMMANDS,
        expiry: ("expires_at", 1),
        expire_after_seconds: 0,
        inbox: [
            ("audience.kind", 1),
            ("audience.value", 1),
            ("position", -1),
        ],
        sender: ("sender", 1),
        actor: ("actor", 1),
        recipient: ("recipient", 1),
    }
}

/// Collections and lookup key for recipient read state and presentation receipts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NotificationStateSchema {
    pub read_state: &'static str,
    pub receipts: &'static str,
    pub receipt_identity: [(&'static str, i32); 4],
    pub sparse_read_marks: [(&'static str, i32); 2],
    pub receipt_identity_unique: bool,
}

/// Keep the first receipt for each authenticated credential class and channel.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_state_schema_result(result)))]
pub fn notification_state_schema() -> NotificationStateSchema {
    NotificationStateSchema {
        read_state: NOTIFICATION_USER_STATE,
        receipts: NOTIFICATION_RECEIPTS,
        receipt_identity: [
            ("recipient", 1),
            ("cause", 1),
            ("channel", 1),
            ("credential_class", 1),
        ],
        receipt_identity_unique: true,
        sparse_read_marks: [("subject", 1), ("position", 1)],
    }
}

/// One recipient or directory-observed users registered through a cutoff.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Audience<'a> {
    Direct(&'a str),
    Broadcast(i64),
}

/// Use the audience from the send plan as the source for the persisted fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audience_storage_result(audience, result)))]
pub fn audience_storage_fields(audience: Audience<'_>) -> (&'static str, Audience<'_>) {
    let kind = match audience {
        Audience::Direct(_) => "direct",
        Audience::Broadcast(_) => "broadcast",
    };
    (kind, audience)
}

/// The committed directory row returned for an inbox recipient.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Registration<'a> {
    pub subject: &'a str,
    pub first_seen_at: i64,
}

/// Retained fields shared by reads and user mutations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Visibility<'a> {
    pub audience: Audience<'a>,
    pub withdrawn: bool,
    pub expires_at: i64,
}

/// Direct delivery follows the subject. Broadcasts require its directory row.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures audience_includes_result(audience, subject, registration, result)
))]
pub fn audience_includes(
    audience: Audience<'_>,
    subject: &str,
    registration: Option<Registration<'_>>,
) -> bool {
    match audience {
        Audience::Direct(recipient) => recipient == subject,
        Audience::Broadcast(cutoff) => match registration {
            Some(row) => row.subject == subject && row.first_seen_at <= cutoff,
            None => false,
        },
    }
}

/// Expiry and withdrawal apply before a notification can be read or changed.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures visible_result(item, subject, registration, now, result)
))]
pub fn visible(
    item: Visibility<'_>,
    subject: &str,
    registration: Option<Registration<'_>>,
    now: i64,
) -> bool {
    !item.withdrawn
        && now < item.expires_at
        && audience_includes(item.audience, subject, registration)
}

/// An inbox position is unread until either kind of read mark covers it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures unread_result(position, read_through, marked, result)
))]
pub fn is_unread(position: u64, read_through: u64, marked: bool) -> bool {
    position > read_through && !marked
}

/// The subject and committed position from the inbox snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InboxWatermark<'a> {
    pub subject: &'a str,
    pub position: u64,
}

/// Apply a read-all watermark issued for this subject and committed inbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures advance_read_through_result(subject, read_through, requested, committed, result)
))]
pub fn advance_read_through(
    subject: &str,
    read_through: u64,
    requested: InboxWatermark<'_>,
    committed: u64,
) -> Option<u64> {
    if requested.subject != subject || requested.position > committed {
        None
    } else if requested.position > read_through {
        Some(requested.position)
    } else {
        Some(read_through)
    }
}

/// The credential class established by request authentication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CredentialClass {
    PersonBrowser,
    Key,
}

/// First server times for the same recipient, cause, and in-app channel.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PresentationTimes {
    pub browser: Option<i64>,
    pub key: Option<i64>,
}

/// The only receipt that a presentation request may change.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Presentation {
    Missing,
    Retain(i64),
    Record { class: CredentialClass, at: i64 },
}

/// A visible item can establish the first presentation of its own verified class.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures presentation_result(item, subject, registration, now, class, times, result)
))]
pub fn plan_presentation(
    item: Visibility<'_>,
    subject: &str,
    registration: Option<Registration<'_>>,
    now: i64,
    class: CredentialClass,
    times: PresentationTimes,
) -> Presentation {
    if !visible(item, subject, registration, now) {
        return Presentation::Missing;
    }
    let first = match class {
        CredentialClass::PersonBrowser => times.browser,
        CredentialClass::Key => times.key,
    };
    match first {
        Some(at) => Presentation::Retain(at),
        None => Presentation::Record { class, at: now },
    }
}

/// Decode an item audience from the fields retained by the owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_item_audience_result(kind, subject, cutoff, result)
))]
pub fn retained_item_audience<'a>(
    kind: &str,
    subject: Option<&'a str>,
    cutoff: Option<i64>,
) -> Option<Audience<'a>> {
    match (subject, cutoff) {
        (Some(subject), None) if kind == "direct" => Some(Audience::Direct(subject)),
        (None, Some(cutoff)) if kind == "broadcast" => Some(Audience::Broadcast(cutoff)),
        _ => None,
    }
}

/// Request a directory observation only for a broadcast that is still live.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures presentation_registration_result(item, subject, now_millis, result)
))]
pub fn presentation_registration<'a, Subject>(
    item: Visibility<'_>,
    subject: &'a Subject,
    now_millis: i64,
) -> Option<&'a Subject> {
    match item.audience {
        Audience::Broadcast(_) if !item.withdrawn && now_millis < item.expires_at => Some(subject),
        _ => None,
    }
}

/// The exact key and server times for an administrator item's presentation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub struct AdminPresentationWrite<'a> {
    pub recipient: &'a str,
    pub cause: &'a str,
    pub channel: &'static str,
    pub credential_class: &'static str,
    pub fence_field: &'static str,
    pub fence_withdrawn: bool,
    pub receipt_upsert: bool,
    pub receipt_return_after: bool,
    pub first_at_millis: i64,
    pub expires_at_millis: i64,
}

/// Admit a receipt only for the requested, visible item and its authenticated recipient.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures admin_presentation_write_result(item, item_id, requested_id, subject, registration, now_millis, class, result)
))]
pub fn plan_admin_presentation_write<'a>(
    item: Visibility<'_>,
    item_id: &'a str,
    requested_id: &str,
    subject: &'a str,
    registration: Option<Registration<'_>>,
    now_millis: i64,
    class: CredentialClass,
) -> Option<AdminPresentationWrite<'a>> {
    if requested_id != item_id || !visible(item, subject, registration, now_millis) {
        return None;
    }
    Some(AdminPresentationWrite {
        recipient: subject,
        cause: item_id,
        channel: "in_app",
        credential_class: match class {
            CredentialClass::PersonBrowser => "person_browser",
            CredentialClass::Key => "key",
        },
        fence_field: "presentation_fence",
        fence_withdrawn: false,
        receipt_upsert: true,
        receipt_return_after: true,
        first_at_millis: now_millis,
        expires_at_millis: item.expires_at,
    })
}

/// A count for an audience read through a particular registration cutoff.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudienceCount<'a> {
    pub audience: Audience<'a>,
    pub recipients: u64,
}

/// A retained preview from the administrator who confirmed it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfirmedPreview<'a> {
    pub administrator: &'a str,
    pub count: AudienceCount<'a>,
    pub expires_at: i64,
}

/// The delivery target in the administrator's request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminTarget<'a> {
    Direct(&'a str),
    Broadcast,
}

/// Read a count only for a current preview belonging to this administrator and target.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures preview_audience_result(administrator, target, preview, now, result)
))]
pub fn preview_audience<'a>(
    administrator: &str,
    target: AdminTarget<'_>,
    preview: ConfirmedPreview<'a>,
    now: i64,
) -> Option<Audience<'a>> {
    if administrator != preview.administrator || now >= preview.expires_at {
        return None;
    }
    match (target, preview.count.audience) {
        (AdminTarget::Direct(recipient), Audience::Direct(confirmed)) if recipient == confirmed => {
            Some(preview.count.audience)
        }
        (AdminTarget::Broadcast, Audience::Broadcast(_)) => Some(preview.count.audience),
        _ => None,
    }
}

/// Maximum number of live notifications in a single direct or broadcast population.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ITEMS_PER_AUDIENCE: u64 = 100;

/// The MongoDB count used to admit an item and the recipient stored with its command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SendCapacityScan<'a> {
    pub kind: &'static str,
    pub recipient: Option<&'a str>,
    pub expires_after_millis: i64,
    pub withdrawn: bool,
    pub limit: u64,
}

/// Count live items for the exact direct subject or the shared broadcast population.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures send_capacity_scan_result(audience, now_millis, result)
))]
pub fn send_capacity_scan(audience: Audience<'_>, now_millis: i64) -> SendCapacityScan<'_> {
    let (kind, audience) = audience_storage_fields(audience);
    let recipient = match audience {
        Audience::Direct(subject) => Some(subject),
        Audience::Broadcast(_) => None,
    };
    SendCapacityScan {
        kind,
        recipient,
        expires_after_millis: now_millis,
        withdrawn: false,
        limit: MAX_ITEMS_PER_AUDIENCE,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures send_capacity_result(retained, result)))]
pub fn has_send_capacity(retained: u64) -> bool {
    retained < MAX_ITEMS_PER_AUDIENCE
}

/// A direct recipient is an opaque nonempty subject of at most 255 UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_subject_result(subject, result)))]
#[allow(clippy::needless_as_bytes)]
pub fn valid_direct_subject(subject: &str) -> bool {
    let length = subject.as_bytes().len();
    length > 0 && length <= 255
}

/// Command keys are nonempty visible ASCII and at most 128 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures send_key_result(key@, result)))]
pub fn valid_send_key(key: &[u8]) -> bool {
    if key.is_empty() || key.len() > 128 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= key.len() <= 128, index <= key.len(), visible_key_prefix(key@, index as int),
        decreases key.len() - index
    ))]
    while index < key.len() {
        let byte = key[index];
        if byte < 33 || byte > 126 {
            return false;
        }
        index += 1;
    }
    true
}

/// Plain administrator text contains content, excludes NUL and fits in 2048 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures message_text_result(text, result)))]
#[allow(clippy::needless_as_bytes)]
pub fn valid_message_text(text: &str) -> bool {
    if text.as_bytes().len() > 2048 {
        return false;
    }
    let mut content = false;
    let mut nul = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
        invariant message_scan(text@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), content, nul),
        ensures content == message_nonblank(text@, text@.len() as int),
            nul == message_has_nul(text@, text@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for scalar in text.chars() {
        content |= !scalar.is_whitespace();
        nul |= scalar == '\0';
    }
    content && !nul
}

/// Convert an absolute expiry from seconds to BSON milliseconds without overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expiry_millis_result(now, lifetime, result)))]
pub fn expiry_millis(now: i64, lifetime: i64) -> Option<i64> {
    let millis = (now as i128 + lifetime as i128) * 1000;
    if millis < i64::MIN as i128 || millis > i64::MAX as i128 {
        None
    } else {
        Some(millis as i64)
    }
}

/// The independently replayable administrator operations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandOperation {
    Send,
    Withdraw,
}

/// Caller, operation, and idempotency key jointly identify one command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommandIdentity<'a> {
    pub actor: &'a str,
    pub operation: CommandOperation,
    pub key: &'a str,
}

/// Retained command evidence. The payload is the canonical encoding of the
/// requested content and destination before applying observations such as a count.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommandRecord<'a> {
    pub identity: CommandIdentity<'a>,
    pub payload: &'a str,
    pub item_id: &'a str,
    pub expires_at: i64,
}

/// Reserve exactly one preview slot for each administrator.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preview_key_fields_result(actor, result)))]
pub fn preview_key_fields(actor: &str) -> (&'static str, &str) {
    ("preview", actor)
}

/// Locate an administrator's send command by its request key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures send_key_fields_result(actor, key, result)))]
pub fn send_key_fields<'a>(actor: &'a str, key: &'a str) -> (&'static str, &'a str, &'a str) {
    ("send", actor, key)
}

/// Keep withdrawal and send requests in separate command slots.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures withdraw_key_fields_result(actor, key, result)))]
pub fn withdraw_key_fields<'a>(actor: &'a str, key: &'a str) -> (&'static str, &'a str, &'a str) {
    ("withdraw", actor, key)
}

/// Carry the stored command fields into replay and floor the BSON expiry to seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_send_result(actor, key, payload, item_id, expires_at_millis, result)
))]
pub fn retained_send<'a>(
    actor: &'a str,
    key: &'a str,
    payload: &'a str,
    item_id: &'a str,
    expires_at_millis: i64,
) -> CommandRecord<'a> {
    let millis = expires_at_millis as i128;
    let adjusted = if millis < 0 { millis - 999 } else { millis };
    CommandRecord {
        identity: CommandIdentity {
            actor,
            operation: CommandOperation::Send,
            key,
        },
        payload,
        item_id,
        expires_at: (adjusted / 1000) as i64,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandReplay<'a> {
    Fresh,
    Original(&'a str),
    Conflict,
}

/// Resolve the command after authentication, before re-reading the audience.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures command_replay_result(identity, payload, retained, now, result)
))]
pub fn resolve_command_replay<'a>(
    identity: CommandIdentity<'_>,
    payload: &str,
    retained: Option<CommandRecord<'a>>,
    now: i64,
) -> CommandReplay<'a> {
    let Some(record) = retained else {
        return CommandReplay::Fresh;
    };
    let same_operation = matches!(
        (identity.operation, record.identity.operation),
        (CommandOperation::Send, CommandOperation::Send)
            | (CommandOperation::Withdraw, CommandOperation::Withdraw)
    );
    if now >= record.expires_at
        || identity.actor != record.identity.actor
        || identity.key != record.identity.key
        || !same_operation
    {
        return CommandReplay::Fresh;
    }
    if payload != record.payload {
        return CommandReplay::Conflict;
    }
    CommandReplay::Original(record.item_id)
}

/// A fresh administrator send outcome. A successful plan creates one item.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminSend<'a> {
    Forbidden,
    Reconfirm,
    NoRecipients,
    Insert { audience: Audience<'a> },
}

/// For a fresh command, require a live preview for this administrator and count.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures admin_send_result(authorized, administrator, target, observed, preview, now, result)
))]
pub fn plan_admin_send<'a>(
    authorized: bool,
    administrator: &str,
    target: AdminTarget<'_>,
    observed: AudienceCount<'a>,
    preview: Option<ConfirmedPreview<'_>>,
    now: i64,
) -> AdminSend<'a> {
    if !authorized {
        return AdminSend::Forbidden;
    }
    let Some(preview) = preview else {
        return AdminSend::Reconfirm;
    };
    let requested = match (target, observed.audience) {
        (AdminTarget::Direct(recipient), Audience::Direct(counted)) => recipient == counted,
        (AdminTarget::Broadcast, Audience::Broadcast(_)) => true,
        _ => false,
    };
    let same_audience = match (observed.audience, preview.count.audience) {
        (Audience::Direct(subject), Audience::Direct(confirmed)) => subject == confirmed,
        (Audience::Broadcast(cutoff), Audience::Broadcast(confirmed)) => cutoff == confirmed,
        _ => false,
    };
    if !requested
        || !same_audience
        || now >= preview.expires_at
        || administrator != preview.administrator
    {
        return AdminSend::Reconfirm;
    }
    let confirmed = AudienceCount {
        audience: observed.audience,
        recipients: preview.count.recipients,
    };
    evaluate_preview_recount(confirmed, observed.recipients)
}

/// Apply the current observed count to the exact audience of the accepted preview.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preview_recount_result(confirmed, observed, result)))]
pub fn evaluate_preview_recount(confirmed: AudienceCount<'_>, observed: u64) -> AdminSend<'_> {
    if observed != confirmed.recipients {
        return AdminSend::Reconfirm;
    }
    if observed == 0 {
        return AdminSend::NoRecipients;
    }
    AdminSend::Insert {
        audience: confirmed.audience,
    }
}

/// The only committed event categories that may supply a notification.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommittedEvent<'a> {
    AgentApprovalWaiting {
        agent: &'a str,
        position: u64,
    },
    AgentAnswerWaiting {
        agent: &'a str,
        position: u64,
    },
    AgentTurnFinished {
        agent: &'a str,
        position: u64,
        owner_away: bool,
    },
    AgentTurnFailed {
        agent: &'a str,
        position: u64,
        owner_away: bool,
    },
    SandboxFailed {
        sandbox: &'a str,
        position: u64,
    },
}

/// Typed navigation and stable cause use the same source resource and position.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EventDelivery<'a> {
    pub recipient: &'a str,
    pub event: CommittedEvent<'a>,
}

/// Project only identifier data from a committed event using its owner's recipient.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures event_delivery_result(event, owner, muted, result)
))]
pub fn project_committed_event<'a>(
    event: CommittedEvent<'a>,
    owner: &'a str,
    muted: bool,
) -> Option<EventDelivery<'a>> {
    let eligible = match event {
        CommittedEvent::AgentTurnFinished { owner_away, .. }
        | CommittedEvent::AgentTurnFailed { owner_away, .. } => owner_away,
        _ => true,
    };
    if eligible && !muted {
        Some(EventDelivery {
            recipient: owner,
            event,
        })
    } else {
        None
    }
}

/// Require the schema for either switch. When the manual switch is off,
/// an absent automatic value tells the caller it still needs to read that switch.
#[cfg_attr(verus_keep_ghost, verus_spec(required =>
    ensures notification_schema_requirement_result(manual, automatic, required)
))]
pub fn notification_schema_requirement(manual: bool, automatic: Option<bool>) -> Option<bool> {
    if manual {
        Some(true)
    } else {
        automatic
    }
}
