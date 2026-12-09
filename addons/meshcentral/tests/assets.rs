//! The add-on against the MeshCentral in a container and the real core: the devices of the
//! device groups customers cover become their assets, of the kind the rules give, and a device
//! gone from them is retired. Ignored by default, since they need MeshCentral
//! (`HD_TEST_MESHCENTRAL_URL`, `HD_TEST_MESHCENTRAL_CA_FILE`), the test database server
//! (`DATABASE_URL`) and the core's binary (`cargo build -p hd-core`); CI runs them.

mod common;

use std::time::Duration;

use common::{Asset, Core, LINUX, LOCAL_DEVICES, MACOS, SYSTEM, TestMeshCentral, WINDOWS, ca_file};
use hd_meshcentral::kinds::{KindRule, Kinds, Os};
use hd_meshcentral::meshcentral::MeshCentral;
use hd_meshcentral::sync::{Round, Syncer};
use serde_json::json;

/// Windows devices are desktops and macOS ones laptops, those of the printers' group printers,
/// whatever their OS, and the others servers.
fn kinds(mc: &TestMeshCentral) -> Kinds {
    let rule = |os: Option<Os>, group: Option<String>, kind: &str| {
        KindRule::new(os, None, group.as_deref(), kind).unwrap()
    };
    Kinds {
        rules: vec![
            rule(None, Some(mc.name("Brightfield printers")), "Printer"),
            rule(Some(Os::Windows), None, "Desktop"),
            rule(Some(Os::Macos), None, "Laptop"),
        ],
        default: "Server".into(),
    }
}

