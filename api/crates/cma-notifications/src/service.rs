//! Commands and outcomes of the notification service.

use cma_kit_mongo::transactions::CommitResolution;
use cma_types::{AgentId, SandboxId};
use serde::{Deserialize, Serialize};

use crate::rules::{
    evaluate_preview_recount, expiry_millis, has_send_capacity, preview_audience,
    resolve_command_replay, send_capacity_scan, valid_direct_subject, valid_message_text,
    valid_send_key, AdminPresentationWrite, AdminSend, AdminTarget, Audience, AudienceCount,
    CommandIdentity, CommandOperation, CommandRecord, CommandReplay, ConfirmedPreview,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_spec.rs");

/// Deliver to one registered subject or the broadcast cohort.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminAudience {
    Direct(String),
    Broadcast,
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "AdminAudience")]
struct AudienceWire<Kind, Recipient> {
    kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    recipient: Option<Recipient>,
}

impl Serialize for AdminAudience {
    // formal: core — Serialize the kind and optional recipient in the derived wire shape. | service::AdminAudience::wire_parts
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (kind, recipient) = self.wire_parts();
        AudienceWire { kind, recipient }.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AdminAudience {
    // formal: core — Pass the decoded kind and recipient to the audience rule and report its refusal through Serde. | service::AdminAudience::from_wire_parts
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = AudienceWire::<String, String>::deserialize(deserializer)?;
        Self::from_wire_parts(wire.kind.as_str(), wire.recipient)
            .ok_or_else(|| serde::de::Error::custom("invalid notification audience"))
    }
}

/// Navigation uses known application destinations. The target still requires access.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NotificationLink {
    Sandbox(SandboxId),
    Agent(AgentId),
    PlatformSettings,
    Usage,
}

/// The wire shape uses the whole identifier text for each resource kind.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NotificationLinkWire<Id> {
    Sandbox(Id),
    Agent(Id),
    PlatformSettings,
    Usage,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "NotificationLinkWire",
    rename = "NotificationLink",
    tag = "kind",
    content = "id",
    rename_all = "snake_case"
)]
enum NotificationLinkSerde<Id> {
    Sandbox(Id),
    Agent(Id),
    PlatformSettings,
    Usage,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl NotificationLink {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_link_to_wire_result(self, result)))]
    pub fn to_wire(&self) -> NotificationLinkWire<&str> {
        match self {
            Self::Sandbox(id) => NotificationLinkWire::Sandbox(id.as_str()),
            Self::Agent(id) => NotificationLinkWire::Agent(id.as_str()),
            Self::PlatformSettings => NotificationLinkWire::PlatformSettings,
            Self::Usage => NotificationLinkWire::Usage,
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_link_from_wire_result(wire, result)))]
    pub fn from_wire(wire: NotificationLinkWire<String>) -> Self {
        match wire {
            NotificationLinkWire::Sandbox(id) => Self::Sandbox(SandboxId(id)),
            NotificationLinkWire::Agent(id) => Self::Agent(AgentId(id)),
            NotificationLinkWire::PlatformSettings => Self::PlatformSettings,
            NotificationLinkWire::Usage => Self::Usage,
        }
    }
}

impl Serialize for NotificationLink {
    // formal: core — Serialize the proved link kind and exact wire identifier. | service::NotificationLink::to_wire
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        NotificationLinkSerde::serialize(&self.to_wire(), serializer)
    }
}

impl<'de> Deserialize<'de> for NotificationLink {
    // formal: core — Decode the link wire document and preserve its exact kind and identifier. | service::NotificationLink::from_wire
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        NotificationLinkSerde::deserialize(deserializer).map(Self::from_wire)
    }
}

/// An administrator supplies plain text and an optional typed destination.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminMessage {
    pub target: AdminAudience,
    pub text: String,
    pub link: Option<NotificationLink>,
}

/// A short-lived server record that binds the administrator and observed audience.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminPreview {
    pub id: String,
    pub recipients: u64,
    /// Unix seconds. At this timestamp the preview must be refreshed.
    pub expires_at: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SendError {
    Forbidden,
    Invalid,
    Reconfirm,
    NoRecipients,
    Conflict,
    Capacity,
    Unavailable,
    Corrupt,
}

