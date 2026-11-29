//! The add-on against the MeshCentral in a container and the real core: a device with an agent is
//! supplied with the serial number its system info gives for its OS, placeholders discarded, a
//! device whose system info has not come yet waits for it up to 30 minutes from its first
//! connection, and a serial number that matches another add-on's asset proposes a link. The
//! devices are those `dev/meshcentral/seed.jq` adds to the test MeshCentral, since only an agent
//! sends system info. Ignored by default, since they need MeshCentral
//! (`HD_TEST_MESHCENTRAL_URL`, `HD_TEST_MESHCENTRAL_CA_FILE`), the test database server
//! (`DATABASE_URL`) and the core's binary (`cargo build -p hd-core`); CI runs them.

mod common;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{
    ADDON, Asset, Core, SEEDED, SEEDED_FIRST_CONNECT, SEEDED_GROUP, SYSTEM, TestMeshCentral,
    any_kind,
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
    let (_, node, serial) = SEEDED.iter().find(|(n, _, _)| *n == name).unwrap();
    let asset = Asset::supplied(name, "Desktop", node, customer, false);
    match serial {
        Some(serial) => asset.with_serial(serial),
        None => asset,
    }
}

/// A core with the kind Desktop, a MeshCentral account that sees the seeded group, and a
/// customer that covers it once a round has listed it.
async fn covered() -> (Core, TestMeshCentral, Uuid) {
    let core = Core::start().await;
    core.asset_kind("Desktop").await;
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
async fn losing_device_details_keeps_the_serial_numbers_supplied_before() {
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
    let inventory = core.other_addon("inventory");
    let supplied = inventory
        .supply_asset(&SuppliedAsset {
            reference: "inv-0001".into(),
            customer_id: brightfield,
            details: SuppliedDetails {
                kind: "Desktop".into(),
                name: "Web server".into(),
                serial_number: Some("hd-seed-0001".into()),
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
