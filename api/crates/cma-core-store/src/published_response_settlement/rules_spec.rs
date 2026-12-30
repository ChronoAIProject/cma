verus! {
    pub open spec fn response_followup_rule<R, C>(evidence: Evidence<R, C>, action: Followup<R, C>) -> bool {
        match action {
            Followup::Read(origin) => evidence == Evidence::TurnStart(Some(origin)),
            Followup::Settle(command) => evidence == Evidence::Source(Some((true, command))),
            Followup::None => match evidence {
                Evidence::TurnStart(origin) => origin.is_none(),
                Evidence::Source(source) => source.is_none() || !source.unwrap().0,
            },
        }
    }
}