/// The admitted command and actual allocator receipt used by both database writes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminPublicationInput<'a, Link> {
    pub item_id: &'a str,
    pub position: i64,
    pub actor: &'a str,
    pub key: &'a str,
    pub audience: Audience<'a>,
    pub text: &'a str,
    pub link: Option<&'a Link>,
    pub payload: &'a str,
    pub created_at_millis: i64,
}

/// The shared notification and replay fields, with each record's own deadline.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminPublication<'a, Link> {
    pub input: AdminPublicationInput<'a, Link>,
    pub recipient: Option<&'a str>,
    pub item_expires_at_millis: i64,
    /// A missing deadline refuses the replay write after the item insert, rolling back both.
    pub command_expires_at_millis: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const DAY_MILLIS: i128 = 86_400_000;

/// Give the item and replay writes one set of data and their 30- and 37-day retention periods.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admin_publication_result(input, result)))]
pub fn plan_admin_publication<Link>(
    input: AdminPublicationInput<'_, Link>,
) -> Result<AdminPublication<'_, Link>, SendError> {
    let created = input.created_at_millis as i128;
    let item_expiry = created + 30 * DAY_MILLIS;
    if item_expiry > i64::MAX as i128 {
        return Err(SendError::Invalid);
    }
    let command_expiry = created + 37 * DAY_MILLIS;
    let command_expires_at_millis = if command_expiry <= i64::MAX as i128 {
        Some(command_expiry as i64)
    } else {
        None
    };
    Ok(AdminPublication {
        recipient: send_capacity_scan(input.audience, input.created_at_millis).recipient,
        input,
        item_expires_at_millis: item_expiry as i64,
        command_expires_at_millis,
    })
}

/// Fields observed together from the stored send command after replacement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetainedAdminSend<'a> {
    pub actor: &'a str,
    pub key: &'a str,
    pub payload: &'a str,
    pub item_id: &'a str,
    pub recipient: Option<&'a str>,
    pub recorded_at_millis: i64,
    pub expires_at_millis: i64,
}

/// Report a fresh send from the item insert receipt and the retained audit record.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures confirmed_admin_send_result(plan, inserted, observed, result)
))]
pub fn confirm_admin_send<'a, Link>(
    plan: &AdminPublication<'_, Link>,
    inserted: Option<&str>,
    observed: Option<RetainedAdminSend<'a>>,
) -> Result<&'a str, SendError> {
    let (Some(inserted), Some(row), Some(expires_at)) =
        (inserted, observed, plan.command_expires_at_millis)
    else {
        return Err(SendError::Corrupt);
    };
    let input = &plan.input;
    let recipient_matches = match (row.recipient, plan.recipient) {
        (Some(actual), Some(expected)) => actual == expected,
        (None, None) => true,
        _ => false,
    };
    if inserted != input.item_id
        || row.item_id != input.item_id
        || row.actor != input.actor
        || row.key != input.key
        || row.payload != input.payload
        || !recipient_matches
        || row.recorded_at_millis != input.created_at_millis
        || row.expires_at_millis != expires_at
    {
        return Err(SendError::Corrupt);
    }
    Ok(row.item_id)
}

/// One validated audience and its fixed preview window.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminPreviewPlan<'a> {
    pub target: &'a AdminAudience,
    pub audience: Audience<'a>,
    pub cutoff: i64,
    pub expires_at_millis: i64,
}

/// Persist the encoded count and return the same preview to the caller.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminPreviewPublication {
    pub reply: AdminPreview,
    pub stored_recipients: i64,
    pub expires_at_millis: i64,
}

/// The fields read together from the retained administrator preview.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StoredAdminPreview<'a> {
    pub id: &'a str,
    pub administrator: &'a str,
    pub target: &'a AdminAudience,
    pub cutoff: i64,
    pub recipients: i64,
    pub expires_at_millis: i64,
}

