//! Services within the customer access (ADR 0012): an agent limited to Brightfield sees every
//! service, but on each only Brightfield among the customers that use it and Brightfield's assets
//! among those it runs on, with a count of the customers that use it made of Brightfield only. They
//! link Brightfield to services and services to Brightfield's assets, while Oakmont's customer and
//! assets are not found.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with};
use crate::catalog;
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// Hosted mail, used by Brightfield and Oakmont and running on a computer of each, and Backup, used
/// by Oakmont only and running on Oakmont's spare computer; Brightfield's spare computer runs none.
/// The help desk's own organization, Northgate, uses both, as it uses every service, a customer
/// like any other for the customer access.
struct SharedServices {
    brightfield: Uuid,
    oakmont: Uuid,
    brightfield_spare: Uuid,
    oakmont_computer: Uuid,
    oakmont_spare: Uuid,
    mail: Uuid,
    backup: Uuid,
}

async fn shared_services(db: &PgPool) -> SharedServices {
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    testing::help_desk(db).await;
    let brightfield_computer = testing::asset(db, brightfield, "Computer", "PC-BF-01").await;
    let brightfield_spare = testing::asset(db, brightfield, "Computer", "PC-BF-02").await;
    let oakmont_computer = testing::asset(db, oakmont, "Computer", "PC-OM-01").await;
    let oakmont_spare = testing::asset(db, oakmont, "Computer", "PC-OM-02").await;
    let mail = catalog::create_service(db, "Hosted mail", "Mailboxes and calendars")
        .await
        .unwrap();
    let backup = catalog::create_service(db, "Backup", "Nightly copies")
        .await
        .unwrap();
    for (service, customer) in [(mail, brightfield), (mail, oakmont), (backup, oakmont)] {
        catalog::use_service(db, service, customer).await.unwrap();
    }
    for (service, asset) in [
        (mail, brightfield_computer),
        (mail, oakmont_computer),
        (backup, oakmont_spare),
    ] {
        catalog::runs_on(db, service, asset, true).await.unwrap();
    }
    SharedServices {
        brightfield,
        oakmont,
        brightfield_spare,
        oakmont_computer,
        oakmont_spare,
        mail,
        backup,
    }
}

/// The names of the objects in `list`, in order.
fn names(list: &Value) -> Vec<&str> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect()
}

/// The service list and a service's page, as each agent reads them: Lena, limited to Brightfield,
/// sees both services, Hosted mail with Brightfield and its computer alone and a count of one, and
/// Backup with nobody and nothing; nothing she reads names Oakmont, its assets or Northgate. Omar,
/// with access to all customers, reads what was read before: Northgate and both customers, a count
/// of three, and both computers. Both get the same fields.
#[sqlx::test]
async fn a_limited_agent_sees_every_service_with_only_their_customers_and_assets(db: PgPool) {
    let services = shared_services(&db).await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![services.brightfield]),
    )
    .await;
    let omar = agent_with(&db, "omar@northgate.test", &[], &CustomerAccess::All).await;

    let lenas = lena.get("/api/services").await;
    assert_eq!(names(&lenas), ["Backup", "Hosted mail"], "{lenas}");
    assert_eq!(lenas[0]["customers"], 0, "{lenas}");
    assert_eq!(lenas[1]["customers"], 1, "{lenas}");
    let omars = omar.get("/api/services").await;
    assert_eq!(names(&omars), ["Backup", "Hosted mail"], "{omars}");
    assert_eq!(omars[0]["customers"], 2, "{omars}");
    assert_eq!(omars[1]["customers"], 3, "{omars}");

    let mail = format!("/api/services/{}", services.mail);
    let lenas = lena.get(&mail).await;
    assert_eq!(lenas["customers"], 1, "{lenas}");
    assert_eq!(names(&lenas["used_by"]), ["Brightfield"], "{lenas}");
    assert_eq!(names(&lenas["runs_on"]), ["PC-BF-01"], "{lenas}");
    let omars = omar.get(&mail).await;
    assert_eq!(omars["customers"], 3, "{omars}");
    assert_eq!(
        names(&omars["used_by"]),
        ["Northgate", "Brightfield", "Oakmont"],
        "{omars}"
    );
    assert_eq!(
        names(&omars["runs_on"]),
        ["PC-BF-01", "PC-OM-01"],
        "{omars}"
    );
    let fields =
        |service: &Value| -> Vec<String> { service.as_object().unwrap().keys().cloned().collect() };
    assert_eq!(fields(&lenas), fields(&omars));

    let backup = lena
        .get(&format!("/api/services/{}", services.backup))
        .await;
    assert_eq!(backup["customers"], 0, "{backup}");
    assert_eq!(backup["used_by"], json!([]), "{backup}");
    assert_eq!(backup["runs_on"], json!([]), "{backup}");

    let read = [
        lena.get("/api/services").await,
        lena.get(&mail).await,
        backup,
    ];
    for json in read {
        let json = json.to_string();
        for hidden in [
            "Oakmont".to_owned(),
            "Northgate".to_owned(),
            "PC-OM".to_owned(),
            services.oakmont.to_string(),
            services.oakmont_computer.to_string(),
            services.oakmont_spare.to_string(),
        ] {
            assert!(!json.contains(&hidden), "{hidden} in {json}");
        }
    }
}

