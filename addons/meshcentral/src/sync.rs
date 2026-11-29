//! One round of the add-on's work: MeshCentral's device groups go to the core as the name list of
//! its system, and the devices of groups that share a name, ignoring case, as conflicts. Neither
//! list is sent unless MeshCentral answered every read, so that a failure never empties them.

use anyhow::Context;
use hd_addon_sdk::Client;

use crate::conflicts::{self, InSharedName};
use crate::groups::DeviceGroups;
use crate::meshcentral::{MeshCentral, Session};
use crate::rights::{self, Excess};

/// The add-on's work, between a MeshCentral and the core, round after round.
#[derive(Debug)]
pub struct Syncer {
    core: Client,
    meshcentral: MeshCentral,
    /// The system's name as external references name it.
    system: String,
}

/// What a round did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Round {
    /// Device groups the account sees.
    pub groups: usize,
    /// Names listed: each group's name once, ignoring case.
    pub names: usize,
    /// Devices of groups that share a name, reported as conflicts.
    pub conflicts: usize,
    /// Calls the core refused, each logged with its sentence.
    pub refused: usize,
}

/// What a round reads from MeshCentral.
#[derive(Debug)]
pub struct Read {
    pub groups: DeviceGroups,
    /// The devices of groups that share a name, by device name.
    pub found: Vec<InSharedName>,
    /// The rights the session's account has beyond what it needs, already logged as a warning.
    pub excess_rights: Vec<Excess>,
}

impl Syncer {
    pub fn new(core: Client, meshcentral: MeshCentral, system: impl Into<String>) -> Self {
        Syncer {
            core,
            meshcentral,
            system: system.into(),
        }
    }

    /// One round: the name list and the conflicts.
    pub async fn run(&self) -> anyhow::Result<Round> {
        let mut session = self
            .meshcentral
            .connect()
            .await
            .context("reading MeshCentral's device groups")?;
        let read = read(&mut session).await;
        session.close().await;
        let Read { groups, found, .. } = read.context("reading MeshCentral's device groups")?;

        let mut round = Round {
            groups: groups.len(),
            ..Round::default()
        };
        let list = groups.coverage(&self.system, &[], &[]).name_list();
        round.names = list.names.len();
        if let Err(e) = self.core.replace_names(&list).await {
            // The references picked from the latest list the core took still count.
            tracing::error!(error = %e, "the core did not take the name list");
            round.refused += 1;
        }
        round.conflicts = found.len();
        if let Err(e) = self
            .core
            .replace_conflicts(&conflicts::report(&found))
            .await
        {
            tracing::error!(error = %e, "the core did not take the list of conflicts");
            round.refused += 1;
        }
        Ok(round)
    }
}

/// The device groups the session's account sees, the devices of those that share a name, by
/// device name, and the account's rights beyond what it needs, which it logs as a warning as soon
/// as it knows them, whatever the rest of the round does.
pub async fn read(session: &mut Session) -> anyhow::Result<Read> {
    let listed = session.groups().await?;
    let excess_rights = rights::excess(&session.account, &listed);
    if !excess_rights.is_empty() {
        let excess: Vec<String> = excess_rights.iter().map(ToString::to_string).collect();
        tracing::warn!(
            ?excess,
            "the add-on's account has more rights than it needs; a login token holds every \
             right of its account"
        );
    }
    let groups = DeviceGroups::new(listed);
    let mut found = Vec::new();
    for shared in groups.shared_names() {
        let others = shared.groups.len() - 1;
        for group in &shared.groups {
            for device in session.devices(&group.id).await? {
                found.push(InSharedName {
                    device: device.name,
                    group: group.name.clone(),
                    others,
                });
            }
        }
    }
    found.sort_by(|a, b| (&a.device, &a.group).cmp(&(&b.device, &b.group)));
    Ok(Read {
        groups,
        found,
        excess_rights,
    })
}
