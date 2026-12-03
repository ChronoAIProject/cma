use super::*;
use crate::{ArmedControl, ReachedControl, RenewalArm, RevokeArm};
use layer2_core::qualification::ScheduleEffect;

enum Session {
    Empty,
    Control {
        arm: ArmedControl,
        reached: Option<Box<ReachedControl>>,
    },
    Renewal(RenewalArm),
    Handoff(ArmedControl),
    ReceiverRevoke(RevokeArm),
}

impl Session {
    async fn arm(
        &mut self,
        request: &Request,
        plan: &Plan,
        registry: &Registry,
        coordinator: Option<&OwnershipCoordinator>,
        isolated_store: Option<&Arc<dyn OwnershipStore>>,
    ) -> Option<Reply> {
        if plan
            .capture
            .as_ref()
            .is_some_and(|capture| capture.owner_digest != request.owner_digest)
        {
            return None;
        }
        let owner = match (plan.mode, request.owner_digest, coordinator) {
            (Mode::Control, None, _) => None,
            (
                Mode::ControlWithOwner | Mode::Renewal | Mode::Handoff,
                Some(digest),
                Some(coordinator),
            ) => Some(
                coordinator
                    .capture_qualification_owner_digest(plan.context.agent_digest(), digest)
                    .await?,
            ),
            (Mode::ReceiverRevoke, Some(digest), Some(coordinator)) => {
                let agent = plan.revoke_agent(request.revoke_case?)?;
                Some(
                    coordinator
                        .capture_qualification_owner_digest(agent, digest)
                        .await?,
                )
            }
            _ => return None,
        };
        *self = match plan.mode {
            Mode::Control | Mode::ControlWithOwner => Self::Control {
                arm: registry
                    .arm_control(plan.context, plan.lifetime, owner, plan.capture.clone())
                    .ok()?,
                reached: None,
            },
            Mode::Renewal => Self::Renewal(
                registry
                    .arm_selected_renewal(
                        owner?,
                        Arc::clone(isolated_store?),
                        plan.lifetime,
                        plan.capture.clone().map(|capture| (plan.context, capture)),
                    )
                    .ok()?,
            ),
            Mode::Handoff => Self::Handoff(
                registry
                    .arm_control(plan.context, plan.lifetime, owner, plan.capture.clone())
                    .ok()?,
            ),
            Mode::ReceiverRevoke => Self::ReceiverRevoke(registry.arm_revoke(
                &owner?,
                request.receiver_digest?,
                request.revoke_case?,
                plan.lifetime,
            )?),
        };
        Some(Reply::Armed)
    }

    async fn wait(&mut self, stream: &mut UnixStream) -> io::Result<Reply> {
        match self {
            Self::Control { arm, reached } if reached.is_none() => {
                let observation = tokio::select! {
                    biased;
                    _ = stream.read_u8() => return Err(refusal("qualification peer closed before observation")),
                    observation = arm.reached() => observation,
                };
                let Some(receipt) = observation else {
                    return Ok(Reply::Refused);
                };
                let reply = Reply::Reached {
                    agent_revision: receipt.schedule.agent_revision,
                    scheduled: receipt.schedule.effect == ScheduleEffect::Scheduled,
                };
                *reached = Some(Box::new(receipt));
                Ok(reply)
            }
            Self::Renewal(arm) => {
                let evidence = arm.evidence();
                Ok(Reply::Renewal {
                    started: evidence.started,
                    result: evidence.result,
                    caller_dropped: evidence.caller_dropped,
                })
            }
            Self::Handoff(arm) => {
                let observation = tokio::select! {
                    biased;
                    _ = stream.read_u8() => return Err(refusal("qualification peer closed before observation")),
                    observation = arm.handoff() => observation,
                };
                Ok(observation_reply(observation))
            }
            Self::ReceiverRevoke(arm) => Ok(Reply::ReceiverRevoke {
                attempts: arm.attempts(),
            }),
            _ => Ok(Reply::Refused),
        }
    }

    async fn observe(&mut self, stream: &mut UnixStream, typed: bool) -> io::Result<Reply> {
        let observation = match self {
            Self::Control {
                arm,
                reached: Some(reached),
            } if tokio::time::Instant::now() < arm.expires_at => {
                reached.qualification_observation().cloned()
            }
            Self::Renewal(arm) if typed => tokio::select! {
                biased;
                _ = stream.read_u8() => return Err(refusal("qualification peer closed before observation")),
                observation = arm.qualification_observation() => observation,
            },
            _ => None,
        };
        Ok(observation_reply(observation))
    }

