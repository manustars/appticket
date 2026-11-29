//! The add-on against the MeshCentral in a container and the real core: a device group a customer
//! has as an external reference that the add-on's account no longer sees, because its link to the
//! group was removed or the group deleted, which MeshCentral does not tell apart, retires nothing.
//! It is a conflict in the add-on's state, and none of the customer's assets is retired until its
//! external reference is removed (ADR 0011). Ignored by default, since they need MeshCentral
//! (`HD_TEST_MESHCENTRAL_URL`, `HD_TEST_MESHCENTRAL_CA_FILE`), the test database server
//! (`DATABASE_URL`) and the core's binary (`cargo build -p hd-core`); CI runs them.

mod common;

use common::{Asset, Core, LINUX, LOCAL_DEVICES, SYSTEM, TestMeshCentral, WINDOWS, any_kind};
use hd_meshcentral::sync::{Round, Syncer};
use serde_json::{Value, json};

/// How a covered group goes from the add-on's view.
enum Gone {
    /// The add-on's account is no longer linked to it.
    Unlinked,
    /// It is deleted, its devices with it.
    Deleted,
}

/// Brightfield has two device groups, offices and workshop, whose four devices are its assets;
/// then the offices go from the add-on's view as `gone` says, and a device of the workshop is
/// removed from MeshCentral.
async fn a_covered_group_that_is_gone(gone: Gone) {
    let core = Core::start().await;
    core.asset_kind("Desktop").await;
    let mut mc = TestMeshCentral::connect().await;
    let offices = mc.group("Brightfield offices", LOCAL_DEVICES).await;
    let workshop = mc.group("Brightfield workshop", LOCAL_DEVICES).await;
    let addon = Syncer::new(core.addon(), mc.meshcentral(), SYSTEM, any_kind());
    // Agents pick the customer's external references from the name list a round sent.
    addon.run().await.unwrap();
    let brightfield = core.customer("Brightfield").await;
    let offices_reference = core
        .reference(brightfield, &mc.name("Brightfield offices"))
        .await;
    core.reference(brightfield, &mc.name("Brightfield workshop"))
        .await;
    let pc = mc.local_device_of(&offices, "pc-01", WINDOWS).await;
    let nas = mc.local_device_of(&offices, "nas-02", LINUX).await;
    let printer = mc.local_device_of(&workshop, "prn-03", LINUX).await;
    let scanner = mc.local_device_of(&workshop, "scan-04", LINUX).await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        round,
        Round {
            groups: 2,
            names: 2,
            devices: 4,
            created: 4,
            ..Round::default()
        }
    );
    let asset = |name: &str, node: &str, retired: bool| {
        Asset::supplied(name, "Desktop", node, brightfield, retired)
    };

    match gone {
        Gone::Unlinked => mc.unlink(&offices).await,
        Gone::Deleted => mc.delete_group(&offices).await,
    }
    mc.remove_device(&scanner).await;
    let round = addon.run().await.unwrap();
    // The workshop's printer is still supplied, and no asset of Brightfield is retired: neither
    // those of the offices' devices nor that of the scanner removed meanwhile.
    assert_eq!(
        round,
        Round {
            groups: 1,
            names: 1,
            devices: 1,
            updated: 1,
            unseen: 1,
            ..Round::default()
        }
    );
    assert_eq!(
        core.assets(brightfield).await,
        [
            asset("nas-02", &nas, false),
            asset("pc-01", &pc, false),
            asset("prn-03", &printer, false),
            asset("scan-04", &scanner, false),
        ]
    );
    assert_eq!(
        core.listed(&mc.prefix).await,
        [(mc.name("Brightfield workshop"), None)]
    );
    let group = mc.name("Brightfield offices");
    assert_eq!(
        core.conflicts().await,
        [json!({
            "en": format!(
                "The device group {group}, which Brightfield has as an external reference, is no \
                 longer visible: it was deleted, or the add-on lost access to it. Meanwhile no \
                 asset of Brightfield is retired; if it was deleted, remove its external \
                 reference."
            ),
            "it": format!(
                "Il gruppo di dispositivi {group}, che Brightfield ha come riferimento esterno, \
                 non è più visibile: è stato eliminato, oppure l'add-on non vi ha più accesso. \
                 Nel frattempo nessun asset di Brightfield viene dismesso; se è stato eliminato, \
                 rimuoverne il riferimento esterno."
            ),
        })]
    );

    // Once agents remove the group's external reference, the next round retires the assets of
    // the devices that left the account's view, and the conflict is gone.
    core.remove_reference(offices_reference).await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        round,
        Round {
            groups: 1,
            names: 1,
            devices: 1,
            updated: 1,
            retired: 3,
            ..Round::default()
        }
    );
    assert_eq!(
        core.assets(brightfield).await,
        [
            asset("nas-02", &nas, true),
            asset("pc-01", &pc, true),
            asset("prn-03", &printer, false),
            asset("scan-04", &scanner, true),
        ]
    );
    assert_eq!(core.conflicts().await, Vec::<Value>::new());
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn a_covered_group_the_account_is_no_longer_linked_to_retires_nothing_and_is_a_conflict_until_its_reference_is_removed()
 {
    a_covered_group_that_is_gone(Gone::Unlinked).await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn a_deleted_covered_group_retires_nothing_and_is_a_conflict_until_its_reference_is_removed()
{
    a_covered_group_that_is_gone(Gone::Deleted).await;
}
