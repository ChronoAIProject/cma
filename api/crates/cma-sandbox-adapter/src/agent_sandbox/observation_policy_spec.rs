verus! {

pub open spec fn observation_delay_rule(elapsed_secs: u64, delay: u64) -> bool {
    &&& (delay == 20 <==> elapsed_secs < 5)
    &&& (delay == 250 <==> 5 <= elapsed_secs < 30)
    &&& (delay == 500 <==> 30 <= elapsed_secs)
}

}
