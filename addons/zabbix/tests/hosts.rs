//! The add-on against the Zabbix in containers and the real core: host groups become the name list
//! agents pick external references from, and the hosts of the groups customers have become their
//! assets. Ignored by default, since they need Zabbix (`HD_TEST_ZABBIX_URL`), the test database
//! server (`DATABASE_URL`) and the core's binary (`cargo build -p hd-core`); CI runs them.

mod common;

use common::{ADDON, Core, TestZabbix};
use hd_zabbix::kinds::{KindMapping, Kinds, Match};
use hd_zabbix::sync::Round;
use hd_zabbix::zabbix::WMI_HARDWARE_UUID_ITEM;
use serde_json::{Value, json};

fn kinds(template: &str) -> Kinds {
    Kinds {
        mappings: vec![
            KindMapping {
                matches: Match::Template(template.into()),
                kind: "Server".into(),
            },
            KindMapping {
                matches: Match::Tag {
                    name: "device".into(),
                    value: Some("printer".into()),
                },
                kind: "Printer".into(),
            },
        ],
        default: "Network device".into(),
    }
}

/// The names of the test's own groups in the add-on's name list, with the one each is nested in.
async fn listed(core: &Core, prefix: &str) -> Vec<(String, Option<String>)> {
    let lists = core.get("/api/external-references/names").await;
    let list = lists
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["addon"] == ADDON)
        .unwrap_or_else(|| panic!("no list of {ADDON} in {lists}"));
    assert_eq!(list["system"], "Zabbix");
    list["names"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["name"].as_str().unwrap().starts_with(prefix))
        .map(|n| {
            (
                n["name"].as_str().unwrap().to_owned(),
                n["parent"].as_str().map(str::to_owned),
            )
        })
        .collect()
}

#[tokio::test]
#[ignore = "needs the Zabbix in containers and the test database"]
async fn the_hosts_of_a_mapped_group_and_its_subgroups_become_assets_of_the_customer() {
    let core = Core::start().await;
    let mut zabbix = TestZabbix::connect().await;
    let brightfield = core.customer("Brightfield").await;
    let harbor = core.customer("Harbor Lane").await;
    let old_quay = core.customer("Old Quay").await;
    let bf = zabbix.group("Brightfield").await;
    let offices = zabbix.group("Brightfield/Offices").await;
    // Brightfield/Docks does not exist: Crane is nested in Brightfield.
    let crane = zabbix.group("Brightfield/Docks/Crane").await;
    let archive = zabbix.group("Brightfield/Archive").await;
    let unclaimed = zabbix.group("Unclaimed").await;
    let template = zabbix.template("Linux servers").await;
    let srv = zabbix
        .host(
            "srv-01",
            &[&offices],
            json!({"name": format!("{} SRV-01", zabbix.prefix),
                   "templates": [{"templateid": template}],
                   "inventory_mode": 0, "inventory": {"serialno_a": "SN-0042"}}),
        )
        .await;
    let printer = zabbix
        .host(
            "printer-02",
            &[&bf],
            json!({"tags": [{"tag": "device", "value": "printer"}], "inventory_mode": -1}),
        )
        .await;
    let crane_host = zabbix.host("crane-03", &[&crane], json!({})).await;
    zabbix.host("archive-04", &[&archive], json!({})).await;
    zabbix.host("lab-05", &[&unclaimed], json!({})).await;
    let addon = zabbix.addon(&core, kinds(&zabbix.name("Linux servers")));

    // The first round lists the groups; no customer has one yet, so nothing is imported.
    let round = addon.run().await.unwrap();
    assert_eq!((round.hosts, round.refused), (0, 0), "{round:?}");
    let p = |name: &str| zabbix.name(name);
    assert_eq!(
        listed(&core, &zabbix.prefix).await,
        [
            (p("Brightfield"), None),
            (p("Brightfield/Archive"), Some(p("Brightfield"))),
            (p("Brightfield/Docks/Crane"), Some(p("Brightfield"))),
            (p("Brightfield/Offices"), Some(p("Brightfield"))),
            (p("Unclaimed"), None),
        ]
    );

    // Agents pick the groups from the list.
    core.reference(brightfield, &p("Brightfield")).await;
    core.reference(harbor, &p("Brightfield/Docks/Crane")).await;
    core.reference(old_quay, &p("Brightfield/Archive")).await;
    let (status, json) = core
        .call("POST", &format!("/api/customers/{old_quay}/offboard"), None)
        .await;
    assert!(status.is_success(), "{json}");

    let round = addon.run().await.unwrap();
    assert_eq!(
        round,
        Round {
            names: round.names,
            hosts: 3,
            created: 3,
            ..Round::default()
        }
    );
    let zabbix_asset = |name: &str, kind: &str, serial: Option<&str>| {
        (
            name.to_owned(),
            kind.to_owned(),
            serial.map(str::to_owned),
            Some(ADDON.to_owned()),
            false,
        )
    };
    assert_eq!(
        core.assets(brightfield).await,
        [
            zabbix_asset(&p("SRV-01"), "Server", Some("SN-0042")),
            zabbix_asset(&format!("{}-printer-02", zabbix.prefix), "Printer", None),
        ]
    );
    assert_eq!(
        core.assets(harbor).await,
        [zabbix_asset(
            &format!("{}-crane-03", zabbix.prefix),
            "Network device",
            None
        )]
    );
    // An offboarded customer's group, inside Brightfield's, is imported for neither.
    assert_eq!(core.assets(old_quay).await, []);
    // The group no customer has shows in the add-on's state, and the round gave the core the name
    // agents read for the add-on.
    let state = core.state().await;
    assert_eq!(state["display_name"], "Zabbix");
    let uncovered: Vec<&Value> = state["names"]["uncovered"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["name"].as_str().unwrap().starts_with(&zabbix.prefix))
        .collect();
    assert_eq!(
        uncovered,
        [&json!({"name": p("Unclaimed"), "parent": null, "depth": 0})]
    );
    assert_eq!(state["conflicts"]["conflicts"], json!([]));

    // Sent again, nothing changes.
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.created, round.updated, round.retired),
        (0, 3, 0),
        "{round:?}"
    );
    assert_eq!(core.assets(brightfield).await.len(), 2);

    // Renamed, given another serial number, another tag or a template, a host updates its asset.
    zabbix
        .update_host(
            &srv,
            json!({"name": p("SRV-01 primary"), "inventory": {"serialno_a": "SN-0043"}}),
        )
        .await;
    zabbix
        .update_host(
            &printer,
            json!({"tags": [{"tag": "device", "value": "scanner"}]}),
        )
        .await;
    zabbix
        .update_host(
            &crane_host,
            json!({"templates": [{"templateid": template}]}),
        )
        .await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.created, round.updated, round.refused),
        (0, 3, 0),
        "{round:?}"
    );
    assert_eq!(
        core.assets(brightfield).await,
        [
            zabbix_asset(&p("SRV-01 primary"), "Server", Some("SN-0043")),
            zabbix_asset(
                &format!("{}-printer-02", zabbix.prefix),
                "Network device",
                None
            ),
        ]
    );
    assert_eq!(
        core.assets(harbor).await,
        [zabbix_asset(
            &format!("{}-crane-03", zabbix.prefix),
            "Server",
            None
        )]
    );
    zabbix.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the Zabbix in containers and the test database"]
