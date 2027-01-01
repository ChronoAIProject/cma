verus! {

pub open spec fn response_read_id_rule(id: Seq<u8>, allowed: bool) -> bool {
    allowed <==> 1 <= id.len() <= 256
}

}
