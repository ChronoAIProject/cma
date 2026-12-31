verus! {

pub open spec fn renewal_log_plan_result(event: RenewalLogEvent<'_>, result: RenewalLogPlan<'_>) -> bool {
    &&& (result.timing is None <==> event == RenewalLogEvent::Dropped { finished: true })
    &&& (event matches RenewalLogEvent::Completed(Some(label)) ==>
        result.timing == Some(label) && result.warning == Some(label))
    &&& (result.warning is None <==>
        event == RenewalLogEvent::Completed(None) || event == RenewalLogEvent::Dropped { finished: true })
    &&& (event == RenewalLogEvent::Completed(None) ==>
        result.timing is Some && result.timing->Some_0@ == "completed"@)
    &&& (event == RenewalLogEvent::Dropped { finished: false } ==>
        result.timing is Some && result.timing->Some_0@ == "caller_cancelled"@
            && result.warning == result.timing)
}

}
