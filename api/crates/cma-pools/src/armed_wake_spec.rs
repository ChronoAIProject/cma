verus! {

pub open spec fn wake_registration_rule<T>(source: Option<T>, result: WakeWait<T>) -> bool {
    &&& (result is Never <==> source.is_none())
    &&& (result matches WakeWait::Registered(notifier) ==> source == Some(notifier))
}

}