    fn cancel_owner(&mut self) -> Reply {
        if let Self::Control {
            arm,
            reached: Some(reached),
        } = self
        {
            if arm.cancel_owner(reached) {
                return Reply::Cancelled;
            }
        }
        Reply::Refused
    }

    fn release(&mut self) -> Reply {
        match std::mem::replace(self, Self::Empty) {
            Self::Control { arm, .. } => arm.release(),
            Self::Renewal(arm) => arm.disarm(),
            Self::Handoff(arm) => drop(arm),
            Self::ReceiverRevoke(arm) => drop(arm),
            Self::Empty => return Reply::Refused,
        }
        Reply::Released
    }
}

fn observation_reply(observation: Option<SelectedObservation>) -> Reply {
    match observation {
        Some(observation) => Reply::Observation {
            observation: Box::new(observation),
        },
        None => Reply::ObservationUnavailable,
    }
}

async fn inspect_receiver(
    request: &Request,
    plan: &Plan,
    coordinator: Option<&OwnershipCoordinator>,
) -> Option<Reply> {
    let agent = plan.revoke_agent(request.revoke_case?)?;
    let owner = coordinator?
        .capture_qualification_owner_digest(agent, request.owner_digest?)
        .await?;
    Some(Reply::ConfirmedReceiver {
        receiver_digest: owner.confirmed_receiver_digest()?,
    })
}

pub(super) async fn serve(
    mut stream: UnixStream,
    plan: &Plan,
    registry: &Registry,
    coordinator: Option<&OwnershipCoordinator>,
    isolated_store: Option<&Arc<dyn OwnershipStore>>,
) -> io::Result<()> {
    use std::sync::atomic::Ordering;
    let mut session = Session::Empty;
    let mut history = Vec::<(Request, Reply)>::new();
    loop {
        let read_budget = if matches!(session, Session::Empty) {
            IO_TIMEOUT
        } else {
            plan.lifetime.max(IO_TIMEOUT)
        };
        let request = timeout(read_budget, read_request(&mut stream)).await??;
        let valid_arguments = match (plan.mode, request.action) {
            (Mode::ReceiverRevoke, Action::Arm) => {
                request.owner_digest.is_some()
                    && request.receiver_digest.is_some()
                    && request.revoke_case.is_some()
            }
            (Mode::ReceiverRevoke, Action::InspectRevoke) => {
                request.owner_digest.is_some()
                    && request.receiver_digest.is_none()
                    && request.revoke_case.is_some()
            }
            (_, Action::InspectRevoke) => false,
            (_, Action::Arm) => request.receiver_digest.is_none() && request.revoke_case.is_none(),
            _ => {
                request.owner_digest.is_none()
                    && request.receiver_digest.is_none()
                    && request.revoke_case.is_none()
            }
        };
        if request.plan_digest != plan.digest || !valid_arguments {
            return Err(refusal("qualification request plan mismatch"));
        }
        let sequence = usize::from(request.sequence);
        if let Some((original, reply)) = history.get(sequence) {
            if request != *original {
                return Err(refusal("qualification command replay changed"));
            }
            timeout(IO_TIMEOUT, write_reply(&mut stream, reply)).await??;
            continue;
        }
        if sequence != history.len() || sequence > 7 {
            return Err(refusal("qualification command sequence refused"));
        }
        let used = request
            .revoke_case
            .map_or(&*plan.used, |case| &plan.revoke_used[case.index()]);
        let reply = match request.action {
            Action::InspectRevoke if matches!(session, Session::Empty) => {
                timeout(IO_TIMEOUT, inspect_receiver(&request, plan, coordinator))
                    .await?
                    .unwrap_or(Reply::Refused)
            }
            Action::Arm if matches!(session, Session::Empty) && !used.load(Ordering::Acquire) => {
                let armed = timeout(
                    IO_TIMEOUT,
                    session.arm(&request, plan, registry, coordinator, isolated_store),
                )
                .await?;
                if armed.is_some() {
                    used.store(true, Ordering::Release);
                }
                armed.unwrap_or(Reply::Refused)
            }
            Action::Wait => session.wait(&mut stream).await?,
            Action::Observe => session.observe(&mut stream, plan.capture.is_some()).await?,
            Action::CancelOwner => session.cancel_owner(),
            Action::Release => session.release(),
            _ => Reply::Refused,
        };
        timeout(IO_TIMEOUT, write_reply(&mut stream, &reply)).await??;
        history.push((request, reply));
    }
}