/// Validate the target and choose the exact ten-minute observation window before any read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admin_preview_plan_result(target, now, result)))]
pub fn plan_admin_preview(
    target: &AdminAudience,
    now: i64,
) -> Result<AdminPreviewPlan<'_>, SendError> {
    if !target.is_valid() {
        return Err(SendError::Invalid);
    }
    let Some(expires_at_millis) = expiry_millis(now, 600) else {
        return Err(SendError::Invalid);
    };
    Ok(AdminPreviewPlan {
        target,
        audience: target.at(now),
        cutoff: now,
        expires_at_millis,
    })
}

/// Refuse an unauthorized preview before validating its inputs.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures authorized_admin_preview_result(allowed, target, now, result)
))]
pub fn plan_authorized_admin_preview(
    allowed: bool,
    target: &AdminAudience,
    now: i64,
) -> Result<AdminPreviewPlan<'_>, SendError> {
    if !allowed {
        return Err(SendError::Forbidden);
    }
    plan_admin_preview(target, now)
}

/// Bind the persisted BSON count and expiry to the reply from the same observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admin_preview_publication_result(id, plan, recipients, result)))]
pub fn admin_preview_publication(
    id: String,
    plan: AdminPreviewPlan<'_>,
    recipients: u64,
) -> Result<AdminPreviewPublication, SendError> {
    if recipients > i64::MAX as u64 {
        return Err(SendError::Corrupt);
    }
    let millis = plan.expires_at_millis as i128;
    let floor = if millis < 0 { millis - 999 } else { millis };
    Ok(AdminPreviewPublication {
        reply: AdminPreview {
            id,
            recipients,
            expires_at: (floor / 1000) as i64,
        },
        stored_recipients: recipients as i64,
        expires_at_millis: plan.expires_at_millis,
    })
}

/// Release the preview reply only when the stored row matches the observation plan.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures confirmed_admin_preview_write_result(actor, plan, publication, observed, result)
))]
pub fn confirm_admin_preview_write(
    actor: &str,
    plan: AdminPreviewPlan<'_>,
    publication: AdminPreviewPublication,
    observed: Option<StoredAdminPreview<'_>>,
) -> Result<AdminPreview, SendError> {
    let Some(row) = observed else {
        return Err(SendError::Corrupt);
    };
    let targets_match = match (row.target, plan.target) {
        (AdminAudience::Direct(actual), AdminAudience::Direct(expected)) => {
            actual.as_str() == expected.as_str()
        }
        (AdminAudience::Broadcast, AdminAudience::Broadcast) => true,
        _ => false,
    };
    let reported_expiry = publication.reply.expires_at as i128 * 1000;
    let retained_expiry = row.expires_at_millis as i128;
    if row.administrator != actor
        || row.id != publication.reply.id.as_str()
        || !targets_match
        || row.cutoff != plan.cutoff
        || row.recipients != publication.stored_recipients
        || row.expires_at_millis != publication.expires_at_millis
        || row.expires_at_millis != plan.expires_at_millis
        || row.recipients as i128 != publication.reply.recipients as i128
        || retained_expiry < reported_expiry
        || retained_expiry >= reported_expiry + 1000
    {
        return Err(SendError::Corrupt);
    }
    Ok(publication.reply)
}

/// Return a preview only when its write is known to have committed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures committed_admin_preview_result(reply, committed, result)))]
pub fn committed_admin_preview(
    reply: AdminPreview,
    committed: bool,
) -> Result<AdminPreview, SendError> {
    if committed {
        Ok(reply)
    } else {
        Err(SendError::Unavailable)
    }
}

/// Return the first server time only after the transaction is acknowledged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures committed_presentation_result(first_at, committed, result)))]
pub fn committed_presentation(first_at: i64, committed: bool) -> Result<Option<i64>, SendError> {
    if committed {
        Ok(Some(first_at))
    } else {
        Err(SendError::Unavailable)
    }
}

/// The shared inbox sequence row can never be presented as a notification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures presentation_item_id_result(id, result)))]
pub fn presentation_item_id(id: &str) -> Option<&str> {
    if id == plan_notification_position().row_id {
        None
    } else {
        Some(id)
    }
}

