//! The add-on's session on MeshCentral's control channel, against the MeshCentral in a container:
//! signed in with a login token of its own account, over TLS verified against MeshCentral's root,
//! it lists the device groups the account sees and their devices. Ignored by default, since they
//! need MeshCentral (`HD_TEST_MESHCENTRAL_URL`, `HD_TEST_MESHCENTRAL_CA_FILE`); CI runs them.

mod common;

use std::time::Duration;

use common::{LOCAL_DEVICES, TestMeshCentral, meshcentral_url};
use hd_meshcentral::meshcentral::{Error, LoginToken, MeshCentral};

#[tokio::test]
#[ignore = "needs the MeshCentral in a container"]
async fn a_login_token_lists_the_groups_its_account_is_linked_to_and_their_devices() {
    let mut mc = TestMeshCentral::connect().await;
    let offices = mc.group("Offices", LOCAL_DEVICES).await;
    mc.local_device(&offices, "nas-01").await;
    mc.local_device(&offices, "printer-02").await;
    mc.hidden_group("Not linked", LOCAL_DEVICES).await;

    let mut session = mc.meshcentral().connect().await.unwrap();
    assert_eq!(session.account.name, mc.account);
    let groups = session.groups().await.unwrap();
    let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, [mc.name("Offices")]);
    assert_eq!(groups[0].id, offices);
    let mut devices: Vec<String> = session
        .devices(&offices)
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.name)
        .collect();
    devices.sort();
    assert_eq!(devices, ["nas-01", "printer-02"]);
    session.close().await;
    mc.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container"]
async fn a_wrong_login_token_is_refused_with_meshcentral_s_reason() {
    // One refused login: MeshCentral blocks an address after ten in ten minutes.
    let login = LoginToken {
        user: "~t:NotAToken0000000".into(),
        password: "not-the-password".into(),
    };
    let refused = MeshCentral::new(
        &meshcentral_url(),
        Some(&common::ca_file()),
        login,
        Duration::from_secs(30),
    )
    .unwrap()
    .connect()
    .await
    .err()
    .expect("a wrong login token is refused");
    match &refused {
        Error::Refused { cause, .. } => assert_eq!(cause, "noauth"),
        other => panic!("refused otherwise: {other}"),
    }
    // What to fix is in what the add-on logs.
    let said = refused.to_string();
    assert!(
        said.starts_with("MeshCentral refused the login token (noauth: noauth-2d): it is wrong"),
        "{said}"
    );
    assert!(
        said.ends_with(
            "Make a new login token of the add-on's account and give its user and password in \
             HD_MESHCENTRAL_LOGIN_TOKEN_USER and HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD"
        ),
        "{said}"
    );
}

#[tokio::test]
#[ignore = "needs the MeshCentral in a container"]
async fn without_its_root_meshcentral_s_own_certificate_is_not_trusted() {
    let mc = TestMeshCentral::connect().await;
    let public_roots_only = MeshCentral::new(
        &meshcentral_url(),
        None,
        mc.login.clone(),
        Duration::from_secs(30),
    )
    .unwrap();
    let refused = public_roots_only
        .connect()
        .await
        .err()
        .expect("a certificate of MeshCentral's own root is not trusted by the public roots");
    assert!(
        matches!(refused, Error::Connection(_)) && refused.to_string().contains("TLS"),
        "{refused}"
    );
    mc.clean_up().await;
}
