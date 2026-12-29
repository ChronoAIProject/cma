//! A response retains the model selected at its durable turn fence.
use crate::replay_rules::{historical_model_name, historical_model_step, ModelRow, ModelStep};
use layer2_core::sandbox::{AgentLogKind, AgentOperationKind};

pub(super) fn for_turn<'a>(
    initial: Option<&str>,
    turn: u64,
    history: impl IntoIterator<Item = (u64, Option<&'a AgentLogKind>)>,
) -> Option<String> {
    let mut legacy_known = true;
    for (seq, kind) in history {
        let row = match kind {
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
        };
        match historical_model_step(initial, turn, legacy_known, row) {
            ModelStep::Continue {
                legacy_known: known,
            } => legacy_known = known,
            ModelStep::Found(model) => return Some(model.into()),
        }
    }
    None
}

pub(super) fn named_or_default(model: Option<&str>) -> String {
    historical_model_name(model).into()
}