/// The administrator, request key and target that identify one withdrawal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminWithdrawal<'a> {
    pub actor: &'a str,
    pub key: &'a str,
    pub item: &'a str,
    pub now_millis: i64,
}

/// Check the caller before validating the key and selecting an item row.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures admin_withdrawal_request_result(allowed, request, result)
))]
pub fn plan_admin_withdrawal(
    allowed: bool,
    request: AdminWithdrawal<'_>,
) -> Result<Option<AdminWithdrawal<'_>>, SendError> {
    if !allowed {
        return Err(SendError::Forbidden);
    }
    if !valid_send_key(request.key.as_bytes()) {
        return Err(SendError::Invalid);
    }
    match presentation_item_id(request.item) {
        Some(_) => Ok(Some(request)),
        None => Ok(None),
    }
}

/// The retained audit row as decoded from the exact withdrawal command slot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetainedWithdrawal<'a> {
    pub kind: &'a str,
    pub actor: &'a str,
    pub key: &'a str,
    pub payload: &'a str,
    pub item: &'a str,
    pub expires_at_millis: i64,
}

/// Bind a retained outcome to the request before considering replay expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures admin_withdrawal_replay_result(request, retained, result)
))]
pub fn admin_withdrawal_replay<'a>(
    request: AdminWithdrawal<'_>,
    retained: Option<RetainedWithdrawal<'a>>,
) -> Result<Option<&'a str>, SendError> {
    let Some(row) = retained else {
        return Ok(None);
    };
    if row.kind != "withdraw"
        || row.actor != request.actor
        || row.key != request.key
        || row.payload != row.item
    {
        return Err(SendError::Corrupt);
    }
    if request.now_millis >= row.expires_at_millis {
        return Ok(None);
    }
    if row.payload != request.item {
        return Err(SendError::Conflict);
    }
    Ok(Some(row.item))
}

/// The fields that decide whether a retained item needs its first withdrawal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetainedWithdrawalItem<'a> {
    pub id: &'a str,
    pub expires_at_millis: i64,
    pub withdrawn: bool,
}

/// One audit outcome and the optional first change to the item.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WithdrawalWrite<'a> {
    pub request: AdminWithdrawal<'a>,
    pub item: &'a str,
    pub mark_withdrawn: bool,
    pub replay_expires_at_millis: i64,
}

/// Publish one withdrawal outcome for a live retained item.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures admin_withdrawal_write_result(request, retained, result)
))]
pub fn plan_withdrawal_write<'a>(
    request: AdminWithdrawal<'a>,
    retained: Option<RetainedWithdrawalItem<'a>>,
) -> Result<Option<WithdrawalWrite<'a>>, SendError> {
    let Some(item) = retained else {
        return Ok(None);
    };
    if item.id != request.item {
        return Err(SendError::Corrupt);
    }
    if request.now_millis >= item.expires_at_millis {
        return Ok(None);
    }
    let deadline = request.now_millis as i128 + 37 * DAY_MILLIS;
    if deadline > i64::MAX as i128 {
        return Err(SendError::Invalid);
    }
    Ok(Some(WithdrawalWrite {
        request,
        item: item.id,
        mark_withdrawn: !item.withdrawn,
        replay_expires_at_millis: deadline as i64,
    }))
}

/// Require a post-image of the exact withdrawn item before recording its outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures confirmed_withdrawal_result(item, observed, result)
))]
pub fn confirmed_withdrawal<'a>(
    item: &str,
    observed: Option<RetainedWithdrawalItem<'a>>,
) -> Result<&'a str, SendError> {
    match observed {
        Some(row) if row.id == item && row.withdrawn => Ok(row.id),
        _ => Err(SendError::Corrupt),
    }
}

/// Return the item outcome only after MongoDB acknowledges the transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures committed_withdrawal_result(item, committed, result)
))]
pub fn committed_withdrawal<Item>(item: Item, committed: bool) -> Result<Option<Item>, SendError> {
    if committed {
        Ok(Some(item))
    } else {
        Err(SendError::Unavailable)
    }
}

