//! The `check` command: whether the add-on gets into MeshCentral with its login token, which
//! device groups its account sees, and who covers each of their names, from the external
//! references customers have, read from the core with the add-on's token as a round reads them;
//! nothing is written anywhere.

use std::collections::HashMap;

use anyhow::Context;
use hd_addon_sdk::Client;
use hd_addon_sdk::api::Customer;
use hd_addon_sdk::coverage::{Cover, Coverage};

use crate::config::Config;
use crate::groups::DeviceGroups;
use crate::meshcentral::{Account, MeshCentral};
use crate::rights::{self, Excess, Needs};

/// Runs the check and answers what to print.
pub async fn run(config: &Config) -> anyhow::Result<String> {
    let meshcentral = MeshCentral::from_config(config)?;
    let mut session = meshcentral.connect().await.with_context(|| {
        format!(
            "the add-on does not get into MeshCentral at {}",
            config.meshcentral_url
        )
    })?;
    let groups = session.groups().await;
    let account = session.account.clone();
    session.close().await;
    let groups = groups.context("reading MeshCentral's device groups")?;
    let needs = if config.remote_access_lifetime_minutes.is_some() {
        Needs::RemoteAccess
    } else {
        Needs::DeviceDetails
    };
    let excess = rights::excess(&account, &groups, needs);
    let groups = DeviceGroups::new(groups);

    let core = Client::new(&config.core_url, &config.core_token)?;
    let customers = core
        .customers()
        .await
        .context("reading the customers from the core")?;
    let offboarded = core
        .offboarded_references()
        .await
        .context("reading the offboarded customers' external references from the core")?;
    let coverage = groups.coverage(&config.system, &customers, &offboarded);
    Ok(report(
        &config.meshcentral_url,
        &account,
        &excess,
        &config.system,
        &groups,
        &coverage,
        &customers,
    ))
}