async fn a_host_two_customers_cover_is_a_conflict_left_as_it_is_and_hosts_that_leave_are_retired() {
    let core = Core::start().await;
    let mut zabbix = TestZabbix::connect().await;
    let brightfield = core.customer("Brightfield").await;
    let harbor = core.customer("Harbor Lane").await;
    let bf = zabbix.group("Brightfield").await;
    let lab = zabbix.group("Brightfield Lab").await;
    let hl = zabbix.group("Harbor Lane").await;
    let shared = zabbix.host("db-01", &[&bf], json!({})).await;
    let moving = zabbix.host("web-02", &[&bf], json!({})).await;
    let removed = zabbix.host("app-03", &[&bf], json!({})).await;
    zabbix.host("bench-04", &[&lab], json!({})).await;
    let addon = zabbix.addon(&core, kinds("none"));
    addon.run().await.unwrap();
    core.reference(brightfield, &zabbix.name("Brightfield"))
        .await;
    let lab_reference = core
        .reference(brightfield, &zabbix.name("Brightfield Lab"))
        .await;
    core.reference(harbor, &zabbix.name("Harbor Lane")).await;
    let round = addon.run().await.unwrap();
    assert_eq!(round.created, 4, "{round:?}");

    // db-01 joins a group of Harbor Lane's too, and is renamed meanwhile; web-02 moves there,
    // app-03 leaves Zabbix and Brightfield no longer has the lab.
    zabbix.move_host(&shared, &[&bf, &hl]).await;
    zabbix
        .update_host(&shared, json!({"name": zabbix.name("DB-01 primary")}))
        .await;
    zabbix.move_host(&moving, &[&hl]).await;
    zabbix.delete_host(&removed).await;
    let (status, json) = core
        .call(
            "DELETE",
            &format!("/api/external-references/{lab_reference}"),
            None,
        )
        .await;
    assert!(status.is_success(), "{json}");

    let round = addon.run().await.unwrap();
    assert_eq!(
        (
            round.hosts,
            round.created,
            round.retired,
            round.conflicts,
            round.refused
        ),
        (1, 1, 3, 1, 0),
        "{round:?}"
    );
    let named = |host: &str| format!("{}-{host}", zabbix.prefix);
    let asset = |host: &str, retired: bool| {
        (
            named(host),
            "Network device".to_owned(),
            None,
            Some(ADDON.to_owned()),
            retired,
        )
    };
    // The host in conflict keeps its asset as it was: neither updated nor retired.
    assert_eq!(
        core.assets(brightfield).await,
        [
            asset("app-03", true),
            asset("bench-04", true),
            asset("db-01", false),
            asset("web-02", true),
        ]
    );
    assert_eq!(core.assets(harbor).await, [asset("web-02", false)]);
    let state = core.state().await;
    assert_eq!(
        state["conflicts"]["conflicts"],
        json!([{"sentence": {
            "en": format!(
                "The host {} is in host groups of different customers: {} (Brightfield), {} \
                 (Harbor Lane). It is neither imported nor updated: leave it in the groups of \
                 one customer.",
                zabbix.name("DB-01 primary"), zabbix.name("Brightfield"),
                zabbix.name("Harbor Lane")
            ),
            "it": format!(
                "L'host {} è in gruppi di host di clienti diversi: {} (Brightfield), {} \
                 (Harbor Lane). Non viene né importato né aggiornato: lasciarlo nei gruppi di \
                 un solo cliente.",
                zabbix.name("DB-01 primary"), zabbix.name("Brightfield"),
                zabbix.name("Harbor Lane")
            ),
        }}])
    );

    // Back in one customer's groups, the host's asset is updated and the conflict goes.
    zabbix.move_host(&shared, &[&bf]).await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.updated, round.conflicts, round.refused),
        (2, 0, 0),
        "{round:?}"
    );
    let mut renamed = asset("db-01", false);
    renamed.0 = zabbix.name("DB-01 primary");
    assert!(core.assets(brightfield).await.contains(&renamed));
    assert_eq!(core.state().await["conflicts"]["conflicts"], json!([]));
    zabbix.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the Zabbix in containers and the test database"]
