//! Read-only home capacity checks on an existing admission session.

use crate::admission::AdmissionCeilings;
use crate::fresh_admission_rules::{fresh_home_capacity, FreshHomeRoom};
use crate::home_room_rules::{
    home_cohort_read, home_precheck_activation, home_precheck_bound, home_precheck_settings,
    home_room_count, home_room_fence, home_room_precheck, home_room_read, HomeActivation,
    HomeRoomFence, HomeRoomRead,
};
use cma_types::{admission::CapacityKind, SubjectId};
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
    options::Hint,
    ClientSession, Collection,
};
use std::time::Duration;

#[async_trait::async_trait]
pub trait HomeRoomPort: Sync {
    fn fence_key(&self) -> Document;
    fn pending_homes(&self, fence: Option<&Document>) -> Result<u64, ()>;
    fn settings_readable(&self, settings: &Document) -> bool;
    fn ceilings(&self, settings: &Document) -> Result<AdmissionCeilings, ()>;

    async fn is_public(
        &self,
        admissions: &Collection<Document>,
        owner: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<bool, Error>;

    async fn activation(
        &self,
        admissions: &Collection<Document>,
        session: &mut ClientSession,
    ) -> HomeActivation<Error>;
}

pub struct HomeRoomReads<'a, P> {
    pub admissions: &'a Collection<Document>,
    pub sandboxes: &'a Collection<Document>,
    pub port: &'a P,
}

impl<P: HomeRoomPort> HomeRoomReads<'_, P> {
    // formal: core — Apply the proved reserve and fence plan on the original MongoDB session. | home_room_rules::home_room_fence
    pub async fn check(
        &self,
        limit: u32,
        reserve: u32,
        owner: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<FreshHomeRoom, Error> {
        let public = home_cohort_read(reserve)
            && self.port.is_public(self.admissions, owner, session).await?;
        let limit = match home_room_fence(limit, reserve, public) {
            HomeRoomFence::Full => return Ok(FreshHomeRoom::Full),
            HomeRoomFence::Read(limit) => limit,
        };
        let fence = self
            .admissions
            .find_one(self.port.fence_key())
            .session(&mut *session)
            .await?;
        let available = match home_room_read(limit, self.port.pending_homes(fence.as_ref())) {
            HomeRoomRead::Full => return Ok(FreshHomeRoom::Full),
            HomeRoomRead::Unreadable => return Ok(FreshHomeRoom::Unreadable),
            HomeRoomRead::Count(available) => available,
        };
        let live = self
            .sandboxes
            .count_documents(doc! {"retired_at": Bson::Null})
            .hint(Hint::Name("sandboxes_global_live".into()))
            .limit(available)
            .max_time(Duration::from_secs(3))
            .session(session)
            .await?;
        Ok(home_room_count(live, available))
    }

    /// A definite refusal can skip the later settings fence. Other results
    /// continue through the existing authoritative admission.
    // formal: core — Keep the MongoDB activation read on the same session and apply its proved disposition. | home_room_rules::home_precheck_activation
    pub async fn precheck_fresh_home(
        &self,
        settings: &Collection<Document>,
        deployment_limit: u16,
        owner: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<Option<CapacityKind>, Error> {
        let document = settings
            .find_one(doc! {"_id": "platform"})
            .session(&mut *session)
            .await?;
        let readable = document
            .as_ref()
            .map(|document| self.port.settings_readable(document));
        if !home_precheck_settings(readable) {
            return Ok(None);
        }
        let Some(document) = document.as_ref() else {
            return Ok(None);
        };
        let ceilings = self.port.ceilings(document);
        let Some((limit, reserve)) =
            home_precheck_bound(fresh_home_capacity(&ceilings, deployment_limit))
        else {
            return Ok(None);
        };
        if !home_precheck_activation(self.port.activation(self.admissions, session).await)? {
            return Ok(None);
        }
        Ok(home_room_precheck(
            self.check(limit, reserve, owner, session).await?,
        ))
    }
}
