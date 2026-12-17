use super::super::tree;
use super::{path_name, DirectoryIdentity, Stage};
use crate::{
    agent_filesystem::io as fd,
    agent_skill_install::{rejected, replace_record},
    failure::Result,
};
use serde::{Deserialize, Serialize};
use std::{fs::File, path::Path};

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct PublicationIdentity {
    parent: DirectoryIdentity,
    target: DirectoryIdentity,
    #[serde(default)]
    displaced: Option<DirectoryIdentity>,
    #[serde(default)]
    confirmed: bool,
}

impl Stage {
    pub(crate) fn record_publication(
        home: &Path,
        evidence: &Path,
        parent: &File,
        candidate: &File,
        displaced: Option<&File>,
    ) -> Result<()> {
        let record = PublicationIdentity {
            parent: DirectoryIdentity::on_volume(home, parent)?,
            target: DirectoryIdentity::on_volume(home, candidate)?,
            displaced: displaced
                .map(|file| DirectoryIdentity::on_volume(home, file))
                .transpose()?,
            confirmed: false,
        };
        Self::write_publication(evidence, &record)
    }

    fn write_publication(evidence: &Path, record: &PublicationIdentity) -> Result<()> {
        replace_record(
            &evidence.with_extension("publication"),
            &serde_json::to_vec(record).expect("serializable publication identity"),
        )
    }

    fn read_publication(
        home: &Path,
        evidence: &Path,
        parent: &File,
        target: &File,
    ) -> Result<Option<PublicationIdentity>> {
        let record = evidence.with_extension("publication");
        let state = tree::directory(record.parent().expect("evidence parent"))?;
        let bytes = match fd::read_regular(&state, path_name(&record)?, 256) {
            Ok(bytes) => bytes,
            // Retained pre-custody receipts have no private publication record.
            Err(error) if error.code == "file_not_found" => return Ok(None),
            Err(error) => return Err(error),
        };
        let identity: PublicationIdentity =
            serde_json::from_slice(&bytes).map_err(|_| rejected("invalid skill publication"))?;
        if !identity.parent.matches(home, parent)? || !identity.target.matches(home, target)? {
            return Err(rejected("skill publication custody changed"));
        }
        Ok(Some(identity))
    }

    pub(crate) fn verify_publication(
        home: &Path,
        evidence: &Path,
        parent: &File,
        target: &File,
    ) -> Result<(bool, Option<DirectoryIdentity>)> {
        match Self::read_publication(home, evidence, parent, target)? {
            Some(identity) => Ok((
                true,
                if identity.confirmed {
                    None
                } else {
                    identity.displaced
                },
            )),
            None => Ok((false, None)),
        }
    }

    pub(in crate::agent_skill_upgrade) fn confirm_exchange(
        home: &Path,
        evidence: &Path,
        parent: &File,
        target: &File,
        displaced: &File,
    ) -> Result<()> {
        let mut record = Self::read_publication(home, evidence, parent, target)?
            .ok_or_else(|| rejected("skill exchange record is absent"))?;
        if !record
            .displaced
            .map(|saved| saved.matches(home, displaced))
            .transpose()?
            .unwrap_or(false)
        {
            return Err(rejected("skill displaced directory changed"));
        }
        record.confirmed = true;
        Self::write_publication(evidence, &record)
    }
}