async fn a_host_matching_an_asset_the_customer_has_is_proposed_as_that_asset() {
    let core = Core::start().await;
    let mut zabbix = TestZabbix::connect().await;
    let brightfield = core.customer("Brightfield").await;
    let laptop = core.asset_kind("Laptop").await;
    let by_hand = |name: &str, serial: Option<&str>| json!({"kind_id": laptop, "name": name, "serial_number": serial});
    let assets = format!("/api/customers/{brightfield}/assets");
    let entered = core
        .create(&assets, by_hand("PC-0077", Some("SN-0077")))
        .await;
    let nas_entered = core
        .create(&assets, by_hand(&zabbix.name("NAS"), None))
        .await;
    let bf = zabbix.group("Brightfield").await;
    let by_serial = zabbix
        .host(
            "pc-77",
            &[&bf],
            json!({"inventory_mode": 0, "inventory": {"serialno_a": "sn-0077"}}),
        )
        .await;
    let nas = zabbix
        .host("nas", &[&bf], json!({"name": zabbix.name("nas")}))
        .await;
    let addon = zabbix.addon(&core, kinds("none"));
    addon.run().await.unwrap();
    core.reference(brightfield, &zabbix.name("Brightfield"))
        .await;

    for _ in 0..2 {
        let round = addon.run().await.unwrap();
        assert_eq!((round.created, round.proposed), (0, 2), "{round:?}");
    }
    let proposals = core
        .get(&format!(
            "/api/customers/{brightfield}/asset-link-proposals"
        ))
        .await;
    let mut matched: Vec<(String, String)> = proposals
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            assert_eq!(p["addon"], ADDON);
            (
                p["asset_name"].as_str().unwrap().to_owned(),
                p["matched_by"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    matched.sort();
    assert_eq!(
        matched,
        [
            ("PC-0077".to_owned(), "serial_number".to_owned()),
            (zabbix.name("NAS"), "name".to_owned()),
        ]
    );
    assert_eq!(core.assets(brightfield).await.len(), 2, "no second asset");

    // Accepted, the add-on is linked to the asset and leaves it as it is; once the host leaves
    // Zabbix, it unlinks itself and the asset stays.
    let proposal = proposals
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["asset_name"] == "PC-0077")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, json) = core
        .call(
            "POST",
            &format!("/api/asset-link-proposals/{proposal}/accept"),
            None,
        )
        .await;
    assert!(status.is_success(), "{json}");
    let round = addon.run().await.unwrap();
    assert_eq!((round.proposed, round.refused), (1, 0), "{round:?}");
    let linked = |assets: &Value| -> Vec<String> {
        assets
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == json!(entered))
            .unwrap()["linked_addons"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["addon"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    assert_eq!(linked(&core.get(&assets).await), [ADDON]);

    zabbix.delete_host(&by_serial).await;
    let round = addon.run().await.unwrap();
    assert_eq!((round.unlinked, round.retired), (1, 0), "{round:?}");
    let after = core.get(&assets).await;
    assert!(linked(&after).is_empty(), "{after}");
    assert!(
        core.assets(brightfield).await.iter().all(|a| !a.4),
        "nothing retired"
    );

    // An asset the add-on is linked to that its source retires: the add-on unlinks itself,
    // without writes the core refuses, and supplies the host as an asset of its own.
    let printer = core
        .create(&assets, by_hand(&zabbix.name("PRN"), None))
        .await;
    zabbix
        .host("prn", &[&bf], json!({"name": zabbix.name("prn")}))
        .await;
    let round = addon.run().await.unwrap();
    assert_eq!(round.proposed, 2, "the NAS and the printer: {round:?}");
    let open = core
        .get(&format!(
            "/api/customers/{brightfield}/asset-link-proposals"
        ))
        .await;
    for proposal in open.as_array().unwrap() {
        let id = proposal["id"].as_str().unwrap();
        let (status, json) = core
            .call(
                "POST",
                &format!("/api/asset-link-proposals/{id}/accept"),
                None,
            )
            .await;
        assert!(status.is_success(), "{json}");
    }
    let round = addon.run().await.unwrap();
    assert_eq!((round.proposed, round.refused), (0, 0), "{round:?}");
    let retire = |asset: uuid::Uuid| {
        let core = &core;
        async move {
            let (status, json) = core
                .call("POST", &format!("/api/assets/{asset}/retire"), None)
                .await;
            assert!(status.is_success(), "{json}");
        }
    };

    // Retired after a restart: the add-on does not know it was linked to it.
    retire(printer).await;
    let restarted = zabbix.addon(&core, kinds("none"));
    let round = restarted.run().await.unwrap();
    assert_eq!(
        (round.unlinked, round.created, round.refused),
        (1, 0, 0),
        "{round:?}"
    );
    // Retired while the add-on runs, with the host renamed meanwhile, which a linked add-on
    // could not send.
    retire(nas_entered).await;
    zabbix
        .update_host(&nas, json!({"name": zabbix.name("nas-2")}))
        .await;
    let round = restarted.run().await.unwrap();
    assert_eq!(
        (round.unlinked, round.created, round.refused),
        (1, 1, 0),
        "{round:?}"
    );
    let round = restarted.run().await.unwrap();
    assert_eq!((round.created, round.refused), (1, 0), "{round:?}");
    let round = restarted.run().await.unwrap();
    assert_eq!(
        (round.created, round.unlinked, round.refused),
        (0, 0, 0),
        "{round:?}"
    );
    let own: Vec<String> = core
        .assets(brightfield)
        .await
        .into_iter()
        .filter(|a| a.3.as_deref() == Some(ADDON) && !a.4)
        .map(|a| a.0)
        .collect();
    assert_eq!(own, [zabbix.name("nas-2"), zabbix.name("prn")]);
    zabbix.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the Zabbix in containers and the test database"]
async fn a_host_agents_linked_by_hand_into_an_asset_the_customer_had_is_left_as_it_is() {
    let core = Core::start().await;
    let mut zabbix = TestZabbix::connect().await;
    let brightfield = core.customer("Brightfield").await;
    // The customer's front desk computer, entered by hand under another name than the host's: no
    // key matches, and the add-on supplies the host as an asset of its own.
    let laptop = core.asset_kind("Laptop").await;
    let entered = core
        .create(
            &format!("/api/customers/{brightfield}/assets"),
            json!({"kind_id": laptop, "name": "WIN-3K2F8QJ1"}),
        )
        .await;
    let bf = zabbix.group("Brightfield").await;
    let host = zabbix
        .host(
            "frontdesk",
            &[&bf],
            json!({"name": zabbix.name("PC-FRONTDESK")}),
        )
        .await;
    let addon = zabbix.addon(&core, kinds("none"));
    addon.run().await.unwrap();
    core.reference(brightfield, &zabbix.name("Brightfield"))
        .await;
    let round = addon.run().await.unwrap();
    assert_eq!((round.created, round.proposed), (1, 0), "{round:?}");
    let own = active(&core, brightfield)
        .await
        .into_iter()
        .find(|a| a.1 == zabbix.name("PC-FRONTDESK"))
        .unwrap()
        .0;

    // An agent links the host's asset into the computer: the add-on is linked to the computer
    // with the host's reference, and its own asset is retired without it.
    let (status, answer) = core
        .call(
            "POST",
            &format!("/api/assets/{own}/link-into"),
            Some(json!({"asset_id": entered})),
        )
        .await;
    assert!(status.is_success(), "{answer}");
    let computer = format!("/api/assets/{entered}");
    let linked = core.get(&computer).await["linked_addons"].clone();
    assert_eq!(linked.as_array().unwrap().len(), 1, "{linked}");
    assert_eq!(linked[0]["addon"], ADDON);

    // Its next rounds leave the computer as it is under its other name, create no second asset,
    // bring back none, and report no conflict.
    for _ in 0..2 {
        let round = addon.run().await.unwrap();
        assert_eq!(
            (
                round.hosts,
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
    assert_eq!(
        active(&core, brightfield).await,
        [(entered.to_string(), "WIN-3K2F8QJ1".to_owned(), None)]
    );
    assert_eq!(core.state().await["conflicts"]["conflicts"], json!([]));

    // Gone from Zabbix, the host's add-on unlinks itself, and the computer stays.
    zabbix.delete_host(&host).await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.unlinked, round.retired, round.created, round.refused),
        (1, 0, 0, 0),
        "{round:?}"
    );
    assert_eq!(core.get(&computer).await["linked_addons"], json!([]));
    assert_eq!(
        active(&core, brightfield).await,
        [(entered.to_string(), "WIN-3K2F8QJ1".to_owned(), None)]
    );
    zabbix.clean_up().await;
}

/// The customer's active assets, as `(id, name, holder's id)`, by name.
async fn active(core: &Core, customer: uuid::Uuid) -> Vec<(String, String, Option<String>)> {
    let assets = core.get(&format!("/api/customers/{customer}/assets")).await;
    let mut listed: Vec<_> = assets
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["retired_at"].is_null())
        .map(|a| {
            (
                a["id"].as_str().unwrap().to_owned(),
                a["name"].as_str().unwrap().to_owned(),
                a["holder"]["id"].as_str().map(str::to_owned),
            )
        })
        .collect();
    listed.sort_by(|a, b| a.1.cmp(&b.1));
    listed
}

/// The English sentences of the add-on's conflicts.
async fn conflicts_in_english(core: &Core) -> Vec<String> {
    core.state().await["conflicts"]["conflicts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["sentence"]["en"].as_str().unwrap().to_owned())
        .collect()
}

fn unseen_sentence(group: &str, customer: &str) -> String {
    format!(
        "The host group {group}, which {customer} has as an external reference, is no longer \
         visible: it was deleted, or the add-on lost access to it. Meanwhile no asset of \
         {customer} is retired; if it was deleted, remove its external reference."
    )
}

#[tokio::test]
#[ignore = "needs the Zabbix in containers and the test database"]
async fn a_group_the_addon_can_no_longer_read_retires_nothing_of_its_customer_until_its_reference_goes()
 {
    let core = Core::start().await;
    let mut zabbix = TestZabbix::connect().await;
    let brightfield = core.customer("Brightfield").await;
    let harbor = core.customer("Harbor Lane").await;
    let bf = zabbix.group("Brightfield").await;
    let offices = zabbix.group("Brightfield/Offices").await;
    let hl = zabbix.group("Harbor Lane").await;
    zabbix.host("srv-01", &[&offices], json!({})).await;
    zabbix.host("pc-02", &[&bf], json!({})).await;
    let leaving = zabbix.host("pc-03", &[&bf], json!({})).await;
    let crane = zabbix.host("crane-04", &[&hl], json!({})).await;
    // The add-on's own user, of the type User, reading the customers' groups alone.
    let role = zabbix
        .role_of_type(
            "Catalog reader",
            1,
            json!({"api.access": 1, "api.mode": 1, "api": ["hostgroup.get", "host.get"]}),
        )
        .await;
    let read = |groups: &[&str]| -> Value {
        groups
            .iter()
            .map(|g| json!({"id": g, "permission": 2}))
            .collect()
    };
    let readers = zabbix
        .user_group("Catalog readers", read(&[&bf, &offices, &hl]))
        .await;
    let user = zabbix
        .user(
            "catalog",
            json!({"roleid": role, "usrgrps": [{"usrgrpid": readers}]}),
        )
        .await;
    let token = zabbix.token_of(&user).await;
    // Its role does not allow item.get: the hardware UUIDs are not read, as with
    // `assets.hardware_uuid_items = []`.
    let addon = zabbix
        .addon_with(&token, &core, kinds("none"))
        .with_hardware_uuid_items(vec![]);
    addon.run().await.unwrap();
    core.reference(brightfield, &zabbix.name("Brightfield"))
        .await;
    let offices_reference = core
        .reference(brightfield, &zabbix.name("Brightfield/Offices"))
        .await;
    core.reference(harbor, &zabbix.name("Harbor Lane")).await;
    let round = addon.run().await.unwrap();
    assert_eq!((round.created, round.unseen), (4, 0), "{round:?}");
    let prefix = zabbix.prefix.clone();
    let named = |host: &str| format!("{prefix}-{host}");
    let names = |assets: Vec<(String, String, Option<String>)>| -> Vec<String> {
        assets.into_iter().map(|a| a.1).collect()
    };

    // The user loses read access to Brightfield's offices; meanwhile pc-03 and Harbor Lane's
    // crane-04 leave Zabbix.
    zabbix.set_rights(&readers, read(&[&bf, &hl])).await;
    let as_addon = hd_zabbix::zabbix::Zabbix::new(
        &common::zabbix_url(),
        &token,
        std::time::Duration::from_secs(30),
    )
    .unwrap();
    let started = std::time::Instant::now();
    while as_addon
        .host_groups()
        .await
        .unwrap()
        .iter()
        .any(|g| g.id == offices)
    {
        assert!(started.elapsed() < std::time::Duration::from_secs(60));
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    zabbix.delete_host(&leaving).await;
    zabbix.delete_host(&crane).await;

    let round = addon.run().await.unwrap();
    assert_eq!(
        (
            round.hosts,
            round.updated,
            round.retired,
            round.unseen,
            round.refused
        ),
        (1, 1, 1, 1, 0),
        "{round:?}"
    );
    // Brightfield's assets stay active, those of hosts it no longer reads and gone hosts alike;
    // Harbor Lane's gone host is retired as before.
    assert_eq!(
        names(active(&core, brightfield).await),
        [named("pc-02"), named("pc-03"), named("srv-01")]
    );
    assert_eq!(names(active(&core, harbor).await), Vec::<String>::new());
    let state = core.state().await;
    assert_eq!(
        state["conflicts"]["conflicts"],
        json!([{"sentence": {
            "en": unseen_sentence(&zabbix.name("Brightfield/Offices"), "Brightfield"),
            "it": format!(
                "Il gruppo di host {}, che Brightfield ha come riferimento esterno, non è più \
                 visibile: è stato eliminato, oppure l'add-on non vi ha più accesso. Nel \
                 frattempo nessun asset di Brightfield viene dismesso; se è stato eliminato, \
                 rimuoverne il riferimento esterno.",
                zabbix.name("Brightfield/Offices")
            ),
        }}])
    );

    // Once the external reference is removed, what the add-on no longer sees is retired.
    let (status, json) = core
        .call(
            "DELETE",
            &format!("/api/external-references/{offices_reference}"),
            None,
        )
        .await;
    assert!(status.is_success(), "{json}");
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.updated, round.retired, round.unseen, round.refused),
        (1, 2, 0, 0),
        "{round:?}"
    );
    assert_eq!(names(active(&core, brightfield).await), [named("pc-02")]);
    assert_eq!(conflicts_in_english(&core).await, Vec::<String>::new());
    zabbix.clean_up().await;
}

#[tokio::test]
#[ignore = "needs the Zabbix in containers and the test database"]
async fn a_renamed_group_keeps_its_assets_and_their_holders_once_an_agent_picks_the_new_name() {
    let core = Core::start().await;
    let mut zabbix = TestZabbix::connect().await;
    let brightfield = core.customer("Brightfield").await;
    let kind = core.asset_kind("Network device").await;
    let (status, json) = core
        .call(
            "POST",
            &format!("/api/customers/{brightfield}/requesters"),
            Some(json!({"email": "ada@brightfield.test", "name": "Ada"})),
        )
        .await;
    assert!(status.is_success(), "{json}");
    let ada = json["id"].as_str().unwrap().to_owned();
    let bf = zabbix.group("Brightfield").await;
    zabbix.host("srv-01", &[&bf], json!({})).await;
    zabbix.host("pc-02", &[&bf], json!({})).await;
    let addon = zabbix.addon(&core, kinds("none"));
    addon.run().await.unwrap();
    let old_reference = core
        .reference(brightfield, &zabbix.name("Brightfield"))
        .await;
    let round = addon.run().await.unwrap();
    assert_eq!(round.created, 2, "{round:?}");
    // An agent gives srv-01's asset a holder.
    let before = active(&core, brightfield).await;
    let named = |host: &str| format!("{}-{host}", zabbix.prefix);
    let srv = before.iter().find(|a| a.1 == named("srv-01")).unwrap();
    let path = format!("/api/assets/{}", srv.0);
    let (status, json) = core
        .call(
            "PUT",
            &path,
            Some(json!({"kind_id": kind, "name": srv.1, "serial_number": null, "holder_id": ada})),
        )
        .await;
    assert!(status.is_success(), "PUT {path}: {json}");
    let held = active(&core, brightfield).await;
    assert_eq!(
        held.iter().map(|a| a.2.clone()).collect::<Vec<_>>(),
        [None, Some(ada.clone())],
        "pc-02 and srv-01: {held:?}"
    );

    // Renamed, the group is no longer seen under its old name, and nothing is retired.
    zabbix.rename_group(&bf, "Brightfield HQ").await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.hosts, round.retired, round.unseen, round.refused),
        (0, 0, 1, 0),
        "{round:?}"
    );
    assert_eq!(active(&core, brightfield).await, held);
    assert_eq!(
        conflicts_in_english(&core).await,
        [unseen_sentence(&zabbix.name("Brightfield"), "Brightfield")]
    );

    // An agent picks the new name: the add-on supplies the same assets under it.
    core.reference(brightfield, &zabbix.name("Brightfield HQ"))
        .await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        (
            round.hosts,
            round.created,
            round.updated,
            round.retired,
            round.unseen
        ),
        (2, 0, 2, 0, 1),
        "{round:?}"
    );
    assert_eq!(active(&core, brightfield).await, held);

    // And removes the old one: the conflict goes, and the assets stay, holders included.
    let (status, json) = core
        .call(
            "DELETE",
            &format!("/api/external-references/{old_reference}"),
            None,
        )
        .await;
    assert!(status.is_success(), "{json}");
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.updated, round.retired, round.unseen, round.refused),
        (2, 0, 0, 0),
        "{round:?}"
    );
    assert_eq!(active(&core, brightfield).await, held);
    assert_eq!(conflicts_in_english(&core).await, Vec::<String>::new());
    zabbix.clean_up().await;
}