/// Finish a presentation transaction using its observed body outcome.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum PresentationCompletion {
    Commit(i64),
    Abort(Result<Option<i64>, SendError>),
}

/// Commit only when the body found or recorded a first presentation time.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures presentation_completion_result(observed, result)
))]
pub fn plan_presentation_completion<DriverError>(
    observed: Result<Option<i64>, StoreFailure<DriverError>>,
) -> PresentationCompletion {
    match observed {
        Ok(Some(at)) => PresentationCompletion::Commit(at),
        Ok(None) => PresentationCompletion::Abort(Ok(None)),
        Err(error) => PresentationCompletion::Abort(Err(send_error(error))),
    }
}

/// Reuse the receipt from the exact key or claim the item before inserting.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PresentationReceipt<'a, Row> {
    Retain(Row),
    Claim(AdminPresentationWrite<'a>),
}

/// Select the next effect from the actual receipt lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures presentation_receipt_result(observed, write, result)
))]
pub fn plan_presentation_receipt<'a, Row>(
    observed: Option<Row>,
    write: AdminPresentationWrite<'a>,
) -> PresentationReceipt<'a, Row> {
    match observed {
        Some(receipt) => PresentationReceipt::Retain(receipt),
        None => PresentationReceipt::Claim(write),
    }
}

/// Require the exact acknowledged item write before inserting a first receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures presentation_claim_result(matched, result)))]
pub fn presentation_claim(matched: u64) -> Result<bool, SendError> {
    match matched {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(SendError::Corrupt),
    }
}

/// Report the stored timestamp, with corruption for absent or undecodable readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_presentation_time_result(observed, result)))]
pub fn retained_presentation_time(observed: Option<i64>) -> Result<Option<i64>, SendError> {
    match observed {
        Some(first) => Ok(Some(first)),
        None => Err(SendError::Corrupt),
    }
}

/// Admit the exact retained preview before the send re-counts its audience.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_admin_preview_result(administrator, preview_id, target, retained, now, result)))]
pub fn confirm_retained_admin_preview<'a>(
    administrator: &str,
    preview_id: &str,
    target: AdminTarget<'_>,
    retained: Option<StoredAdminPreview<'a>>,
    now: i64,
) -> Result<ConfirmedPreview<'a>, SendError> {
    let Some(row) = retained else {
        return Err(SendError::Reconfirm);
    };
    if row.id != preview_id {
        return Err(SendError::Reconfirm);
    }
    if row.recipients < 0 {
        return Err(SendError::Corrupt);
    }
    let millis = row.expires_at_millis as i128;
    let floor = if millis < 0 { millis - 999 } else { millis };
    let preview = ConfirmedPreview {
        administrator: row.administrator,
        count: AudienceCount {
            audience: row.target.at(row.cutoff),
            recipients: row.recipients as u64,
        },
        expires_at: (floor / 1000) as i64,
    };
    if preview_audience(administrator, target, preview, now).is_some() {
        Ok(preview)
    } else {
        Err(SendError::Reconfirm)
    }
}

/// The effects needed to recount an already accepted preview.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfirmedPreviewRecount<'a> {
    pub audience: Audience<'a>,
    pub fence_recipient: Option<&'a str>,
}

