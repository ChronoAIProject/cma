//! Expiring process membership chooses placement; resource journals grant authority.
use super::{
    config::LEASE,
    drain::Control,
    store::{Clock, Store, Write},
    Error,
};
use crate::{
    http::readiness::Readiness,
    records::mongo::{LeaseCondition, ReplicaKind, ReplicaProjection},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, RwLock},
};
use tokio::{task::JoinHandle, time::Instant};

#[path = "membership_capability.rs"]
mod capability;
#[path = "lane_capability.rs"]
mod lane_capability;
#[path = "membership_renewal.rs"]
mod renewal;
pub(crate) use capability::MemberCapability;

const PROTOCOL: u32 = 1;
const MEMBER_KIND: &str = "cmaeg_replica_member_v1";
const MAX_MEMBERS: usize = 128;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    kind: String,
    deployment: String,
    instance: String,
    origin: String,
    protocol: u32,
    until_ms: i64,
    draining: bool,
}

struct View {
    instances: Vec<String>,
    origins: BTreeMap<String, String>,
    until: Instant,
    admission_paused: bool,
    server_millis: i64,
    sampled_at: Instant,
}

#[derive(Clone)]
pub(crate) struct Membership {
    pub instance: String,
    pub deployment: String,
    view: Arc<RwLock<View>>,
    control: Control,
}

pub(crate) struct Worker {
    task: JoinHandle<()>,
    control: Control,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.control.start();
        self.task.abort();
    }
}

impl Membership {
    pub async fn join(
        store: Store,
        origin: &str,
        readiness: Readiness,
        address: String,
        control: Control,
    ) -> Result<(Self, Worker), Error> {
        readiness.require_replica_membership();
        let deployment = format!("{:x}", Sha256::digest(origin.as_bytes()));
        let instance = format!("{:x}", Sha256::digest(uuid::Uuid::new_v4().as_bytes()));
        let id = uuid::Uuid::new_v4().to_string();
        let clock = store.clock().await?;
        let member = Member {
            kind: MEMBER_KIND.into(),
            deployment: deployment.clone(),
            instance: instance.clone(),
            origin: super::config::validate_address(&address).map_err(|_| Error::Corrupt)?,
            protocol: PROTOCOL,
            until_ms: clock
                .millis
                .checked_add(LEASE.as_millis() as i64)
                .ok_or(Error::Corrupt)?,
            draining: false,
        };
        capability::publish(&store, &member).await?;
        lane_capability::publish(&store, &member).await?;
        let version = write_member(&store, &id, &member, None, None).await?;
        let lease = renewal::Lease {
            member,
            version,
            deadline: clock.started + LEASE,
        };
        let rows = renewal::RenewalStore::members(&store, &deployment).await?;
        let view = Self::view_for(rows, &id, &lease, &clock)?;
        // Joining can consume the same bounded lease it just wrote.
        let shared = Self {
            instance,
            deployment,
            view: Arc::new(RwLock::new(view)),
            control: control.clone(),
        };
        shared
            .control
            .while_running(|| {
                if Instant::now() >= lease.deadline {
                    return Err(Error::Expired);
                }
                readiness.replica_membership(true);
                Ok(())
            })
            .unwrap_or(Err(Error::Lost))?;
        let task = tokio::spawn(renewal::run(shared.clone(), store, readiness, id, lease));
        Ok((shared, Worker { task, control }))
    }

    fn view_for(
        rows: Vec<(String, Member, u64)>,
        id: &str,
        lease: &renewal::Lease,
        clock: &Clock,
    ) -> Result<View, Error> {
        if rows.len() == MAX_MEMBERS {
            return Err(Error::Capacity);
        }
        if lease.member.until_ms <= clock.millis {
            return Err(Error::Expired);
        }
        let mut matched = false;
        let mut instances = BTreeSet::new();
        let mut origins = BTreeMap::new();
        let mut unique_origins = BTreeSet::new();
        for (key, member, version) in rows {
            if key == id {
                if member != lease.member || version != lease.version {
                    return Err(Error::Lost);
                }
                matched = true;
            }
            if member.kind != MEMBER_KIND
                || member.deployment != lease.member.deployment
                || member.protocol != PROTOCOL
                || member.instance.len() != 64
            {
                return Err(Error::Corrupt);
            }
            if !member.draining && member.until_ms > clock.millis {
                let origin =
                    super::config::validate_address(&member.origin).map_err(|_| Error::Corrupt)?;
                if !unique_origins.insert(origin.clone())
                    || !instances.insert(member.instance.clone())
                {
                    return Err(Error::Corrupt);
                }
                origins.insert(member.instance, origin);
            }
        }
        if !matched || !instances.contains(&lease.member.instance) {
            return Err(Error::Lost);
        }
        Ok(View {
            instances: instances.into_iter().collect(),
            origins,
            until: lease.deadline,
            admission_paused: false,
            server_millis: clock.millis,
            sampled_at: clock.started,
        })
    }

