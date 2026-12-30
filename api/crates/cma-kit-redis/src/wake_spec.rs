verus! {

pub open spec fn wire_shard(bytes: Seq<u8>) -> int {
    256 * bytes[2] as int + bytes[3] as int
}

pub open spec fn discovery_header(bytes: Seq<u8>) -> bool {
    bytes.len() == 4 && bytes[0] == 1 && bytes[1] == 1
}

pub open spec fn encoded_wake_rule(
    shard: u16, bucket_count: u16, packet: Option<[u8; 4]>,
) -> bool {
    &&& (packet is Some) <==> (shard < bucket_count)
    &&& packet is Some ==> {
        let bytes = packet->Some_0@;
        discovery_header(bytes) && wire_shard(bytes) == shard
    }
}

pub open spec fn decoded_wake_rule(bytes: Seq<u8>, bucket_count: u16, shard: Option<u16>) -> bool {
    &&& (shard is Some) <==> (discovery_header(bytes) && wire_shard(bytes) < bucket_count)
    &&& shard is Some ==> shard->Some_0 as int == wire_shard(bytes)
}

pub open spec fn topic_wake_rule(
    topic: Seq<u8>, subscribed: Seq<u8>, bytes: Seq<u8>, bucket_count: u16, shard: Option<u16>,
) -> bool {
    &&& (shard is Some) <==> (topic =~= subscribed && discovery_header(bytes)
        && wire_shard(bytes) < bucket_count)
    &&& shard is Some ==> shard->Some_0 as int == wire_shard(bytes)
}

pub open spec fn wake_deadline_rule(now: u64, next: u64, result: Option<u64>) -> bool {
    &&& (result is Some) <==> (next <= now && now as int + 100 <= u64::MAX as int)
    &&& result is Some ==> result->Some_0 as int == now as int + 100
}

} // verus!
