//! The add-on against the MeshCentral in a container and the real core: a device with an agent is
//! supplied with the serial number its system info gives for its OS, placeholders discarded, and
//! with the hardware UUID it gives, as read, a device whose system info has not come yet waits for
//! it up to 30 minutes from its first connection, and a hardware UUID or a serial number that
//! matches another add-on's asset proposes a link. The devices are those `dev/meshcentral/seed.jq`
//! adds to the test MeshCentral, since only an agent sends system info, and a local device of the
//! test's own. Ignored by default, since they need MeshCentral (`HD_TEST_MESHCENTRAL_URL`,
//! `HD_TEST_MESHCENTRAL_CA_FILE`), the test database server (`DATABASE_URL`) and the core's binary
//! (`cargo build -p hd-core`); CI runs them.

mod common;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{
    ADDON, Asset, Core, LOCAL_DEVICES, SEEDED, SEEDED_FIRST_CONNECT, SEEDED_GROUP, SYSTEM,
    TestMeshCentral, WINDOWS, any_kind,
};
use hd_addon_sdk::api::{Supplied, SuppliedAsset, SuppliedDetails};
use hd_meshcentral::serials::IgnoredSerials;
use hd_meshcentral::sync::{Round, Syncer};
use uuid::Uuid;

/// `minutes` after new-05's first connection.
fn after(minutes: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(SEEDED_FIRST_CONNECT) + Duration::from_secs(minutes * 60)
}

/// The asset the add-on supplies for the seeded device `name` of `customer`.
fn seeded(name: &str, customer: Uuid) -> Asset {
    let (_, node, serial, uuid) = SEEDED.iter().find(|(n, ..)| *n == name).unwrap();
    let asset = Asset::supplied(name, "Desktop", node, customer, false);
    let asset = match serial {
        Some(serial) => asset.with_serial(serial),
        None => asset,
    };
    match uuid {
        Some(uuid) => asset.with_hardware_uuid(uuid),
        None => asset,
    }
}

