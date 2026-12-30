verus! {

pub open spec fn local_wake_rule(
    event: WakeEvent, serving: bool, owned: Seq<u16>, result: bool,
) -> bool {
    result <==> (serving && match event {
        WakeEvent::Subscribed => owned.len() != 0,
        WakeEvent::Discovery(shard) =>
            exists |i: int| 0 <= i < owned.len() && #[trigger] owned[i] == shard,
    })
}

} // verus!