/// Only a direct send fences a recipient. Both audiences use the confirmed cutoff or subject.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_preview_recount_result(confirmation, result)))]
pub fn plan_confirmed_preview_recount(
    confirmation: ConfirmedPreview<'_>,
) -> ConfirmedPreviewRecount<'_> {
    let audience = confirmation.count.audience;
    ConfirmedPreviewRecount {
        audience,
        fence_recipient: match audience {
            Audience::Direct(subject) => Some(subject),
            Audience::Broadcast(_) => None,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl AdminAudience {
    /// Identify the exact kind and recipient to write.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures encode_admin_audience_result(self, result)))]
    pub fn wire_parts(&self) -> (&'static str, Option<&str>) {
        match self {
            Self::Direct(subject) => ("direct", Some(subject.as_str())),
            Self::Broadcast => ("broadcast", None),
        }
    }

    /// Decode an audience only when the tag and recipient agree.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decode_admin_audience_result(kind, recipient, result)))]
    pub fn from_wire_parts(kind: &str, recipient: Option<String>) -> Option<Self> {
        match recipient {
            Some(subject) if kind == "direct" => Some(Self::Direct(subject)),
            None if kind == "broadcast" => Some(Self::Broadcast),
            _ => None,
        }
    }

    /// Borrow the request target before a registration cutoff is chosen.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admin_target_result(self, result)))]
    pub fn target(&self) -> AdminTarget<'_> {
        match self {
            Self::Direct(recipient) => AdminTarget::Direct(recipient.as_str()),
            Self::Broadcast => AdminTarget::Broadcast,
        }
    }

    /// Bind a broadcast to the observed registration cutoff, or retain the direct recipient.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admin_audience_result(self, cutoff, result)))]
    pub fn at(&self, cutoff: i64) -> Audience<'_> {
        match self {
            Self::Direct(recipient) => Audience::Direct(recipient.as_str()),
            Self::Broadcast => Audience::Broadcast(cutoff),
        }
    }

    /// A direct audience must name a subject within the notification limit.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures valid_admin_audience_result(self, result)))]
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Direct(recipient) => valid_direct_subject(recipient.as_str()),
            Self::Broadcast => true,
        }
    }
}

/// Validate the audience, key and plain text of an administrator send.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures valid_admin_message_result(audience, key, text, result)))]
pub fn valid_admin_message(audience: &AdminAudience, key: &[u8], text: &str) -> bool {
    audience.is_valid() && valid_send_key(key) && valid_message_text(text)
}

/// Authorize the command before validating the audience, key and message.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures authorized_admin_send_result(allowed, audience, key, text, result)
))]
pub fn authorize_admin_send(
    allowed: bool,
    audience: &AdminAudience,
    key: &[u8],
    text: &str,
) -> Result<(), SendError> {
    if !allowed {
        return Err(SendError::Forbidden);
    }
    if !valid_admin_message(audience, key, text) {
        return Err(SendError::Invalid);
    }
    Ok(())
}

/// Use the confirmed audience only when the authoritative count still matches.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures confirmed_send_audience_result(confirmed, observed, result)
))]
pub fn confirmed_send_audience(
    confirmed: AudienceCount<'_>,
    observed: u64,
) -> Result<Audience<'_>, SendError> {
    match evaluate_preview_recount(confirmed, observed) {
        AdminSend::Insert { audience } => Ok(audience),
        AdminSend::Forbidden => Err(SendError::Forbidden),
        AdminSend::NoRecipients => Err(SendError::NoRecipients),
        AdminSend::Reconfirm => Err(SendError::Reconfirm),
    }
}

/// Refuse a full audience before planning publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures admitted_send_capacity_result(retained, result)
))]
pub fn admit_send_capacity(retained: u64) -> Result<(), SendError> {
    if has_send_capacity(retained) {
        Ok(())
    } else {
        Err(SendError::Capacity)
    }
}

/// Require a representable audit deadline after the item insert.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures send_audit_deadline_result(deadline, result)
))]
pub fn send_audit_deadline(deadline: Option<i64>) -> Result<i64, SendError> {
    match deadline {
        Some(at) => Ok(at),
        None => Err(SendError::Invalid),
    }
}

/// Validate the exact send slot before deciding whether a command may be replayed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admin_send_replay_result(actor, key, payload, retained, now, result)))]
pub fn admin_send_replay<'a>(
    actor: &str,
    key: &str,
    payload: &str,
    retained: Option<CommandRecord<'a>>,
    now: i64,
) -> Result<Option<&'a str>, SendError> {
    if let Some(record) = retained {
        if record.identity.actor != actor || record.identity.key != key {
            return Err(SendError::Corrupt);
        }
    }
    let identity = CommandIdentity {
        actor,
        operation: CommandOperation::Send,
        key,
    };
    match resolve_command_replay(identity, payload, retained, now) {
        CommandReplay::Original(id) => Ok(Some(id)),
        CommandReplay::Conflict => Err(SendError::Conflict),
        CommandReplay::Fresh => Ok(None),
    }
}

