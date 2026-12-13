//! Limit recovery work before loading retained history or native evidence.
use crate::SubjectId;
use std::{collections::BTreeSet, sync::Mutex};
use tokio::{
    sync::{Semaphore, SemaphorePermit},
    time::{timeout_at, Instant},
};

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Assess,
    Reopen,
}

pub(super) struct Admission {
    owners: Mutex<[BTreeSet<SubjectId>; 2]>,
    workers: Semaphore,
}

impl Admission {
    pub(super) fn new() -> Self {
        Self {
            owners: Mutex::default(),
            // Assessment and reopening previously had one full evidence walk each.
            // Either route can use these two slots. Waiters hold no snapshots.
            workers: Semaphore::new(2),
        }
    }

    pub(super) async fn acquire<'a>(
        &'a self,
        op: Operation,
        subject: &'a SubjectId,
        deadline: Instant,
    ) -> Option<(Registration<'a>, SemaphorePermit<'a>)> {
        {
            let mut owners = self.owners.lock().unwrap();
            if owners[0].len() + owners[1].len() >= 100
                || !owners[op as usize].insert(subject.clone())
            {
                return None;
            }
        }
        // Dropping a queued or running future also unregisters its subject.
        let registration = Registration {
            admission: self,
            op,
            subject,
        };
        let permit = timeout_at(deadline, self.workers.acquire())
            .await
            .ok()?
            .ok()?;
        (Instant::now() < deadline).then_some((registration, permit))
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
