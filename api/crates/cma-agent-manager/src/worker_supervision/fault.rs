//! Opt-in whole-service faults. This module is absent from normal CMA binaries.
use super::*;
use std::{collections::HashMap, future::Future, sync::OnceLock, task::Poll};

#[derive(Clone, Copy, Debug)]
pub enum Fault {
    Panic,
    Exit,
    Stall,
    ExitThenStartupStall,
}

fn activities() -> &'static Mutex<HashMap<&'static str, Activity>> {
    static ACTIVITIES: OnceLock<Mutex<HashMap<&'static str, Activity>>> = OnceLock::new();
    ACTIVITIES.get_or_init(Mutex::default)
}

pub(super) async fn inject(activity: Activity, future: impl Future<Output = ()>) {
    let name = activity.snapshot().worker;
    activities().lock().unwrap().insert(name, activity.clone());
    tokio::pin!(future);
    let mut stalled = false;
    std::future::poll_fn(|cx| {
        let fault = activity.0.lock().unwrap().fault.take();
        match fault {
            Some(Fault::Panic) => panic!("injected scheduling panic: {name}"),
            Some(Fault::Exit) => return Poll::Ready(()),
            Some(Fault::ExitThenStartupStall) => {
                activity.0.lock().unwrap().fault = Some(Fault::Stall);
                return Poll::Ready(());
            }
            Some(Fault::Stall) => stalled = true,
            None => {}
        }
        if stalled {
            Poll::Pending
        } else {
            future.as_mut().poll(cx)
        }
    })
    .await
}

pub fn arm(activity: &Activity, fault: Fault) {
    activity.0.lock().unwrap().fault = Some(fault);
}

pub fn arm_named(worker: &'static str, fault: Fault) {
    let activity = activities().lock().unwrap().get(worker).unwrap().clone();
    arm(&activity, fault);
}