/// The item a Windows agent answers is a trapper item here, under the same key, whose value the
/// test pushes as the agent would send it.
#[tokio::test]
#[ignore = "needs the Zabbix in containers and the test database"]
async fn a_host_s_hardware_uuid_is_the_value_of_its_item_under_the_configured_key() {
    let core = Core::start().await;
    let mut zabbix = TestZabbix::connect().await;
    let brightfield = core.customer("Brightfield").await;
    let bf = zabbix.group("Brightfield").await;
    let frontdesk = zabbix.host("pc-frontdesk", &[&bf], json!({})).await;
    zabbix.host("printer-03", &[&bf], json!({})).await;
    core.reference(brightfield, &zabbix.name("Brightfield"))
        .await;
    // By default, the key of the WMI query.
    let addon = zabbix.addon(&core, kinds("none"));
    let round = addon.run().await.unwrap();
    assert_eq!((round.created, round.refused), (2, 0), "{round:?}");
    let pc = zabbix.host_name("pc-frontdesk");
    let printer = zabbix.host_name("printer-03");
    let without = vec![(pc.clone(), None), (printer.clone(), None)];
    assert_eq!(core.hardware_uuids(brightfield).await, without);

    // The item, with no value yet: still none.
    let item = zabbix
        .item(
            &frontdesk,
            "Hardware UUID",
            json!({"key_": WMI_HARDWARE_UUID_ITEM, "type": 2, "value_type": 4}),
        )
        .await;
    let round = addon.run().await.unwrap();
    assert_eq!((round.updated, round.refused), (2, 0), "{round:?}");
    assert_eq!(core.hardware_uuids(brightfield).await, without);

    // Its value, as Windows reports it: the asset supplied before gets it, as the core keeps it;
    // the printer, without the item, has none.
    zabbix
        .push_latest(&item, "9B2E4F71-3C8D-4A06-B5E2-7D1F0A6C4E93")
        .await;
    let round = addon.run().await.unwrap();
    assert_eq!(
        (round.created, round.updated, round.refused),
        (0, 2, 0),
        "{round:?}"
    );
    let with = vec![
        (
            pc.clone(),
            Some("9b2e4f71-3c8d-4a06-b5e2-7d1f0a6c4e93".to_owned()),
        ),
        (printer.clone(), None),
    ];
    assert_eq!(core.hardware_uuids(brightfield).await, with);

    // Read from an item of the host without a value, as Zabbix answers one whose value is older
    // than its Max history display period: the asset keeps the hardware UUID supplied before.
    zabbix
        .item(
            &frontdesk,
            "Hardware UUID, aged",
            json!({"key_": "hd.uuid.aged", "type": 2, "value_type": 4}),
        )
        .await;
    let aged = zabbix
        .addon(&core, kinds("none"))
        .with_hardware_uuid_items(vec!["hd.uuid.aged".into()]);
    let round = aged.run().await.unwrap();
    assert_eq!((round.updated, round.refused), (2, 0), "{round:?}");
    assert_eq!(core.hardware_uuids(brightfield).await, with);

    // A role without item.get: the round stops before supplying anything, saying what to do.
    zabbix.host("pc-reception", &[&bf], json!({})).await;
    let role = zabbix
        .role_of_type(
            "Hosts reader",
            1,
            json!({"api.access": 1, "api.mode": 1, "api": ["hostgroup.get", "host.get"]}),
        )
        .await;
    let readers = zabbix
        .user_group("Hosts readers", json!([{"id": bf, "permission": 2}]))
        .await;
    let user = zabbix
        .user(
            "hosts",
            json!({"roleid": role, "usrgrps": [{"usrgrpid": readers}]}),
        )
        .await;
    let token = zabbix.token_of(&user).await;
    let refused = zabbix
        .addon_with(&token, &core, kinds("none"))
        .run()
        .await
        .unwrap_err();
    let refused = format!("{refused:#}");
    assert!(
        refused.starts_with(
            "reading the hosts' hardware UUIDs with item.get, which the role of the add-on's \
             Zabbix user must allow; assets.hardware_uuid_items = [] reads none: Zabbix refused \
             item.get: "
        ),
        "{refused}"
    );
    assert_eq!(
        core.hardware_uuids(brightfield).await,
        with,
        "nothing supplied"
    );

    // Items under none of the keys read: none, as for a host that no longer has them.
    let elsewhere = zabbix
        .addon(&core, kinds("none"))
        .with_hardware_uuid_items(vec!["hd.uuid.elsewhere".into()]);
    let round = elsewhere.run().await.unwrap();
    assert_eq!(
        (round.created, round.updated, round.refused),
        (1, 2, 0),
        "{round:?}"
    );
    assert_eq!(
        core.hardware_uuids(brightfield).await,
        [
            (pc, None),
            (zabbix.host_name("pc-reception"), None),
            (printer, None),
        ]
    );
    zabbix.clean_up().await;
}