/// A core with the kind Desktop, a MeshCentral account that sees the seeded group, and a
/// customer that covers it once a round has listed it.
async fn covered() -> (Core, TestMeshCentral, Uuid) {
    let core = Core::start().await;
    let mut mc = TestMeshCentral::connect().await;
    mc.seeded_group().await;
    Syncer::new(core.addon(), mc.meshcentral(), SYSTEM, any_kind())
        .run()
        .await
        .unwrap();
    let brightfield = core.customer("Brightfield").await;
    core.reference(brightfield, SEEDED_GROUP).await;
    (core, mc, brightfield)
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn a_device_with_an_agent_has_the_serial_number_of_its_os_and_one_without_system_info_waits_for_it()
 {
    let (core, mc, brightfield) = covered().await;
    let addon = Syncer::new(core.addon(), mc.meshcentral(), SYSTEM, any_kind());

    // Ten minutes after new-05 first connected, its system info has not come: it waits.
    let round = addon.run_at(after(10)).await.unwrap();
    assert_eq!(
        round,
        Round {
            groups: 1,
            names: 1,
            devices: 4,
            created: 4,
            waiting: 1,
            ..Round::default()
        }
    );
    assert_eq!(
        core.assets(brightfield).await,
        ["mac-03", "nas-04", "web-01", "ws-02"].map(|name| seeded(name, brightfield))
    );

    // After 30 minutes it is supplied without one.
    let round = addon.run_at(after(31)).await.unwrap();
    assert_eq!(
        (round.devices, round.created, round.updated, round.waiting),
        (5, 1, 4, 0),
        "{round:?}"
    );
    assert_eq!(
        core.assets(brightfield).await,
        ["mac-03", "nas-04", "new-05", "web-01", "ws-02"].map(|name| seeded(name, brightfield))
    );

    // An asset whose device waits again, as one an earlier version of the add-on supplied
    // before its system info came, is left as it is rather than retired.
    let round = addon.run_at(after(10)).await.unwrap();
    assert_eq!(
        (round.devices, round.updated, round.waiting, round.retired),
        (4, 4, 1, 0),
        "{round:?}"
    );
    assert!(core.assets(brightfield).await.iter().all(|a| !a.retired));

    // A serial number of ignored_serials is none, whatever its case: the Mac's has no other.
    let ignoring = Syncer::new(core.addon(), mc.meshcentral(), SYSTEM, any_kind())
        .with_ignored_serials(IgnoredSerials::new(&["hd-seed-0003"]));
    ignoring.run_at(after(31)).await.unwrap();
    let assets = core.assets(brightfield).await;
    assert_eq!(
        assets[0],
        Asset::supplied("mac-03", "Desktop", SEEDED[2].1, brightfield, false)
    );
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn a_device_with_an_agent_has_the_hardware_uuid_of_its_system_info_and_a_local_one_none() {
    let (core, mut mc, brightfield) = covered().await;
    // web-01 was supplied before its hardware UUID, as by an earlier version of the add-on.
    let (_, web, ..) = SEEDED[0];
    let earlier = core
        .addon()
        .supply_asset(&SuppliedAsset {
            reference: format!("{web}@{brightfield}"),
            customer_id: brightfield,
            details: SuppliedDetails {
                kind: "Desktop".into(),
                name: "web-01".into(),
                serial_number: Some("HD-SEED-0001".into()),
                hardware_uuid: None,
                site: None,
            },
        })
        .await
        .unwrap();
    assert!(matches!(earlier, Supplied::Asset { created: true, .. }));
    let offices = mc.group("Brightfield offices", LOCAL_DEVICES).await;
    let pc = mc.local_device_of(&offices, "pc-06", WINDOWS).await;

    let addon = Syncer::new(core.addon(), mc.meshcentral(), SYSTEM, any_kind());
    let round = addon.run_at(after(60)).await.unwrap();
    assert_eq!(
        (round.devices, round.created, round.updated, round.refused),
        (5, 4, 1, 0),
        "{round:?}"
    );
    core.reference(brightfield, &mc.name("Brightfield offices"))
        .await;
    addon.run_at(after(60)).await.unwrap();
    // web-01's in lower case, and ws-02's in upper case, which the core keeps in lower case;
    // nas-04's a placeholder, which the core stores as none; mac-03's system info has none.
    let assets = core.assets(brightfield).await;
    assert_eq!(
        assets,
        [
            seeded("mac-03", brightfield),
            seeded("nas-04", brightfield),
            seeded("new-05", brightfield),
            Asset::supplied("pc-06", "Desktop", &pc, brightfield, false),
            seeded("web-01", brightfield),
            seeded("ws-02", brightfield),
        ]
    );
    // A local device never has system info, and so no hardware UUID.
    assert_eq!(
        (assets[3].name.as_str(), assets[3].hardware_uuid.as_deref()),
        ("pc-06", None)
    );
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn a_device_whose_hardware_uuid_matches_another_add_on_s_asset_is_proposed_as_a_link() {
    let (core, mc, brightfield) = covered().await;
    // The same computer as ws-02, under the name a technician gave it there, without a serial
    // number, and its hardware UUID spelt otherwise.
    let monitoring = core.other_addon("monitoring");
    let supplied = monitoring
        .supply_asset(&SuppliedAsset {
            reference: "host-10452".into(),
            customer_id: brightfield,
            details: SuppliedDetails {
                kind: "Desktop".into(),
                name: "PC-FRONTDESK".into(),
                serial_number: None,
                hardware_uuid: Some("{a7c2e5f1-4b38-4d6a-9e17-c8f03b2d6a54}".into()),
                site: None,
            },
        })
        .await
        .unwrap();
    assert!(matches!(supplied, Supplied::Asset { created: true, .. }));

    // ws-02's first supply, the only one that can propose a link, carries its hardware UUID.
    let addon = Syncer::new(core.addon(), mc.meshcentral(), SYSTEM, any_kind());
    let round = addon.run_at(after(60)).await.unwrap();
    assert_eq!(
        (round.devices, round.created, round.proposed),
        (5, 4, 1),
        "{round:?}"
    );
    let assets = core.assets(brightfield).await;
    let names: Vec<&str> = assets.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(
        names,
        ["PC-FRONTDESK", "mac-03", "nas-04", "new-05", "web-01"]
    );
    let proposals = core
        .get(&format!(
            "/api/customers/{brightfield}/asset-link-proposals"
        ))
        .await;
    let proposals = proposals.as_array().unwrap();
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    let proposal = &proposals[0];
    assert_eq!(proposal["matched_by"], "hardware_uuid", "{proposal}");
    assert_eq!(proposal["asset_name"], "PC-FRONTDESK", "{proposal}");
    assert_eq!(proposal["name"], "ws-02", "{proposal}");
    assert_eq!(
        proposal["hardware_uuid"], "a7c2e5f1-4b38-4d6a-9e17-c8f03b2d6a54",
        "{proposal}"
    );
    assert_eq!(
        proposal["reference"],
        format!("{}@{brightfield}", SEEDED[1].1),
        "{proposal}"
    );
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn losing_device_details_keeps_the_serial_numbers_and_hardware_uuids_supplied_before() {
    let (core, mut mc, brightfield) = covered().await;
    let addon = Syncer::new(core.addon(), mc.meshcentral(), SYSTEM, any_kind());
    addon.run_at(after(60)).await.unwrap();
    let supplied =
        ["mac-03", "nas-04", "new-05", "web-01", "ws-02"].map(|name| seeded(name, brightfield));
    assert_eq!(core.assets(brightfield).await, supplied);

    // MeshCentral then answers getsysinfo as if the devices had no system info.
    mc.seeded_group_rights(0).await;
    let round = addon.run_at(after(60)).await.unwrap();
    assert_eq!(
        (round.devices, round.updated, round.retired, round.refused),
        (5, 5, 0, 0),
        "{round:?}"
    );
    assert_eq!(core.assets(brightfield).await, supplied);
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn a_device_whose_serial_number_matches_another_add_on_s_asset_is_proposed_as_a_link() {
    let (core, mc, brightfield) = covered().await;
    // Without a hardware UUID, as an inventory that has none: the serial number matches.
    let inventory = core.other_addon("inventory");
    let supplied = inventory
        .supply_asset(&SuppliedAsset {
            reference: "inv-0001".into(),
            customer_id: brightfield,
            details: SuppliedDetails {
                kind: "Desktop".into(),
                name: "Web server".into(),
                serial_number: Some("hd-seed-0001".into()),
                hardware_uuid: None,
                site: None,
            },
        })
        .await
        .unwrap();
    assert!(matches!(supplied, Supplied::Asset { created: true, .. }));

    let addon = Syncer::new(core.addon(), mc.meshcentral(), SYSTEM, any_kind());
    let round = addon.run_at(after(60)).await.unwrap();
    assert_eq!(
        (round.devices, round.created, round.proposed),
        (5, 4, 1),
        "{round:?}"
    );
    // No second asset for web-01: the inventory's is proposed instead.
    let assets = core.assets(brightfield).await;
    let names: Vec<&str> = assets.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["Web server", "mac-03", "nas-04", "new-05", "ws-02"]);
    let proposals = core
        .get(&format!(
            "/api/customers/{brightfield}/asset-link-proposals"
        ))
        .await;
    let proposals = proposals.as_array().unwrap();
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    let proposal = &proposals[0];
    assert_eq!(proposal["addon"], ADDON, "{proposal}");
    assert_eq!(proposal["matched_by"], "serial_number", "{proposal}");
    assert_eq!(proposal["asset_name"], "Web server", "{proposal}");
    assert_eq!(proposal["name"], "web-01", "{proposal}");
    assert_eq!(proposal["serial_number"], "HD-SEED-0001", "{proposal}");
    assert_eq!(
        proposal["reference"],
        format!("{}@{brightfield}", SEEDED[0].1),
        "{proposal}"
    );

    // Supplying it again records no second proposal.
    let round = addon.run_at(after(60)).await.unwrap();
    assert_eq!((round.created, round.proposed), (0, 1), "{round:?}");
    mc.clean_up().await;
}
