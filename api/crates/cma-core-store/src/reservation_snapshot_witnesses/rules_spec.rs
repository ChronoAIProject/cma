verus! {
    pub open spec fn reservation_witness_order_rule(active: bool, plan: ([Witness; 5], Option<Witness>)) -> bool {
        let order = seq![Witness::UnexpectedSeal, Witness::PreviousSeal, Witness::Creation,
            Witness::BelowStart, Witness::AboveHead];
        plan.0@ == order && if active { plan.1 == Some(Witness::ActiveTail) } else { plan.1.is_none() }
    }
}
