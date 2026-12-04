//! What the add-on refuses, against the MeshCentral in a container: the domains it does not work
//! on (`paged` with `maxDeviceView`, `keyed` with `loginKey`, in `dev/meshcentral/config.json`),
//! a domain that requires a second factor its account lacks (`twofactor`), and the rights of its
//! account beyond what it needs. None of them makes a failed login, which MeshCentral counts
//! towards blocking the address. Ignored by default, since they need MeshCentral
//! (`HD_TEST_MESHCENTRAL_URL`, `HD_TEST_MESHCENTRAL_CA_FILE`) and, for the round, the test
//! database server (`DATABASE_URL`) and the core's binary; CI runs them.

mod common;

use common::{Core, LOCAL_DEVICES, SYSTEM, TestMeshCentral, on_domain};
use hd_meshcentral::meshcentral::{Error, Unsupported};
use hd_meshcentral::rights::{DEVICE_DETAILS, Excess, Needs};
use hd_meshcentral::sync::{self, Syncer};

#[tokio::test]
#[ignore = "needs the MeshCentral in a container and the test database"]
async fn on_a_domain_with_paging_no_round_runs() {
    let core = Core::start().await;
    let refused = on_domain("paged")
        .connect()
        .await
        .err()
        .expect("paging is refused");
    assert!(
        matches!(refused, Error::Unsupported(Unsupported::Paging { max: 1 })),
        "{refused}"
    );
    assert!(
        refused.to_string().contains("it sets maxDeviceView (1)"),
        "{refused}"
    );

    let round = Syncer::new(core.addon(), on_domain("paged"), SYSTEM, common::any_kind())
        .run()
        .await
        .unwrap_err();
    assert!(
        matches!(
            round.downcast_ref::<Error>(),
            Some(Error::Unsupported(Unsupported::Paging { .. }))
        ),
        "{round:#}"
    );
    // The core got no name list from the add-on.
    let lists = core.get("/api/external-references/names").await;
    assert!(
        !lists
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["addon"] == common::ADDON),
        "{lists}"
    );
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container"]
async fn a_domain_with_a_url_key_is_unsupported() {
    // MeshCentral refuses a session without the key before any login, so this is no failed one.
    let refused = on_domain("keyed")
        .connect()
        .await
        .err()
        .expect("the URL key is refused");
    assert!(
        matches!(refused, Error::Unsupported(Unsupported::UrlKey)),
        "{refused}"
    );
    assert!(
        refused.to_string().contains("it sets loginKey"),
        "{refused}"
    );
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container"]
async fn without_the_second_factor_a_domain_requires_the_add_on_reads_nothing() {
    let mut session = on_domain("twofactor").connect().await.unwrap();
    let refused = session.groups().await.unwrap_err();
    session.close().await;
    assert!(matches!(refused, Error::SecondFactorRequired), "{refused}");
    assert!(
        refused
            .to_string()
            .contains("set up a second factor, such as an authenticator app"),
        "{refused}"
    );
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container"]
async fn set_up_as_the_readme_says_the_account_has_no_right_too_many() {
    let mut mc = TestMeshCentral::connect().await;
    mc.group("Offices", LOCAL_DEVICES).await;
    mc.group("Lab", LOCAL_DEVICES).await;

    let mut session = mc.meshcentral().connect().await.unwrap();
    let read = sync::read(&mut session, Needs::DeviceDetails)
        .await
        .unwrap();
    session.close().await;
    assert_eq!(read.groups.len(), 2);
    assert_eq!(read.excess_rights, []);
    // With remote access off, as by default, nothing is checked of it.
    assert_eq!(read.remote_views, None);
    assert_eq!(read.lacking_remote_access, []);
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container"]
async fn rights_that_only_restrict_are_not_too_many() {
    let mut mc = TestMeshCentral::connect().await;
    // No Terminal and No Files beside Device Details.
    mc.group_with_rights("Offices", LOCAL_DEVICES, DEVICE_DETAILS | 0x200 | 0x400)
        .await;
    // No New Groups and No New Devices.
    mc.give_server_rights(0x40 | 0x1000).await;

    let mut session = mc.meshcentral().connect().await.unwrap();
    assert_eq!(session.account.server_rights, 0x1040);
    let read = sync::read(&mut session, Needs::DeviceDetails)
        .await
        .unwrap();
    session.close().await;
    assert_eq!(read.excess_rights, []);
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container"]
async fn server_rights_and_group_rights_beyond_device_details_are_too_many() {
    let mut mc = TestMeshCentral::connect().await;
    mc.group("Offices", LOCAL_DEVICES).await;
    mc.group_with_rights("Lab", LOCAL_DEVICES, 0xFFFF_FFFF)
        .await;
    mc.group_with_rights("Annex", LOCAL_DEVICES, DEVICE_DETAILS | 0x8)
        .await;
    // All events (0x800): a server right that leaves the control channel open to the account.
    mc.give_server_rights(0x800).await;

    let mut session = mc.meshcentral().connect().await.unwrap();
    let read = sync::read(&mut session, Needs::DeviceDetails)
        .await
        .unwrap();
    session.close().await;
    assert_eq!(
        read.excess_rights,
        [
            Excess::Server { rights: 0x800 },
            Excess::Group {
                group: mc.name("Annex"),
                rights: 0x0010_0008,
                needs: Needs::DeviceDetails,
            },
            Excess::Group {
                group: mc.name("Lab"),
                rights: 0xFFFF_FFFF,
                needs: Needs::DeviceDetails,
            },
        ]
    );
    mc.clean_up().await;
}
