verus! {
    pub open spec fn guild_turn_rule(lookup: Lookup, active: Option<u64>, result: Option<i64>) -> bool {
        match result {
            None => lookup == Lookup::OtherCommand || active.is_none() || active.unwrap() > i64::MAX as u64,
            Some(turn) => lookup != Lookup::OtherCommand && active.is_some() && turn as int == active.unwrap() as int,
        }
    }
    pub open spec fn guild_authority_prefix_rule(
        authority: Seq<u8>, prefix: Seq<u8>, result: Option<usize>,
    ) -> bool {
        let has_prefix = prefix.len() <= authority.len() &&
            (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] authority[i] == prefix[i]);
        match result {
            Some(end) => has_prefix && end as int == prefix.len(),
            None => !has_prefix,
        }
    }
}
