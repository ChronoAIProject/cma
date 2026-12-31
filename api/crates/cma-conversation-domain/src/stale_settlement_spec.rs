verus! {

pub open spec fn settleable_delivery_rule(stage: DeliveryStage, held: Option<DeliveryStage>, allows: bool) -> bool {
    let arrived = stage is Written || stage is Observed;
    let refused = held is None || held == Some(DeliveryStage::NotWritten) || held == Some(DeliveryStage::Uncertain)
        || held == Some(DeliveryStage::RuntimeLost);
    allows <==> arrived || (stage is Fenced && !refused)
}

pub open spec fn stale_turn_rule(turn: StaleTurn, settleable: bool) -> bool {
    let named = turn.open_message && turn.same_dispatch && turn.checkpoint && turn.probe;
    settleable <==> named && !turn.blocked && turn.agent_working && turn.parent_active && turn.owned
}

pub open spec fn unwritten_seal_rule(refused: bool, stopped: bool, empty: bool, waiting: bool, unwritten: bool) -> bool {
    !unwritten <==> !refused || stopped || !empty || !waiting
}

pub open spec fn accepted_seal_rule(
    unwritten: bool, matches_turn: bool, same_output: bool, empty: bool, covers: bool, dated: bool, accepted: bool,
) -> bool {
    !accepted <==> !dated || !same_output || (!empty && !covers) || (!unwritten && !matches_turn)
}

pub open spec fn sealed_prompt_rule(unwritten: bool, held: Option<(u64, bool)>, dispatched: u64, proves: bool) -> bool {
    proves <==> held == Some((dispatched, true)) && !unwritten
}

}
