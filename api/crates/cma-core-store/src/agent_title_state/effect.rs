use layer2_core::sandbox::{AgentTitleEffect, AgentTitleEffectState, AgentTitleStoreError};
use mongodb::bson::{doc, Bson, Document};

use super::mutation::rules::{
    title_effect_binding, title_effect_bytes, title_effect_envelope, title_effect_legacy_marker,
    TitleEffectCustody, TitleEffectEnvelope, TitleEffectFloor,
};

pub mod purge;
pub mod purge_rules;

pub const FLOOR: &str = "title_effect_floor";
pub const CUSTODY: &str = "title_effect_custody";

// formal: core — Start a title without a retained effect. | BSON document | Write the selected floor and custody. | agent_title_state::mutation::rules::title_effect_write_plan
pub fn initial_fields() -> Document {
    effect_fields(false)
}

// formal: core — Decode only the selected envelope, then require the byte limit, the domain intent check and the exact version and row binding. | BSON document and Layer 2 title effect | Pass both fields by their stored type, measure the document, decode it and pass its version and both Agent IDs. | agent_title_state::mutation::rules::title_effect_envelope
pub fn read(row: &Document) -> Result<AgentTitleEffectState, AgentTitleStoreError> {
    match title_effect_envelope(floor_field(row.get(FLOOR)), custody_field(row.get(CUSTODY))) {
        TitleEffectEnvelope::Decode(value) => {
            if title_effect_legacy_marker(
                value.len(),
                value.get_i32("version").ok(),
                value.get_bool("legacy_unresolved").ok(),
            ) {
                return Ok(AgentTitleEffectState::LegacyUnknown);
            }

            if !title_effect_bytes(
                mongodb::bson::serialize_to_vec(value)
                    .map_err(|_| AgentTitleStoreError::Corrupt)?
                    .len(),
            ) {
                return Err(AgentTitleStoreError::Corrupt);
            }
            let effect: AgentTitleEffect = mongodb::bson::deserialize_from_document(value.clone())
                .map_err(|_| AgentTitleStoreError::Corrupt)?;
            effect.intent.validate()?;
            if !title_effect_binding(
                effect.version,
                effect.intent.agent_id.as_str(),
                row.get_str("_id").ok(),
            ) {
                return Err(AgentTitleStoreError::Corrupt);
            }
            Ok(AgentTitleEffectState::Retained(Box::new(effect)))
        }
        bare => bare_state(bare),
    }
}

// formal: blocked — Name the type of the effect floor and copy its version. | BSON value | The verifier does not see the value; the test stores every BSON type in the column. | title_mutation::each_stored_type_is_read_by_its_column
fn floor_field(stored: Option<&Bson>) -> TitleEffectFloor {
    match stored {
        None => TitleEffectFloor::Missing,
        Some(Bson::Int32(version)) => TitleEffectFloor::Int32(*version),
        Some(_) => TitleEffectFloor::Other,
    }
}

// formal: blocked — Name the type of the effect custody and borrow its document. | BSON value | The verifier does not see the value; the test stores every BSON type in the column. | title_mutation::each_stored_type_is_read_by_its_column
fn custody_field(stored: Option<&Bson>) -> TitleEffectCustody<&Document> {
    match stored {
        None => TitleEffectCustody::Missing,
        Some(Bson::Null) => TitleEffectCustody::Null,
        Some(Bson::Document(value)) => TitleEffectCustody::Document(value),
        Some(_) => TitleEffectCustody::Other,
    }
}

// formal: blocked — Give the two states without retained evidence their public value and refuse every other envelope. | Layer 2 title effect | The verifier does not see the state; the test names every envelope. | title_mutation::every_effect_state_keeps_its_meaning
fn bare_state<T>(
    envelope: TitleEffectEnvelope<T>,
) -> Result<AgentTitleEffectState, AgentTitleStoreError> {
    match envelope {
        TitleEffectEnvelope::Legacy => Ok(AgentTitleEffectState::Legacy),
        TitleEffectEnvelope::Ready => Ok(AgentTitleEffectState::Ready),
        // Presence of either field is an irrevocable reader floor. Missing,
        // unknown-version and malformed counterparts never mean legacy retry.
        TitleEffectEnvelope::Decode(_) | TitleEffectEnvelope::Corrupt => {
            Err(AgentTitleStoreError::Corrupt)
        }
    }
}

// formal: core — Write a retained effect within the byte limit. | BSON encoder and Layer 2 title effect | Check the intent, encode the effect and pass its encoded length. | agent_title_state::mutation::rules::title_effect_bytes
pub fn encode(effect: &AgentTitleEffect) -> Result<Document, AgentTitleStoreError> {
    effect.intent.validate()?;
    let value =
        mongodb::bson::serialize_to_document(effect).map_err(|_| AgentTitleStoreError::Corrupt)?;
    if !title_effect_bytes(
        mongodb::bson::serialize_to_vec(&value)
            .map_err(|_| AgentTitleStoreError::Corrupt)?
            .len(),
    ) {
        return Err(AgentTitleStoreError::Corrupt);
    }
    Ok(value)
}

// formal: core — Mark a title whose old effect is unknown. | BSON document | Write the selected floor and marker. | agent_title_state::mutation::rules::title_effect_write_plan
pub fn legacy_unknown_fields() -> Document {
    effect_fields(true)
}

// formal: core — Write floor and custody of a title effect. | BSON document | Write the selected names and values. | agent_title_state::mutation::rules::title_effect_write_plan
fn effect_fields(legacy_unresolved: bool) -> Document {
    let plan = super::mutation::rules::title_effect_write_plan(legacy_unresolved);
    let custody = match plan.marker {
        None => Bson::Null,
        Some(marker) => Bson::Document(doc! {
            (marker.version_field): marker.version,
            (marker.unresolved_field): marker.unresolved,
        }),
    };
    doc! {(plan.floor_field):plan.floor,(plan.custody_field):custody}
}
