//! Limit recovery work before loading retained history or native evidence.
use crate::{SandboxId, SubjectId};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tokio::{
    sync::OwnedMutexGuard,
    time::{timeout_at, Instant},
};

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Assess,
    Reopen,
}

pub(super) struct Admission {
    owners: Mutex<[BTreeMap<SubjectId, Home>; 2]>,
}

struct Home {
    id: SandboxId,
    gate: Arc<tokio::sync::Mutex<()>>,
}

impl Admission {
    pub(super) fn new() -> Self {
        Self {
            owners: Mutex::default(),
        }
    }

    pub(super) async fn acquire<'a>(
        &'a self,
        op: Operation,
        subject: &'a SubjectId,
        sandbox: &SandboxId,
        deadline: Instant,
    ) -> Option<(Registration<'a>, OwnedMutexGuard<()>)> {
        let gate = {
            let mut owners = self.owners.lock().unwrap();
            if owners[0].len() + owners[1].len() >= 100 || owners[op as usize].contains_key(subject)
            {
                return None;
            }
            // Ownership is not verified yet. Only a read and write by the
            // same subject for the same home can wait on one another.
            let gate = owners
                .iter()
                .filter_map(|active| active.get(subject))
                .find(|home| &home.id == sandbox)
                .map(|home| home.gate.clone())
                .unwrap_or_default();
            owners[op as usize].insert(
                subject.clone(),
                Home {
                    id: sandbox.clone(),
                    gate: gate.clone(),
                },
            );
            gate
        };
        let registration = Registration {
            admission: self,
            op,
            subject,
        };
        let guard = timeout_at(deadline, gate.lock_owned()).await.ok()?;
        (Instant::now() < deadline).then_some((registration, guard))
    }
}

pub(super) struct Registration<'a> {
    admission: &'a Admission,
    op: Operation,
    subject: &'a SubjectId,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.admission.owners.lock().unwrap()[self.op as usize].remove(self.subject);
    }
}

#[tokio::test(start_paused = true)]
async fn retained_recovery_exclusion_is_local_to_the_requesting_owner() {
    use futures_util::FutureExt;
    let admission = Admission::new();
    let owner = SubjectId("owner".into());
    let other = SubjectId("another".into());
    let a = SandboxId("a".into());
    let b = SandboxId("b".into());
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    let _foreign = admission
        .acquire(Operation::Assess, &other, &a, deadline)
        .await
        .unwrap();
    let first = admission
        .acquire(Operation::Reopen, &owner, &a, deadline)
        .await
        .unwrap();
    assert!(admission
        .acquire(Operation::Reopen, &owner, &b, deadline)
        .await
        .is_none());
    let read = || admission.acquire(Operation::Assess, &owner, &a, deadline);
    assert!(read().now_or_never().is_none());
    drop(
        admission
            .acquire(Operation::Assess, &owner, &b, deadline)
            .await
            .unwrap(),
    );
    let mut next = Box::pin(read());
    assert!(next.as_mut().now_or_never().is_none());
    drop(first);
    let second = next.await.unwrap();
    assert!(admission
        .acquire(Operation::Reopen, &owner, &a, deadline)
        .await
        .is_none());
    drop(second);
    assert!(admission
        .acquire(
            Operation::Reopen,
            &owner,
            &a,
            Instant::now() + std::time::Duration::from_secs(1)
        )
        .await
        .is_some());
}