/// What `check` prints: the connection, the account's rights beyond what it needs, then each
/// name of the groups the account sees, with who covers it.
pub fn report(
    url: &str,
    account: &Account,
    excess: &[Excess],
    system: &str,
    groups: &DeviceGroups,
    coverage: &Coverage,
    customers: &[Customer],
) -> String {
    let mut printed = format!(
        "The add-on gets into MeshCentral at {url} as {}.\n",
        account.name
    );
    if !excess.is_empty() {
        printed.push_str(
            "Its account has more rights than it needs, and a login token holds them all:\n",
        );
        for excess in excess {
            printed.push_str(&format!("- {excess}.\n"));
        }
    }
    let names = coverage.name_list().names;
    if names.is_empty() {
        printed.push_str(
            "Its account sees no device group: give it the right Device Details alone on each \
             device group customers are known by.\n",
        );
        return printed;
    }
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    printed.push_str(&format!(
        "Its account sees {}, listed as {} of the system {system}:\n",
        plural(groups.len(), "device group", "device groups"),
        plural(names.len(), "name", "names"),
    ));
    // How many groups share each shared name, by the spelling the list gives it: the first of
    // its groups in name order, as for the list.
    let shared: HashMap<String, usize> = groups
        .shared_names()
        .into_iter()
        .map(|s| (s.groups[0].name.clone(), s.groups.len()))
        .collect();
    for name in &names {
        let name = name.name.as_str();
        let sharing = shared.get(name).copied().unwrap_or(1);
        let covered = match coverage.of(name) {
            Some(Cover::Customer(id)) => {
                let customer = customers
                    .iter()
                    .find(|c| c.id == id)
                    .map_or_else(|| id.to_string(), |c| c.name.clone());
                format!("covered by {customer}")
            }
            Some(Cover::Offboarded) => {
                "covered by an offboarded customer, so nothing of it is imported".to_owned()
            }
            None => "not covered: no customer has it".to_owned(),
        };
        let line = if sharing > 1 {
            format!(
                "- {name:?}, the name of {sharing} device groups: {covered}; their devices are \
                 conflicts, neither imported nor updated, until the groups have different \
                 names.\n"
            )
        } else {
            format!("- {name:?}: {covered}.\n")
        };
        printed.push_str(&line);
    }
    printed
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_addon_sdk::api::ExternalReference;
    use uuid::Uuid;

    use crate::meshcentral::Group;

    const BRIGHTFIELD: Uuid = Uuid::from_u128(1);

    fn customer(id: Uuid, name: &str, references: &[&str]) -> Customer {
        Customer {
            id,
            name: name.to_owned(),
            is_help_desk: false,
            domains: vec![],
            external_references: references
                .iter()
                .map(|name| ExternalReference {
                    system: "MeshCentral".into(),
                    name: (*name).to_owned(),
                })
                .collect(),
        }
    }

    fn group(id: &str, name: &str) -> Group {
        Group {
            id: format!("mesh//{id}"),
            name: name.to_owned(),
        }
    }

    fn account() -> Account {
        Account {
            id: "user//hd-addon".into(),
            name: "hd-addon".into(),
            ..Account::default()
        }
    }

    #[test]
    fn check_says_whom_it_signs_in_as_and_who_covers_each_group_s_name() {
        let groups = DeviceGroups::new(vec![
            group("1", "Brightfield offices"),
            group("2", "Lab"),
            group("3", "Old Quay"),
            group("4", "Shared"),
            group("5", "shared"),
        ]);
        let customers = [customer(
            BRIGHTFIELD,
            "Brightfield",
            &["brightfield offices", "Shared"],
        )];
        let offboarded = [ExternalReference {
            system: "MeshCentral".into(),
            name: "Old Quay".into(),
        }];
        let coverage = groups.coverage("MeshCentral", &customers, &offboarded);
        assert_eq!(
            report(
                "https://meshcentral.example.com/",
                &account(),
                &[],
                "MeshCentral",
                &groups,
                &coverage,
                &customers
            ),
            "The add-on gets into MeshCentral at https://meshcentral.example.com/ as hd-addon.\n\
             Its account sees 5 device groups, listed as 4 names of the system MeshCentral:\n\
             - \"Brightfield offices\": covered by Brightfield.\n\
             - \"Lab\": not covered: no customer has it.\n\
             - \"Old Quay\": covered by an offboarded customer, so nothing of it is imported.\n\
             - \"Shared\", the name of 2 device groups: covered by Brightfield; their devices \
             are conflicts, neither imported nor updated, until the groups have different \
             names.\n"
        );
    }

    #[test]
    fn check_says_which_rights_the_account_has_beyond_what_it_needs() {
        let groups = DeviceGroups::new(vec![group("1", "Lab")]);
        let coverage = groups.coverage("MeshCentral", &[], &[]);
        let excess = [
            Excess::Server { rights: 0x800 },
            Excess::Group {
                group: "Lab".into(),
                rights: 0xFFFF_FFFF,
                needs: Needs::DeviceDetails,
            },
        ];
        let printed = report(
            "https://meshcentral.example.com/",
            &account(),
            &excess,
            "MeshCentral",
            &groups,
            &coverage,
            &[],
        );
        assert_eq!(
            printed,
            "The add-on gets into MeshCentral at https://meshcentral.example.com/ as hd-addon.\n\
             Its account has more rights than it needs, and a login token holds them all:\n\
             - the add-on's account has MeshCentral server rights (siteadmin 0x800), and needs \
             none: take them off the account.\n\
             - the add-on's account has rights 0xffffffff on the device group \"Lab\", more than \
             Device Details (0x100000): give it Device Details alone.\n\
             Its account sees 1 device group, listed as 1 name of the system MeshCentral:\n\
             - \"Lab\": not covered: no customer has it.\n"
        );
    }

    #[test]
    fn check_says_when_the_account_sees_no_group() {
        let groups = DeviceGroups::new(vec![]);
        let coverage = groups.coverage("MeshCentral", &[], &[]);
        assert_eq!(
            report(
                "https://meshcentral.example.com/",
                &account(),
                &[],
                "MeshCentral",
                &groups,
                &coverage,
                &[]
            ),
            "The add-on gets into MeshCentral at https://meshcentral.example.com/ as hd-addon.\n\
             Its account sees no device group: give it the right Device Details alone on each \
             device group customers are known by.\n"
        );
        let one = DeviceGroups::new(vec![group("1", "Lab")]);
        let coverage = one.coverage("MeshCentral", &[], &[]);
        let printed = report(
            "https://meshcentral.example.com/",
            &account(),
            &[],
            "MeshCentral",
            &one,
            &coverage,
            &[],
        );
        assert!(
            printed.contains(
                "Its account sees 1 device group, listed as 1 name of the system MeshCentral:\n"
            ),
            "{printed}"
        );
    }
}
