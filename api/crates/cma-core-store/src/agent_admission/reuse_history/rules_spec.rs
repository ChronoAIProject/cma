verus! {

pub open spec fn reuse_owner_input_rule(owner_messages: Seq<bool>, wrote: bool) -> bool {
    wrote <==> exists |entry: int| 0 <= entry < owner_messages.len() && #[trigger] owner_messages[entry]
}

pub open spec fn reuse_legacy_write_rule(entries: usize, write: LegacyReuse) -> bool {
    match write {
        LegacyReuse::Prove => entries == 0,
        LegacyReuse::Append => entries > 0,
    }
}

} // verus!
