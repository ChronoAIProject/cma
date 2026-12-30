//! Opt-in whole-service faults. This module is absent from normal CMA binaries.
use super::Activity;
use futures_util::future::BoxFuture;
use std::{
    collections::HashMap,
    future::Future,
    sync::{Mutex, OnceLock},
    task::Poll,
};
use tokio::{sync::watch, task::JoinHandle};

#[derive(Clone, Copy, Debug)]
pub(super) enum Fault {
    Panic,
    Exit,
    Stall,
    ExitThenStartupStall,
}

#[derive(Default)]
struct Faults {
    named: HashMap<&'static str, Activity>,
    armed: Vec<(Activity, Fault)>,
}

fn faults() -> &'static Mutex<Faults> {
    static FAULTS: OnceLock<Mutex<Faults>> = OnceLock::new();
    FAULTS.get_or_init(Mutex::default)
}

pub(crate) fn spawn<S, F, D>(
    owned: S,
    activity: Activity,
    shutdown: watch::Receiver<bool>,
    mut run: F,
    drain: D,
) -> JoinHandle<()>
where
    S: Send + 'static,
    F: for<'a> FnMut(&'a mut S, Activity, watch::Receiver<bool>) -> BoxFuture<'a, ()>
        + Send
        + 'static,
    D: for<'a> FnOnce(&'a mut S) -> BoxFuture<'a, ()> + Send + 'static,
{
    cma_agent_manager::worker_supervision::spawn(
        owned,
        activity,
        shutdown,
        move |owned, activity, shutdown| {
            let attempt = run(owned, activity.clone(), shutdown);
            Box::pin(inject(activity, attempt))
        },
        drain,
    )
}

async fn inject(activity: Activity, future: impl Future<Output = ()>) {
    let name = activity.snapshot().worker;
    faults()
        .lock()
        .unwrap()
        .named
        .insert(name, activity.clone());
    tokio::pin!(future);
    let mut stalled = false;
    std::future::poll_fn(|cx| {
        let fault = {
            let mut faults = faults().lock().unwrap();
            faults
                .armed
                .iter()
                .position(|(candidate, _)| candidate.shares_state_with(&activity))
                .map(|index| faults.armed.swap_remove(index).1)
        };
        match fault {
            Some(Fault::Panic) => panic!("injected scheduling panic: {name}"),
            Some(Fault::Exit) => return Poll::Ready(()),
            Some(Fault::ExitThenStartupStall) => {
                arm(&activity, Fault::Stall);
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

pub(super) fn arm(activity: &Activity, fault: Fault) {
    let mut faults = faults().lock().unwrap();
    if let Some((_, armed)) = faults
        .armed
        .iter_mut()
        .find(|(candidate, _)| candidate.shares_state_with(activity))
    {
        *armed = fault;
    } else {
        faults.armed.push((activity.clone(), fault));
    }
}

pub(super) fn arm_named(worker: &'static str, fault: Fault) {
    let activity = faults().lock().unwrap().named.get(worker).unwrap().clone();
    arm(&activity, fault);
}

pub(crate) fn panic_next_poll(activity: &Activity) {
    arm(activity, Fault::Panic);
}

pub(crate) fn stall_next_poll(activity: &Activity) {
    arm(activity, Fault::Stall);
}
