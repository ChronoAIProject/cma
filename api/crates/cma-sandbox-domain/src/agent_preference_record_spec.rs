verus! {

pub open spec fn valid_title_rule(title: Seq<char>, valid: bool) -> bool {
    let allowed = {
        &&& 1 <= title.len() <= 64
        &&& !title[0].is_whitespace()
        &&& !title.last().is_whitespace()
        &&& forall |i: int| 0 <= i < title.len() ==> {
            let scalar = (#[trigger] title[i]) as u32;
            32 <= scalar && !(127 <= scalar < 160)
        }
    };
    valid == allowed
}

}
