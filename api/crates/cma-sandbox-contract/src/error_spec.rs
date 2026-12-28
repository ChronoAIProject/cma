verus! {

pub open spec fn startup_failure_label(class: RuntimeStartupFailureClass, label: &str) -> bool {
    &&& (class is ExitedBeforeServing) == (label@ == "exited_before_serving"@)
    &&& (class is OutOfMemory) == (label@ == "out_of_memory"@)
    &&& (class is Terminated) == (label@ == "terminated"@)
}

}