/// A customer's services: Oakmont's are not found for Lena, with the very answer given for a
/// customer that does not exist, whether her role allows managing the catalog or not, while
/// Brightfield's are read with the count made of Brightfield. Omar reads Oakmont's as before, and a
/// customer nobody has as an empty list.
#[sqlx::test]
async fn a_customer_s_services_outside_the_access_are_not_found(db: PgPool) {
    let services = shared_services(&db).await;
    let of = |customer: Uuid| format!("/api/customers/{customer}/services");
    let brightfield_only = CustomerAccess::Only(vec![services.brightfield]);
    for (email, permissions) in [
        ("lena@northgate.test", &[Permission::ManageCatalog][..]),
        ("rita@northgate.test", &[][..]),
    ] {
        let limited = agent_with(&db, email, permissions, &brightfield_only).await;
        let refused = limited.call("GET", &of(services.oakmont), None).await;
        assert_eq!(refused.0, StatusCode::NOT_FOUND, "{email}: {refused:?}");
        assert_eq!(
            refused,
            limited.call("GET", &of(Uuid::new_v4()), None).await,
            "{email}"
        );
        let brightfields = limited.get(&of(services.brightfield)).await;
        assert_eq!(names(&brightfields), ["Hosted mail"], "{brightfields}");
        assert_eq!(brightfields[0]["customers"], 1, "{brightfields}");
    }

    let omar = agent_with(&db, "omar@northgate.test", &[], &CustomerAccess::All).await;
    let oakmonts = omar.get(&of(services.oakmont)).await;
    assert_eq!(names(&oakmonts), ["Backup", "Hosted mail"], "{oakmonts}");
    assert_eq!(oakmonts[0]["customers"], 2, "{oakmonts}");
    assert_eq!(oakmonts[1]["customers"], 3, "{oakmonts}");
    assert_eq!(omar.get(&of(Uuid::new_v4())).await, json!([]));
}

/// The requests that link `customer` to `service` and unlink it, then link the service to `asset`
/// and unlink it, in an order in which each succeeds for an agent who may make it.
fn links(service: Uuid, customer: Uuid, asset: Uuid) -> [(&'static str, String); 4] {
    [
        (
            "PUT",
            format!("/api/services/{service}/customers/{customer}"),
        ),
        (
            "DELETE",
            format!("/api/services/{service}/customers/{customer}"),
        ),
        ("PUT", format!("/api/services/{service}/assets/{asset}")),
        ("DELETE", format!("/api/services/{service}/assets/{asset}")),
    ]
}

/// Linking a customer to a service, or a service to an asset, needs access to that customer: Lena,
/// limited to Brightfield, links Oakmont to Hosted mail and Hosted mail to Oakmont's computer, and
/// unlinks them, with the very answer given for a customer and an asset that do not exist, a "not
/// found" that comes before her role's refusal; nothing changes of Hosted mail. On Brightfield she
/// links Backup to Brightfield and to its spare computer, and reads them on Backup's page, then
/// unlinks them, as Omar, with access to all customers, does on Oakmont, while a role that does not
/// manage the catalog is refused.
#[sqlx::test]
async fn linking_a_service_needs_access_to_the_customer(db: PgPool) {
    let services = shared_services(&db).await;
    let admin = Client::new(&db).await;
    let mail = format!("/api/services/{}", services.mail);
    let before = admin.get(&mail).await;
    let brightfield_only = CustomerAccess::Only(vec![services.brightfield]);
    let manage = [Permission::ManageCatalog];
    for (email, permissions) in [
        ("lena@northgate.test", &manage[..]),
        ("rita@northgate.test", &[][..]),
    ] {
        let limited = agent_with(&db, email, permissions, &brightfield_only).await;
        for ((method, oakmont_uri), (_, missing_uri)) in
            links(services.mail, services.oakmont, services.oakmont_computer)
                .into_iter()
                .zip(links(services.mail, Uuid::new_v4(), Uuid::new_v4()))
        {
            let refused = limited.call(method, &oakmont_uri, None).await;
            assert_eq!(refused.0, StatusCode::NOT_FOUND, "{method} {oakmont_uri}");
            assert_eq!(
                refused,
                limited.call(method, &missing_uri, None).await,
                "{method} {oakmont_uri} by {email}"
            );
            assert!(
                !refused.1.to_string().contains("Oakmont"),
                "{method} {oakmont_uri}: {refused:?}"
            );
        }
    }
    assert_eq!(admin.get(&mail).await, before, "Hosted mail unchanged");

    let rita = agent_with(&db, "rita.b@northgate.test", &[], &brightfield_only).await;
    for (method, uri) in links(
        services.backup,
        services.brightfield,
        services.brightfield_spare,
    ) {
        let (status, json) = rita.call(method, &uri, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {json}");
    }

    let lena = agent_with(&db, "lena.b@northgate.test", &manage, &brightfield_only).await;
    let omar = agent_with(&db, "omar@northgate.test", &manage, &CustomerAccess::All).await;
    let backup = format!("/api/services/{}", services.backup);
    for uri in [
        format!("{backup}/customers/{}", services.brightfield),
        format!("{backup}/assets/{}", services.brightfield_spare),
    ] {
        let (status, json) = lena.call("PUT", &uri, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "PUT {uri}: {json}");
    }
    let linked = lena.get(&backup).await;
    assert_eq!(linked["customers"], 1, "{linked}");
    assert_eq!(names(&linked["used_by"]), ["Brightfield"], "{linked}");
    assert_eq!(names(&linked["runs_on"]), ["PC-BF-02"], "{linked}");
    for (agent, customer, asset) in [
        (&lena, services.brightfield, services.brightfield_spare),
        (&omar, services.oakmont, services.oakmont_computer),
    ] {
        for (method, uri) in links(services.backup, customer, asset) {
            let (status, json) = agent.call(method, &uri, None).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{method} {uri}: {json}");
        }
    }
}
