use layer2_core::{ActivityAction, ActivityChannel, ActivityQuery, StoreError};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    options::Hint,
};

use super::{decode_cursor, schema::PageIndexes};
use crate::store::migrations::{activity_audit_index, activity_channel_index};

const CHANNEL: &str = activity_channel_index::FIELD;

#[derive(Clone, Copy)]
pub(super) enum AccessPath {
    Planner,
    Audit,
    Global,
    Channel,
}

impl AccessPath {
    fn select(query: &ActivityQuery, indexes: &PageIndexes) -> Self {
        if query.actor.is_some() || query.action.is_some() {
            return Self::Planner;
        }
        // The Web audit stream is read-heavy and already has an ordered partial index.
        if query.channel == Some(ActivityChannel::Web)
            && query.exclude_successful_reads
            && indexes.audit
        {
            return Self::Audit;
        }
        if indexes.channel {
            match query.channel {
                // The legacy filter spans multiple channel keys, including null.
                Some(ActivityChannel::Unknown) => return Self::Planner,
                Some(_) => return Self::Channel,
                None => {}
            }
        }
        if query.exclude_successful_reads && indexes.audit {
            return Self::Audit;
        }
        if indexes.global && (query.channel.is_none() || query.exclude_successful_reads) {
            return Self::Global;
        }
        Self::Planner
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Planner => "planner",
            Self::Audit => "audit",
            Self::Global => "global",
            Self::Channel => "channel",
        }
    }

    fn hint(self) -> Option<Hint> {
        match self {
            Self::Planner => None,
            Self::Audit => Some(Hint::Name(activity_audit_index::INDEX.into())),
            Self::Global => Some(Hint::Keys(page_sort())),
            Self::Channel => Some(Hint::Name(activity_channel_index::INDEX.into())),
        }
    }
}

pub(super) fn page_sort() -> Document {
    doc! { "recorded_at": -1, "_id": -1 }
}

pub(super) struct PageQuery {
    pub(super) filter: Document,
    pub(super) hint: Option<Hint>,
    pub(super) min: Option<Document>,
    pub(super) access_path: AccessPath,
}

impl PageQuery {
    pub(super) fn build(query: &ActivityQuery, indexes: &PageIndexes) -> Result<Self, StoreError> {
        query
            .validate()
            .map_err(|error| StoreError::Malformed(error.to_string()))?;
        let access_path = AccessPath::select(query, indexes);
        let mut clauses = Vec::new();
        if let Some(actor) = &query.actor {
            clauses.push(doc! { "record.actor": actor.as_str() });
        }
        if let Some(action) = query.action {
            clauses.push(doc! { "record.action": action_bson(action)? });
        }
        if let Some(result) = query.result {
            clauses.push(doc! { "record.outcome.status": result.as_str() });
        }
        match query.channel {
            Some(ActivityChannel::Unknown) => {
                clauses.push(doc! { CHANNEL: { "$in": ["unknown", Bson::Null] } });
            }
            Some(channel) => clauses.push(doc! { CHANNEL: channel.as_str() }),
            None => {}
        }
        let (from, before) = query
            .recorded_bounds_ms()
            .map_err(|error| StoreError::Malformed(error.to_string()))?;
        let mut range = Document::new();
        if let Some(from) = from {
            range.insert("$gte", DateTime::from_millis(from));
        }
        if let Some(before) = before {
            range.insert("$lt", DateTime::from_millis(before));
        }
        let time_bounded = !range.is_empty();
        if time_bounded {
            clauses.push(doc! { "recorded_at": range });
        }
        if matches!(access_path, AccessPath::Audit) {
            clauses.push(activity_audit_index::filter());
        } else if query.exclude_successful_reads {
            let reads = [
                ActivityAction::Read,
                ActivityAction::List,
                ActivityAction::GatewayRecordRead,
            ]
            .map(action_bson)
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
            clauses.push(doc! {
                "$nor": [{
                    "record.action": { "$in": reads },
                    "record.outcome.status": "succeeded",
                }],
            });
        }

        let boundary = query.cursor.as_deref().map(decode_cursor).transpose()?;
        let min = boundary.and_then(|(recorded_at, id)| match access_path {
            AccessPath::Audit => {
                // Advance beyond the trailing action of the unique cursor row.
                Some(doc! {"recorded_at":recorded_at,"_id":id,"record.action":Bson::MaxKey})
            }
            AccessPath::Global if !time_bounded => {
                // The hinted min bound is inclusive on the global index.
                clauses.push(doc! { "$nor": [{ "recorded_at": recorded_at, "_id": id }] });
                Some(doc! { "recorded_at": recorded_at, "_id": id })
            }
            _ => {
                // The planner can intersect both cursor legs with the time window.
                clauses.push(doc! {
                    "$or": [
                        { "recorded_at": { "$lt": recorded_at } },
                        { "recorded_at": recorded_at, "_id": { "$lt": id } },
                    ]
                });
                None
            }
        });
        let filter = match clauses.len() {
            0 => Document::new(),
            1 => clauses.pop().expect("one clause exists"),
            _ => doc! { "$and": clauses },
        };
        Ok(Self {
            filter,
            hint: access_path.hint(),
            min,
            access_path,
        })
    }
}

fn action_bson(action: ActivityAction) -> Result<Bson, StoreError> {
    mongodb::bson::serialize_to_bson(&action)
        .map_err(|error| StoreError::Malformed(format!("activity action: {error}")))
}
