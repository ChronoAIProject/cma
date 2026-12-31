use super::super::tree;
use super::{path_name, DirectoryIdentity, Stage};
use crate::{
    agent_filesystem::io as fd,
    agent_skill_install::{rejected, replace_record},
    failure::Result,
};
use cma_runtime::skill_custody::{exchange_owned, missing_entry, pending_displacement};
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
    // formal: core — Project every supplied held directory on the current volume before publishing its identity. | skill_custody::volume_directory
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

    // formal: core — Serialize the publication and commit it through the checked private pending record. | skill_destination::pending_record
    fn write_publication(evidence: &Path, record: &PublicationIdentity) -> Result<()> {
        replace_record(
            &evidence.with_extension("publication"),
            &serde_json::to_vec(record).expect("serializable publication identity"),
        )
    }

    // formal: core — Decode the private record and validate parent custody before target custody on the current volume. | skill_custody::recorded_inode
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
            Err(error) if missing_entry(&error.code) => return Ok(None),
            Err(error) => return Err(error),
        };
        let identity: PublicationIdentity =
            serde_json::from_slice(&bytes).map_err(|_| rejected("invalid skill publication"))?;
        if !identity.parent.matches(home, parent)? || !identity.target.matches(home, target)? {
            return Err(rejected("skill publication custody changed"));
        }
        Ok(Some(identity))
    }

    // formal: core — Read publication evidence and return the pending displacement selected by its confirmation flag. | skill_custody::pending_displacement
    pub(crate) fn verify_publication(
        home: &Path,
        evidence: &Path,
        parent: &File,
        target: &File,
    ) -> Result<(bool, Option<DirectoryIdentity>)> {
        let publication = Self::read_publication(home, evidence, parent, target)?.map(|record| {
            (
                record.confirmed,
                record
                    .displaced
                    .map(|DirectoryIdentity(device, inode)| (device, inode)),
            )
        });
        let (present, displaced) = pending_displacement(publication);
        Ok((
            present,
            displaced.map(|(device, inode)| DirectoryIdentity(device, inode)),
        ))
    }

    // formal: core — Read the current inode only for recorded displacements and persist confirmation after matching. | skill_custody::exchange_owned
    pub(in crate::agent_skill_upgrade) fn confirm_exchange(
        home: &Path,
        evidence: &Path,
        parent: &File,
        target: &File,
        displaced: &File,
    ) -> Result<()> {
        let mut record = Self::read_publication(home, evidence, parent, target)?
            .ok_or_else(|| rejected("skill exchange record is absent"))?;
        let observation = record
            .displaced
            .map(|saved| {
                DirectoryIdentity::on_volume(home, displaced).map(|current| (saved.1, current.1))
            })
            .transpose()?;
        if !exchange_owned(observation) {
            return Err(rejected("skill displaced directory changed"));
        }
        record.confirmed = true;
        Self::write_publication(evidence, &record)
    }
}
