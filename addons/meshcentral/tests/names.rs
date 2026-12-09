//! The add-on against the MeshCentral in a container and the real core: the device groups its
//! account sees become the name list agents pick external references from, and the devices of
//! groups that share a name are reported as conflicts. Ignored by default, since they need
//! MeshCentral (`HD_TEST_MESHCENTRAL_URL`, `HD_TEST_MESHCENTRAL_CA_FILE`), the test database
//! server (`DATABASE_URL`) and the core's binary (`cargo build -p hd-core`); CI runs them.

mod common;

use std::time::Duration;

use common::{AGENT_DEVICES, Core, LOCAL_DEVICES, SYSTEM, TestMeshCentral, any_kind, ca_file};
use hd_meshcentral::meshcentral::MeshCentral;
use hd_meshcentral::sync::{Round, Syncer};
use serde_json::json;

fn syncer(core: &Core, meshcentral: MeshCentral) -> Syncer {
    Syncer::new(core.addon(), meshcentral, SYSTEM, any_kind())
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn the_device_groups_the_account_sees_become_the_name_list_in_the_core() {
    let core = Core::start().await;
    let mut mc = TestMeshCentral::connect().await;
    let offices = mc.group("Brightfield offices", LOCAL_DEVICES).await;
    mc.local_device(&offices, "nas-01").await;
    mc.group("Harbor Lane", AGENT_DEVICES).await;
    mc.hidden_group("Not linked", LOCAL_DEVICES).await;

    let round = syncer(&core, mc.meshcentral()).run().await.unwrap();
    assert_eq!(
        round,
        Round {
            groups: 2,
            names: 2,
            ..Round::default()
        }
    );
    let p = |name: &str| mc.name(name);
    assert_eq!(
        core.listed(&mc.prefix).await,
        [(p("Brightfield offices"), None), (p("Harbor Lane"), None)]
    );
    // Agents pick a customer's external reference from it.
    let brightfield = core.customer("Brightfield").await;
    core.reference(brightfield, &p("Brightfield offices")).await;
    let state = core.state().await;
    let uncovered: Vec<&str> = state["names"]["uncovered"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["name"].as_str().unwrap())
        .collect();
    assert_eq!(uncovered, [p("Harbor Lane")]);
    assert_eq!(core.conflicts().await, Vec::<serde_json::Value>::new());
    // The round gave the core the name agents read for the add-on.
    assert_eq!(state["display_name"], "MeshCentral");
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn groups_with_the_same_name_give_one_name_and_a_conflict_for_each_of_their_devices() {
    let core = Core::start().await;
    let mut mc = TestMeshCentral::connect().await;
    let first = mc.group("Shared", LOCAL_DEVICES).await;
    let second = mc.group("shared", LOCAL_DEVICES).await;
    let lab = mc.group("Lab", LOCAL_DEVICES).await;
    mc.local_device(&first, "nas-01").await;
    mc.local_device(&second, "nas-02").await;
    mc.local_device(&second, "printer-03").await;
    mc.local_device(&lab, "lab-04").await;
    let prefix = mc.prefix.clone();
    let p = |name: &str| format!("{prefix} {name}");
    // A customer has the name, as an agent picked it before the second group came.
    let brightfield = core.customer("Brightfield").await;
    let addon = syncer(&core, mc.meshcentral());

    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.groups, round.names, round.conflicts, round.refused),
        (3, 2, 3, 0),
        "{round:?}"
    );
    assert_eq!(
        core.listed(&mc.prefix).await,
        [(p("Lab"), None), (p("Shared"), None)]
    );
    core.reference(brightfield, &p("Shared")).await;
    let english = |device: &str, group: &str| {
        format!(
            "The device {device} is in the device group {group}, and another device group has \
             the same name, ignoring case. It is neither imported nor updated: give the groups \
             different names in MeshCentral."
        )
    };
    let conflicts = core.conflicts().await;
    let sentences: Vec<&str> = conflicts
        .iter()
        .map(|c| c["en"].as_str().unwrap())
        .collect();
    assert_eq!(
        sentences,
        [
            english("nas-01", &p("Shared")),
            english("nas-02", &p("shared")),
            english("printer-03", &p("shared")),
        ]
    );
    assert_eq!(
        conflicts[0]["it"],
        json!(format!(
            "Il dispositivo nas-01 è nel gruppo di dispositivi {}, e un altro gruppo di \
             dispositivi ha lo stesso nome, senza distinguere maiuscole e minuscole. Non viene \
             né importato né aggiornato: dare ai gruppi nomi diversi in MeshCentral.",
            p("Shared")
        ))
    );

    // Renamed apart, the groups are two names, and the conflicts are gone.
    mc.rename(&second, "Shared annex").await;
    let round = addon.run().await.unwrap();
    assert_eq!((round.names, round.conflicts), (3, 0), "{round:?}");
    assert_eq!(
        core.listed(&mc.prefix).await,
        [
            (p("Lab"), None),
            (p("Shared"), None),
            (p("Shared annex"), None)
        ]
    );
    assert_eq!(core.conflicts().await, Vec::<serde_json::Value>::new());
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn when_meshcentral_cannot_be_read_neither_list_is_replaced() {
    let core = Core::start().await;
    let mut mc = TestMeshCentral::connect().await;
    let first = mc.group("Shared", LOCAL_DEVICES).await;
    let second = mc.group("Shared", LOCAL_DEVICES).await;
    mc.local_device(&first, "nas-01").await;
    mc.local_device(&second, "nas-02").await;
    syncer(&core, mc.meshcentral()).run().await.unwrap();
    let listed = core.listed(&mc.prefix).await;
    assert_eq!(listed, [(mc.name("Shared"), None)]);
    assert_eq!(core.conflicts().await.len(), 2);

    // Nothing answers there: no login is tried, so none is refused.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let unreachable = MeshCentral::new(
        &format!("https://127.0.0.1:{port}/"),
        Some(&ca_file()),
        mc.login.clone(),
        Duration::from_secs(5),
    )
    .unwrap();
    let failed = syncer(&core, unreachable).run().await.unwrap_err();
    assert!(
        format!("{failed:#}").contains("connecting to MeshCentral"),
        "{failed:#}"
    );
    assert_eq!(core.listed(&mc.prefix).await, listed);
    assert_eq!(core.conflicts().await.len(), 2);
    mc.clean_up().await;
}