/// The item Zabbix's agent answers with the operating system is a trapper item here, under the
/// same key, whose value the test pushes as the agent would send it.
#[tokio::test]
#[ignore = "needs the Zabbix in containers and the test database"]
async fn a_mapping_by_operating_system_before_one_by_template_tells_servers_from_pcs() {
    let core = Core::start().await;
    let mut zabbix = TestZabbix::connect().await;
    let oakmont = core.customer("Oakmont").await;
    let group = zabbix.group("Oakmont").await;
    let template = zabbix.template("Windows hosts").await;
    let windows = json!({"templates": [{"templateid": template}]});
    let server = zabbix.host("fs-01", &[&group], windows.clone()).await;
    let pc = zabbix.host("pc-014", &[&group], windows.clone()).await;
    let silent = zabbix.host("pc-015", &[&group], windows).await;
    let os_item = |host: String| {
        let zabbix = &zabbix;
        async move {
            zabbix
                .item(
                    &host,
                    "Operating system",
                    json!({"key_": "system.sw.os", "type": 2, "value_type": 1}),
                )
                .await
        }
    };
    let server_os = os_item(server.clone()).await;
    let pc_os = os_item(pc).await;
    // An item without a value yet.
    os_item(silent).await;
    zabbix
        .push_latest(
            &server_os,
            "Windows Server 2025 Standard 24H2 build 26100.4061",
        )
        .await;
    zabbix
        .push_latest(&pc_os, "Windows 11 Pro 23H2 build 22631.5335")
        .await;
    core.reference(oakmont, &zabbix.name("Oakmont")).await;
    let kinds = Kinds {
        mappings: vec![
            KindMapping {
                matches: Match::Os("server".into()),
                kind: "Server".into(),
            },
            KindMapping {
                matches: Match::Template(zabbix.name("Windows hosts")),
                kind: "Desktop".into(),
            },
        ],
        default: "Network device".into(),
    };
    let addon = zabbix.addon(&core, kinds.clone());
    let round = addon.run().await.unwrap();
    assert_eq!((round.created, round.refused), (3, 0), "{round:?}");
    let kinds_of = || async {
        let assets = core.assets(oakmont).await;
        assets.into_iter().map(|a| (a.0, a.1)).collect::<Vec<_>>()
    };
    let named = |host: &str, kind: &str| (zabbix.host_name(host), kind.to_owned());
    // A host whose item has no value, and no kind before: the template's mapping.
    assert_eq!(
        kinds_of().await,
        [
            named("fs-01", "Server"),
            named("pc-014", "Desktop"),
            named("pc-015", "Desktop"),
        ]
    );

    // The server's item without a value, as one whose value is older than Zabbix's Max history
    // display period: the server keeps its kind rather than taking the template's.
    let _: Value = zabbix
        .admin
        .call("item.delete", json!([server_os]))
        .await
        .unwrap();
    os_item(server).await;
    let round = addon.run().await.unwrap();
    assert_eq!((round.updated, round.refused), (3, 0), "{round:?}");
    assert_eq!(
        kinds_of().await,
        [
            named("fs-01", "Server"),
            named("pc-014", "Desktop"),
            named("pc-015", "Desktop"),
        ]
    );

    // A role without item.get: with a mapping by operating system, the round stops before
    // supplying anything, saying what to do.
    let role = zabbix
        .role_of_type(
            "Hosts reader",
            1,
            json!({"api.access": 1, "api.mode": 1, "api": ["hostgroup.get", "host.get"]}),
        )
        .await;
    let readers = zabbix
        .user_group("Hosts readers", json!([{"id": group, "permission": 2}]))
        .await;
    let user = zabbix
        .user(
            "hosts",
            json!({"roleid": role, "usrgrps": [{"usrgrpid": readers}]}),
        )
        .await;
    let token = zabbix.token_of(&user).await;
    let refused = zabbix
        .addon_with(&token, &core, kinds)
        .with_hardware_uuid_items(vec![])
        .run()
        .await
        .unwrap_err();
    let refused = format!("{refused:#}");
    assert!(
        refused.starts_with(
            "reading the operating systems the hosts report with item.get, which the role of the \
             add-on's Zabbix user must allow for the mappings of assets.kinds by os_contains: \
             Zabbix refused item.get: "
        ),
        "{refused}"
    );
    zabbix.clean_up().await;
}