/// Store failure with the original driver error available for retry classification.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoreFailure<DriverError> {
    Domain(SendError),
    Driver(DriverError),
}

/// Standing returned by Account after fencing the subject in the write session.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecipientStanding {
    Clear,
    Erasing,
}

/// Admit a write only after Account confirms clear standing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_write_admission_result(standing, result)))]
pub fn notification_write_admission<DriverError>(
    standing: Result<RecipientStanding, DriverError>,
) -> Result<(), StoreFailure<DriverError>> {
    match standing {
        Ok(RecipientStanding::Clear) => Ok(()),
        Ok(RecipientStanding::Erasing) => Err(StoreFailure::Domain(SendError::Forbidden)),
        Err(error) => Err(StoreFailure::Driver(error)),
    }
}

/// The atomic allocation operation shared by all notification sends.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotificationPositionAllocation {
    pub row_id: &'static str,
    pub position_field: &'static str,
    pub increment: i64,
    pub upsert: bool,
    pub return_post_image: bool,
}

/// Increase the shared inbox sequence once and read the resulting position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_position_allocation_result(result)))]
pub fn plan_notification_position() -> NotificationPositionAllocation {
    NotificationPositionAllocation {
        row_id: "inbox_sequence",
        position_field: "position",
        increment: 1,
        upsert: true,
        return_post_image: true,
    }
}

/// Use the post-update position from the allocator. Missing or undecodable evidence is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assigned_position_result(observed, result)))]
pub fn assigned_position(observed: Option<i64>) -> Result<i64, SendError> {
    match observed {
        Some(position) => Ok(position),
        None => Err(SendError::Corrupt),
    }
}

/// Preserve a domain refusal or report that the dependency is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures store_failure_result(failure, result)))]
pub fn send_error<DriverError>(failure: StoreFailure<DriverError>) -> SendError {
    match failure {
        StoreFailure::Domain(error) => error,
        StoreFailure::Driver(_) => SendError::Unavailable,
    }
}

/// Result observed after an administrator send transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SendObservation<Item> {
    Committed(Item),
    ConfirmedRetry,
    UnknownCommit,
    FailedCommit,
    DomainRefusal(SendError),
    FailedBody,
}

/// Convert the transaction driver's actual commit verdict into the send observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures send_commit_observation_result(item, verdict, result)
))]
pub fn observe_send_commit<Item, DriverError>(
    item: Item,
    verdict: CommitResolution<DriverError>,
) -> SendObservation<Item> {
    match verdict {
        CommitResolution::Committed => SendObservation::Committed(item),
        CommitResolution::Retry(_) => SendObservation::ConfirmedRetry,
        CommitResolution::Unknown(_) => SendObservation::UnknownCommit,
        CommitResolution::Failed(_) => SendObservation::FailedCommit,
    }
}

/// An attempt either returns the observed result or admits the next attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SendContinuation<Item> {
    Complete(Item),
    Retry(usize),
    Refused(SendError),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const SEND_ATTEMPTS: usize = 5;

/// Five total attempts, with a fresh transaction only after confirmed retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures send_continuation_result(attempt, observed, result)))]
pub fn send_continuation<Item>(
    attempt: usize,
    observed: SendObservation<Item>,
) -> SendContinuation<Item> {
    match observed {
        SendObservation::Committed(id) => SendContinuation::Complete(id),
        SendObservation::ConfirmedRetry if attempt < SEND_ATTEMPTS - 1 => {
            SendContinuation::Retry(attempt + 1)
        }
        SendObservation::DomainRefusal(error) => SendContinuation::Refused(error),
        SendObservation::ConfirmedRetry
        | SendObservation::UnknownCommit
        | SendObservation::FailedCommit
        | SendObservation::FailedBody => SendContinuation::Refused(SendError::Unavailable),
    }
}