fn syncer(core: &Core, mc: &TestMeshCentral, meshcentral: MeshCentral) -> Syncer {
    Syncer::new(core.addon(), meshcentral, SYSTEM, kinds(mc))
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn a_device_added_to_a_covered_group_becomes_an_asset_in_one_round_and_removing_it_retires_it()
 {
    let core = Core::start().await;
    let mut mc = TestMeshCentral::connect().await;
    let offices = mc.group("Brightfield offices", LOCAL_DEVICES).await;
    let printers = mc.group("Brightfield printers", LOCAL_DEVICES).await;
    let lab = mc.group("Lab", LOCAL_DEVICES).await;
    let addon = syncer(&core, &mc, mc.meshcentral());
    // Agents pick the customer's external references from the name list a round sent.
    addon.run().await.unwrap();
    let brightfield = core.customer("Brightfield").await;
    core.reference(brightfield, &mc.name("Brightfield offices"))
        .await;
    core.reference(brightfield, &mc.name("Brightfield printers"))
        .await;

    let pc = mc.local_device_of(&offices, "pc-01", WINDOWS).await;
    let mac = mc.local_device_of(&offices, "mac-02", MACOS).await;
    let nas = mc.local_device_of(&offices, "nas-03", LINUX).await;
    let printer = mc.local_device_of(&printers, "prn-04", WINDOWS).await;
    // No customer covers the lab: its device is no asset.
    mc.local_device_of(&lab, "lab-05", LINUX).await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        round,
        Round {
            groups: 3,
            names: 3,
            devices: 4,
            created: 4,
            ..Round::default()
        }
    );
    assert_eq!(
        core.assets(brightfield).await,
        [
            Asset::supplied("mac-02", "Laptop", &mac, brightfield, false),
            Asset::supplied("nas-03", "Server", &nas, brightfield, false),
            Asset::supplied("pc-01", "Desktop", &pc, brightfield, false),
            Asset::supplied("prn-04", "Printer", &printer, brightfield, false),
        ]
    );

    mc.remove_device(&nas).await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.devices, round.created, round.updated, round.retired),
        (3, 0, 3, 1),
        "{round:?}"
    );
    let assets = core.assets(brightfield).await;
    assert_eq!(
        assets[1],
        Asset::supplied("nas-03", "Server", &nas, brightfield, true)
    );
    assert_eq!(assets.iter().filter(|a| a.retired).count(), 1, "{assets:?}");
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn a_device_moved_to_another_customer_s_group_becomes_its_asset_and_the_old_one_is_retired() {
    let core = Core::start().await;
    let mut mc = TestMeshCentral::connect().await;
    let offices = mc.group("Brightfield offices", LOCAL_DEVICES).await;
    let harbor_lane = mc.group("Harbor Lane", LOCAL_DEVICES).await;
    let addon = syncer(&core, &mc, mc.meshcentral());
    addon.run().await.unwrap();
    let brightfield = core.customer("Brightfield").await;
    let harbor = core.customer("Harbor Lane").await;
    core.reference(brightfield, &mc.name("Brightfield offices"))
        .await;
    core.reference(harbor, &mc.name("Harbor Lane")).await;
    let mac = mc.local_device_of(&offices, "mac-01", MACOS).await;
    addon.run().await.unwrap();
    assert_eq!(
        core.assets(brightfield).await,
        [Asset::supplied(
            "mac-01",
            "Laptop",
            &mac,
            brightfield,
            false
        )]
    );

    mc.move_device(&mac, &harbor_lane).await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.devices, round.created, round.retired),
        (1, 1, 1),
        "{round:?}"
    );
    // A reference names one asset of one customer: the device is a new asset of Harbor Lane.
    assert_eq!(
        core.assets(harbor).await,
        [Asset::supplied("mac-01", "Laptop", &mac, harbor, false)]
    );
    assert_eq!(
        core.assets(brightfield).await,
        [Asset::supplied("mac-01", "Laptop", &mac, brightfield, true)]
    );
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn the_asset_of_a_device_whose_group_another_group_shares_the_name_of_is_left_as_it_is() {
    let core = Core::start().await;
    let mut mc = TestMeshCentral::connect().await;
    let offices = mc.group("Brightfield offices", LOCAL_DEVICES).await;
    let addon = syncer(&core, &mc, mc.meshcentral());
    addon.run().await.unwrap();
    let brightfield = core.customer("Brightfield").await;
    core.reference(brightfield, &mc.name("Brightfield offices"))
        .await;
    let pc = mc.local_device_of(&offices, "pc-01", WINDOWS).await;
    addon.run().await.unwrap();

    // A second group with the same name: its devices and those of the first are conflicts,
    // neither imported nor updated, and the asset stays as it was.
    let annex = mc.group("BRIGHTFIELD OFFICES", LOCAL_DEVICES).await;
    mc.local_device_of(&annex, "pc-02", WINDOWS).await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.devices, round.conflicts, round.retired, round.created),
        (0, 2, 0, 0),
        "{round:?}"
    );
    assert_eq!(
        core.assets(brightfield).await,
        [Asset::supplied("pc-01", "Desktop", &pc, brightfield, false)]
    );

    // Renamed apart, the device is supplied again, and the other group's is no asset.
    mc.rename(&annex, "Brightfield annex").await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.devices, round.conflicts, round.updated, round.retired),
        (1, 0, 1, 0),
        "{round:?}"
    );
    assert_eq!(
        core.assets(brightfield).await,
        [Asset::supplied("pc-01", "Desktop", &pc, brightfield, false)]
    );
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn a_failed_read_retires_nothing() {
    let core = Core::start().await;
    let mut mc = TestMeshCentral::connect().await;
    let offices = mc.group("Brightfield offices", LOCAL_DEVICES).await;
    let addon = syncer(&core, &mc, mc.meshcentral());
    addon.run().await.unwrap();
    let brightfield = core.customer("Brightfield").await;
    core.reference(brightfield, &mc.name("Brightfield offices"))
        .await;
    let pc = mc.local_device_of(&offices, "pc-01", WINDOWS).await;
    addon.run().await.unwrap();
    // Gone from MeshCentral: a round that reads MeshCentral would retire its asset.
    mc.remove_device(&pc).await;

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
    let failed = syncer(&core, &mc, unreachable).run().await.unwrap_err();
    assert!(
        format!("{failed:#}").contains("connecting to MeshCentral"),
        "{failed:#}"
    );
    assert_eq!(
        core.assets(brightfield).await,
        [Asset::supplied("pc-01", "Desktop", &pc, brightfield, false)]
    );

    // Read again, MeshCentral says the device is gone.
    let round = addon.run().await.unwrap();
    assert_eq!((round.devices, round.retired), (0, 1), "{round:?}");
    assert_eq!(
        core.assets(brightfield).await,
        [Asset::supplied("pc-01", "Desktop", &pc, brightfield, true)]
    );
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn a_device_agents_linked_by_hand_into_an_asset_the_customer_had_is_left_as_it_is() {
    let core = Core::start().await;
    let mut mc = TestMeshCentral::connect().await;
    let offices = mc.group("Brightfield offices", LOCAL_DEVICES).await;
    let addon = syncer(&core, &mc, mc.meshcentral());
    addon.run().await.unwrap();
    let brightfield = core.customer("Brightfield").await;
    core.reference(brightfield, &mc.name("Brightfield offices"))
        .await;
    // The customer's front desk computer, entered by hand under another name than the device's:
    // no key matches, and the add-on supplies the device as an asset of its own.
    let desktop = core.asset_kind("Desktop").await;
    let entered = core
        .create(
            &format!("/api/customers/{brightfield}/assets"),
            json!({"kind_id": desktop, "name": "WIN-3K2F8QJ1"}),
        )
        .await;
    let pc = mc.local_device_of(&offices, "pc-frontdesk", WINDOWS).await;
    let round = addon.run().await.unwrap();
    assert_eq!((round.created, round.proposed), (1, 0), "{round:?}");
    let listed = core
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;
    let own = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "pc-frontdesk")
        .unwrap_or_else(|| panic!("pc-frontdesk is not in {listed}"))["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // An agent links the device's asset into the computer: the add-on is linked to the computer
    // with the device's reference, and its own asset is retired without it.
    let (status, answer) = core
        .call(
            "POST",
            &format!("/api/assets/{own}/link-into"),
            Some(json!({"asset_id": entered})),
        )
        .await;
    assert!(status.is_success(), "{answer}");
    let computer_path = format!("/api/assets/{entered}");
    let reference = format!("{pc}@{brightfield}");
    assert_eq!(
        core.get(&computer_path).await["linked_addons"],
        json!([{"addon": common::ADDON, "addon_display_name": "MeshCentral", "reference": reference}])
    );

    // Its next rounds leave the computer as it is under its other name, create no second asset,
    // bring back none, and report no conflict.
    for _ in 0..2 {
        let round = addon.run().await.unwrap();
        assert_eq!(
            (
                round.devices,
                round.created,
                round.updated,
                round.proposed,
                round.retired,
                round.unlinked,
                round.conflicts,
                round.refused
            ),
            (1, 0, 0, 0, 0, 0, 0, 0),
            "{round:?}"
        );
    }
    let computer = Asset {
        reference: None,
        source: None,
        ..Asset::supplied("WIN-3K2F8QJ1", "Desktop", &pc, brightfield, false)
    };
    let retired = Asset {
        reference: None,
        ..Asset::supplied("pc-frontdesk", "Desktop", &pc, brightfield, true)
    };
    assert_eq!(
        core.assets(brightfield).await,
        [computer.clone(), retired.clone()]
    );
    assert!(core.conflicts().await.is_empty());

    // Gone from MeshCentral, the device's add-on unlinks itself, and the computer stays.
    mc.remove_device(&pc).await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.unlinked, round.retired, round.created, round.refused),
        (1, 0, 0, 0),
        "{round:?}"
    );
    assert_eq!(core.get(&computer_path).await["linked_addons"], json!([]));
    assert_eq!(core.assets(brightfield).await, [computer, retired]);
    mc.clean_up().await;
}
