//! A response retains the model selected at its durable turn fence.
use crate::replay_rules::{historical_model_for_turn, historical_model_name, ModelRow};
use layer2_core::sandbox::{AgentLogKind, AgentOperationKind};

// formal: core — Project Layer 2 log variants for the checked historical model lookup. | historical_models_rule
pub(super) fn for_turn<'a>(
    initial: Option<&str>,
    turn: u64,
    history: impl IntoIterator<Item = (u64, Option<&'a AgentLogKind>)>,
) -> Option<String> {
    let rows: Vec<_> = history
        .into_iter()
        .map(|(seq, kind)| match kind {
            Some(AgentLogKind::OperationDeliveryChanged {
                operation: AgentOperationKind::UpdateSettings,
                ..
            }) => ModelRow::SettingsChanged,
            Some(AgentLogKind::TurnStarted {
                turn_sequence,
                model,
                ..
            }) => ModelRow::Turn {
                sequence: seq,
                turn_sequence: *turn_sequence,
                model: model.as_deref(),
            },
            _ => ModelRow::Other,
        })
        .collect();
    historical_model_for_turn(initial, turn, &rows).map(str::to_owned)
}

// formal: core — Preserve the stored model or use the original deployment default. | replay_rules::historical_model_name
pub(super) fn named_or_default(model: Option<&str>) -> String {
    historical_model_name(model).into()
}