    pub(super) fn check_admission(&self) -> Result<(), Error> {
        let view = self.view.read().map_err(|_| Error::Lost)?;
        self.check_admission_view(&view)
    }

    fn check_admission_view(&self, view: &View) -> Result<(), Error> {
        if self.control.is_draining() || Instant::now() >= view.until {
            return Err(Error::Lost);
        }
        if view.admission_paused {
            return Err(Error::Unavailable);
        }
        Ok(())
    }

    /// Estimate UTC from the last server sample plus monotonic elapsed time;
    /// this never grants authority and may continue through a graceful drain.
    pub fn now_seconds(&self) -> i64 {
        self.now_millis().div_euclid(1000)
    }

    pub fn now_millis(&self) -> i64 {
        let Ok(view) = self.view.read() else {
            return i64::MAX;
        };
        view.server_millis.saturating_add(
            view.sampled_at
                .elapsed()
                .as_millis()
                .try_into()
                .unwrap_or(i64::MAX),
        )
    }

    pub fn origin(&self, instance: &str) -> Result<String, Error> {
        let view = self.view.read().map_err(|_| Error::Lost)?;
        if Instant::now() >= view.until {
            return Err(Error::Lost);
        }
        view.origins.get(instance).cloned().ok_or(Error::Lost)
    }

    pub fn assignments(
        &self,
        keys: impl IntoIterator<Item = String>,
    ) -> Result<BTreeMap<String, String>, Error> {
        let view = self.view.read().map_err(|_| Error::Lost)?;
        self.check_admission_view(&view)?;
        balanced(keys, &view.instances)
    }
}

async fn write_member(
    store: &Store,
    id: &str,
    member: &Member,
    version: Option<u64>,
    previous_until: Option<i64>,
) -> Result<u64, Error> {
    store
        .write(
            id,
            &member.deployment,
            member,
            Write {
                expected: version,
                retained_until: Some(member.until_ms.div_euclid(1000) + 60),
                condition: previous_until.map(LeaseCondition::Live),
                projection: Some(ReplicaProjection {
                    kind: ReplicaKind::Member,
                    deployment: member.deployment.clone(),
                    active: !member.draining,
                }),
                ..Default::default()
            },
        )
        .await
}

/// Exact quotas avoid a small bot/partition population concentrating on one member.
/// Scores preserve a deterministic preference; epochs and close-before-release make
/// the resulting moves safe rather than treating the assignment as authorization.
fn balanced(
    keys: impl IntoIterator<Item = String>,
    members: &[String],
) -> Result<BTreeMap<String, String>, Error> {
    let keys: BTreeSet<_> = keys.into_iter().collect();
    if keys.len() > 4096 || members.is_empty() || members.len() > MAX_MEMBERS {
        return Err(Error::Capacity);
    }
    let mut capacity: Vec<_> = members
        .iter()
        .enumerate()
        .map(|(index, member)| {
            (
                member,
                keys.len() / members.len() + usize::from(index < keys.len() % members.len()),
            )
        })
        .collect();
    let mut result = BTreeMap::new();
    for key in keys {
        let selected = capacity
            .iter()
            .enumerate()
            .filter(|(_, (_, remaining))| *remaining > 0)
            .max_by_key(|(_, (member, _))| {
                let mut hash = Sha256::new();
                hash.update(b"cmaeg-replica-placement-v1\0");
                hash.update(key.as_bytes());
                hash.update([0]);
                hash.update(member.as_bytes());
                <[u8; 32]>::from(hash.finalize())
            })
            .map(|(index, _)| index)
            .ok_or(Error::Capacity)?;
        capacity[selected].1 -= 1;
        result.insert(key, capacity[selected].0.clone());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn placement_balances_arbitrary_members_and_input_order() {
        for replicas in [1, 2, 3, 4, 5, 17] {
            let members: Vec<_> = (0..replicas).map(|i| format!("member-{i:02}")).collect();
            for count in [0, 1, 2, 20, 100, 1000] {
                let keys: Vec<_> = (0..count).map(|i| format!("partition-{i}")).collect();
                let mapping = balanced(keys.clone(), &members).unwrap();
                assert_eq!(mapping, balanced(keys.into_iter().rev(), &members).unwrap());
                let sizes: Vec<_> = members
                    .iter()
                    .map(|member| mapping.values().filter(|owner| *owner == member).count())
                    .collect();
                assert!(sizes.iter().max().unwrap() - sizes.iter().min().unwrap() <= 1);
            }
        }
        assert!(balanced(["key".into()], &[]).is_err());
        assert!(balanced((0..4097).map(|i| i.to_string()), &["member".into()]).is_err());
    }
}
