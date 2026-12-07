//! The live details of assets, as agents read them beside a customer's assets and a ticket's.

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde_json::json;
use sqlx::PgPool;

use super::{Client, Logs, agent_with};
use crate::customer_access::CustomerAccess;
use crate::testing::{
    self, Answer, addon_at, fake_addon, link_addon, live_details_answer, supplied_asset,
};

/// Beside a customer's assets agents read the live details of each from its source, with every
/// label in each language the add-on gave; a hand-made asset has none.
#[sqlx::test]
async fn agents_read_the_live_details_of_a_customer_s_assets(db: PgPool) {
    let api = Client::new(&db).await;
    let (url, _) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    addon_at(&db, "watchtower", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset(&db, brightfield, "Laptop", "PC-0001").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;

    let details = api
        .get(&format!("/api/customers/{brightfield}/assets/live-details"))
        .await;
    assert_eq!(
        details,
        json!([{
            "asset_id": srv,
            "addon": "watchtower",
            "details": {
                "state": "warning",
                "fields": [
                    {"label": {"en": "Disk /var", "it": "Disco /var"}, "value": "91% full"},
                    {"label": {"en": "Uptime"}, "value": "12 days"}
                ],
                "links": [{"label": {"en": "Open in Watchtower"},
                           "url": "https://watchtower.example.com/hosts/1042"}]
            }
        }])
    );

    let (status, _) = api
        .call(
            "GET",
            &format!(
                "/api/customers/{}/assets/live-details",
                uuid::Uuid::new_v4()
            ),
            None,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a customer that does not exist"
    );
}

/// On a ticket agents read the live details of the ticket's assets only. One add-on that answers
/// late leaves the others' details as they are and the page's request within time; a ticket that
/// does not exist is not found.
#[sqlx::test]
async fn a_ticket_s_assets_have_their_live_details_and_a_slow_addon_holds_nothing_up(db: PgPool) {
    let api = Client::new(&db).await;
    let (fast, fast_asked) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    addon_at(&db, "watchtower", &fast).await;
    let (slow, slow_asked) =
        fake_addon(|_| Answer::Late(Duration::from_secs(5), live_details_answer())).await;
    addon_at(&db, "inventory", &slow).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;
    let pc = supplied_asset(&db, brightfield, "PC-0042", "inventory", "pc-42").await;
    supplied_asset(&db, brightfield, "SRV-02", "watchtower", "host-1043").await;
    let number = testing::ticket(&db, brightfield, None, "<disk@brightfield.test>").await;
    for asset in [srv, pc] {
        let (status, body) = api
            .call(
                "PUT",
                &format!("/api/tickets/{number}/assets/{asset}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }

    let started = Instant::now();
    let details = api
        .get(&format!("/api/tickets/{number}/assets/live-details"))
        .await;
    let took = started.elapsed();
    assert!(took < Duration::from_secs(4), "took {took:?}");
    let got: Vec<(String, String, bool)> = details
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["asset_id"].as_str().unwrap().to_owned(),
                d["addon"].as_str().unwrap().to_owned(),
                !d["details"].is_null(),
            )
        })
        .collect();
    // In the order the ticket lists its assets: by kind, then name.
    assert_eq!(
        got,
        [
            (pc.to_string(), "inventory".to_owned(), false),
            (srv.to_string(), "watchtower".to_owned(), true),
        ]
    );
    // Each add-on was asked with its own reference, and only for the assets the ticket links.
    let references = |asked: &testing::Asked| -> Vec<String> {
        asked
            .lock()
            .unwrap()
            .iter()
            .map(|(r, _)| r.clone())
            .collect()
    };
    assert_eq!(references(&fast_asked), ["host-1042"]);
    assert_eq!(references(&slow_asked), ["pc-42"]);

    let (status, _) = api
        .call("GET", "/api/tickets/999999/assets/live-details", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// On an asset's page agents read the live details of that asset alone: from its source, then the
/// add-ons linked to it, one that does not answer in time unavailable, and no other asset's add-on
/// asked. An asset of a customer outside the agent's access is not found before any add-on is
/// asked, as one that does not exist; a retired asset's add-ons are not asked, and it has none.
#[sqlx::test]
async fn an_asset_s_page_reads_the_live_details_of_that_asset_alone(db: PgPool) {
    let api = Client::new(&db).await;
    let (fast, fast_asked) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    addon_at(&db, "watchtower", &fast).await;
    let (slow, slow_asked) =
        fake_addon(|_| Answer::Late(Duration::from_secs(5), live_details_answer())).await;
    addon_at(&db, "inventory", &slow).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;
    link_addon(&db, srv, "inventory", "pc-42").await;
    supplied_asset(&db, brightfield, "SRV-02", "watchtower", "host-1043").await;
    let depot = supplied_asset(&db, oakmont, "SRV-OM", "watchtower", "host-om").await;
    let references = |asked: &testing::Asked| -> Vec<String> {
        asked.lock().unwrap().drain(..).map(|(r, _)| r).collect()
    };

    let started = Instant::now();
    let details = api.get(&format!("/api/assets/{srv}/live-details")).await;
    let took = started.elapsed();
    assert!(took < Duration::from_secs(4), "took {took:?}");
    let got: Vec<(String, String, bool)> = details
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["asset_id"].as_str().unwrap().to_owned(),
                d["addon"].as_str().unwrap().to_owned(),
                !d["details"].is_null(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (srv.to_string(), "watchtower".to_owned(), true),
            (srv.to_string(), "inventory".to_owned(), false),
        ]
    );
    assert_eq!(references(&fast_asked), ["host-1042"]);
    assert_eq!(references(&slow_asked), ["pc-42"]);

    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let (status, outside) = limited
        .call("GET", &format!("/api/assets/{depot}/live-details"), None)
        .await;
    let (_, unknown) = limited
        .call(
            "GET",
            &format!("/api/assets/{}/live-details", uuid::Uuid::new_v4()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(outside, unknown, "the same as an asset that does not exist");
    assert!(references(&fast_asked).is_empty());
    let (status, _) = api
        .call(
            "GET",
            &format!("/api/assets/{}/live-details", uuid::Uuid::new_v4()),
            None,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "unknown, with access to all customers"
    );

    crate::supplied_assets::retire(&db, "watchtower", srv)
        .await
        .unwrap();
    let details = api.get(&format!("/api/assets/{srv}/live-details")).await;
    assert_eq!(details, json!([]));
    assert!(references(&fast_asked).is_empty());
    assert!(references(&slow_asked).is_empty());
}

/// The answer sdk/README.md gives as its example of problems, measures and times.
fn contract_example() -> serde_json::Value {
    let contract = include_str!("../../../../sdk/README.md");
    let block = contract
        .split("```json")
        .skip(1)
        .find(|block| block.contains("\"problems\""))
        .and_then(|block| block.split("```").next())
        .expect("sdk/README.md gives an example of live details with problems");
    serde_json::from_str(block).expect("the example is JSON")
}

/// Agents read the problems, measures and times an add-on gives, and its fields' state, standard
/// measure and when they were read, as the add-on gave them, in the order it gave them: the
/// example of the add-on contract, read through the agents' API. Volume names read as one name
/// for one volume, and a key the core does not know, at the top or inside a value, is left out
/// rather than making the answer unavailable.
#[sqlx::test]
async fn agents_read_problems_measures_and_times_as_the_addon_gives_them(db: PgPool) {
    let api = Client::new(&db).await;
    let mut answer = contract_example();
    answer["graphs"] = json!([{"label": "CPU", "points": [1, 2, 3]}]);
    answer["measures"][0]["trend"] = json!("rising");
    let volumes = [
        "C:\\", "c:", "C:", " C: ", "C:\\\\", "d:/", "/", "//", "/var/", "/var//", "/Volume1", "\\",
    ];
    let (url, _) = fake_addon(move |reference| match reference {
        "volumes" => Answer::Json(json!({
            "state": "ok",
            "measures": volumes.iter().map(|name| json!({
                "label": name, "value": 50, "unit": "percent",
                "measure": format!("volume:{name}")
            })).collect::<Vec<_>>()
        })),
        _ => Answer::Json(answer.clone()),
    })
    .await;
    addon_at(&db, "watchtower", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;
    let nas = supplied_asset(&db, brightfield, "NAS-01", "watchtower", "volumes").await;

    let details = api.get(&format!("/api/assets/{srv}/live-details")).await;
    assert_eq!(
        details[0]["details"],
        json!({
            "state": "problem",
            "problems": [
                {"name": "CPU utilization is over 90% for 5 minutes", "state": "problem",
                 "severity": "High", "since": "2026-12-07T07:12:00Z",
                 "url": "https://watchtower.example.com/problems/7731"},
                {"name": "Less than 10% free on C:", "state": "warning", "severity": "Warning"}
            ],
            "problems_total": 3,
            "measures": [
                {"label": {"en": "CPU"}, "value": 97.5, "unit": "percent", "state": "problem",
                 "measure": "cpu", "as_of": "2026-12-07T09:58:00Z"},
                {"label": {"en": "Disk C:", "it": "Disco C:"}, "value": 461_708_984_320.0,
                 "unit": "bytes", "max": 511_101_108_224.0, "state": "warning",
                 "measure": "volume:C:"},
                {"label": {"en": "CPU temperature", "it": "Temperatura CPU"}, "value": 71.0,
                 "unit": "celsius"},
                {"label": {"en": "Disk I/O"}, "value": 240.0, "unit": {"text": "IOPS"}}
            ],
            "times": [
                {"label": {"en": "Started", "it": "Avviato"}, "at": "2026-11-21T06:40:00+01:00",
                 "measure": "boot"}
            ],
            "fields": [
                {"label": {"en": "Operating system", "it": "Sistema operativo"},
                 "value": "Windows Server 2022 Standard", "measure": "os"},
                {"label": {"en": "Firewall"}, "value": "Off", "state": "warning",
                 "as_of": "2026-12-07T06:00:00Z"}
            ],
            "links": [{"label": {"en": "Open in Watchtower"},
                       "url": "https://watchtower.example.com/hosts/1042"}]
        })
    );

    let details = api.get(&format!("/api/assets/{nas}/live-details")).await;
    let read: Vec<&str> = details[0]["details"]["measures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["measure"].as_str().unwrap())
        .collect();
    assert_eq!(
        read,
        [
            "volume:C:",
            "volume:C:",
            "volume:C:",
            "volume:C:",
            "volume:C:",
            "volume:D:",
            "volume:/",
            "volume:/",
            "volume:/var",
            "volume:/var",
            "volume:/volume1",
            "volume:\\"
        ],
        "a drive letter reads as the drive, other names ignore case, spaces around them and \
         trailing separators, the root staying the root"
    );
}

/// An answer that breaks one rule of problems, measures, times or fields is unavailable as a
/// whole, and the core's log says why; one at each limit is read. Each answer below is an asset
/// of its own, named by what it does.
#[sqlx::test]
async fn an_answer_breaking_a_rule_of_typed_values_is_unavailable_with_the_reason_in_the_log(
    db: PgPool,
) {
    let api = Client::new(&db).await;
    let problem = |name: &str| json!({"name": name, "state": "problem"});
    let measure = |extra: serde_json::Value| {
        let mut measure = json!({"label": "CPU", "value": 12.5, "unit": "percent"});
        for (key, value) in extra.as_object().unwrap() {
            measure[key] = value.clone();
        }
        measure
    };
    let time = json!({"label": "Started", "at": "2026-11-21T06:40:00Z"});
    let field = json!({"label": "Firewall", "value": "On"});
    let at_the_limits = json!({
        "state": "ok",
        "problems": vec![problem(&"x".repeat(300)); 20],
        "problems_total": 20,
        // Below zero, and above its maximum, a value is still a value.
        "measures": (0..30).map(|n| if n % 2 == 0 {
            measure(json!({"value": 150, "max": 100, "unit": {"text": "x".repeat(20)}}))
        } else {
            measure(json!({"value": -12.5, "unit": "celsius"}))
        }).collect::<Vec<_>>(),
        "times": vec![time.clone(); 10],
        "fields": vec![field.clone(); 40],
    });
    let cases: Vec<(&str, serde_json::Value, &str)> = vec![
        (
            "21-problems",
            json!({"state": "ok", "problems": vec![problem("Disk full"); 21]}),
            "more than 20 problems",
        ),
        (
            "31-measures",
            json!({"state": "ok", "measures": vec![measure(json!({})); 31]}),
            "more than 30 measures",
        ),
        (
            "11-times",
            json!({"state": "ok", "times": vec![time.clone(); 11]}),
            "more than 10 times",
        ),
        (
            "41-fields",
            json!({"state": "ok", "fields": vec![field.clone(); 41]}),
            "more than 40 fields",
        ),
        (
            "long-problem-name",
            json!({"state": "ok", "problems": [problem(&"x".repeat(301))]}),
            "a problem's name is longer than 300 characters",
        ),
        (
            "long-severity",
            json!({"state": "ok", "problems": [{"name": "Disk full", "state": "warning",
                   "severity": "x".repeat(51)}]}),
            "a problem's severity is longer than 50 characters",
        ),
        (
            "long-measure-label",
            json!({"state": "ok", "measures": [measure(json!({"label": "x".repeat(101)}))]}),
            "a label is longer than 100 characters",
        ),
        (
            "long-time-label",
            json!({"state": "ok", "times": [{"label": "x".repeat(101),
                   "at": "2026-11-21T06:40:00Z"}]}),
            "a label is longer than 100 characters",
        ),
        (
            "long-unit",
            json!({"state": "ok", "measures": [measure(json!({"unit": {"text": "x".repeat(21)}}))]}),
            "a unit's text is longer than 20 characters",
        ),
        (
            "long-volume",
            json!({"state": "ok", "measures": [measure(json!({
                "measure": format!("volume:/{}", "x".repeat(200))}))]}),
            "a volume's name is longer than 200 characters",
        ),
        (
            "unknown-unit",
            json!({"state": "ok", "measures": [measure(json!({"unit": "kelvin"}))]}),
            "is not a unit",
        ),
        (
            "unit-without-text",
            json!({"state": "ok", "measures": [measure(json!({"unit": {"name": "IOPS"}}))]}),
            "a unit given as an object has no text",
        ),
        (
            "unknown-measure-state",
            json!({"state": "ok", "measures": [measure(json!({"state": "critical"}))]}),
            "unknown variant `critical`",
        ),
        (
            "ok-problem",
            json!({"state": "ok", "problems": [{"name": "Disk full", "state": "ok"}]}),
            "unknown variant `ok`",
        ),
        (
            "unknown-field-state",
            json!({"state": "ok", "fields": [{"label": "Firewall", "value": "Off",
                   "state": "red"}]}),
            "unknown variant `red`",
        ),
        (
            "unknown-measure",
            json!({"state": "ok", "measures": [measure(json!({"measure": "gpu"}))]}),
            "is not a standard measure",
        ),
        (
            "unknown-field-measure",
            json!({"state": "ok", "fields": [{"label": "OS", "value": "Linux",
                   "measure": "OS"}]}),
            "is not a standard measure",
        ),
        (
            "nameless-volume",
            json!({"state": "ok", "measures": [measure(json!({"measure": "volume:"}))]}),
            "a volume has no name",
        ),
        (
            "not-an-instant",
            json!({"state": "ok", "times": [{"label": "Started", "at": "yesterday"}]}),
            "is not an RFC 3339 instant",
        ),
        (
            "as-of-without-offset",
            json!({"state": "ok", "measures": [measure(json!({"as_of": "2026-12-07 09:58"}))]}),
            "is not an RFC 3339 instant",
        ),
        (
            "script-problem-link",
            json!({"state": "ok", "problems": [{"name": "Disk full", "state": "problem",
                   "url": "javascript:alert(1)"}]}),
            "is not http or https",
        ),
        (
            "nameless-problem",
            json!({"state": "ok", "problems": [problem(" ")]}),
            "a problem has no name",
        ),
        (
            "total-below-listed",
            json!({"state": "ok", "problems": [problem("Disk full"), problem("CPU busy")],
                   "problems_total": 1}),
            "problems_total is 1, fewer than the 2 problems listed",
        ),
        (
            "value-as-text",
            json!({"state": "ok", "measures": [measure(json!({"value": "12.5"}))]}),
            "the answer is not live details",
        ),
        (
            "zero-max",
            json!({"state": "ok", "measures": [measure(json!({"unit": "bytes", "max": 0}))]}),
            "a measure's max is not above 0",
        ),
        (
            "negative-max",
            json!({"state": "ok", "measures": [measure(json!({"unit": "bytes", "max": -1}))]}),
            "a measure's max is not above 0",
        ),
        // What the add-on gave is cut short in the log, whatever its length.
        (
            "huge-as-of",
            json!({"state": "ok", "measures": [measure(json!({"as_of": "9".repeat(60_000)}))]}),
            "is not an RFC 3339 instant",
        ),
        (
            "huge-unit",
            json!({"state": "ok", "measures": [measure(json!({"unit": "u".repeat(60_000)}))]}),
            "is not a unit",
        ),
        (
            "huge-measure",
            json!({"state": "ok", "measures": [measure(json!({"measure": "m".repeat(60_000)}))]}),
            "is not a standard measure",
        ),
        (
            "huge-state",
            json!({"state": "ok", "measures": [measure(json!({"state": "s".repeat(60_000)}))]}),
            "unknown variant",
        ),
        (
            "long-ftp-problem-link",
            json!({"state": "ok", "problems": [{"name": "Disk full", "state": "problem",
                   "url": format!("ftp://watchtower.example.com/{}", "x".repeat(1960))}]}),
            "is not http or https",
        ),
        (
            "long-relative-link",
            json!({"state": "ok", "fields": [], "links": [{"label": "Open",
                   "url": format!("/hosts/{}", "x".repeat(1990))}]}),
            "is not a URL",
        ),
    ];
    let (url, _) = fake_addon({
        let cases = cases.clone();
        let at_the_limits = at_the_limits.clone();
        move |reference| {
            Answer::Json(
                cases
                    .iter()
                    .find(|(case, _, _)| *case == reference)
                    .map_or(at_the_limits.clone(), |(_, answer, _)| answer.clone()),
            )
        }
    })
    .await;
    addon_at(&db, "watchtower", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let mut assets = Vec::new();
    for (case, _, why) in &cases {
        let asset = supplied_asset(&db, brightfield, case, "watchtower", case).await;
        assets.push((asset, *case, *why));
    }
    let limits = supplied_asset(&db, brightfield, "at-the-limits", "watchtower", "limits").await;

    let logs = Logs::default();
    let details = {
        let _capture = logs.capture();
        api.get(&format!("/api/customers/{brightfield}/assets/live-details"))
            .await
    };
    let of = |asset: uuid::Uuid| -> &serde_json::Value {
        &details
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["asset_id"] == json!(asset))
            .unwrap()["details"]
    };
    let read = of(limits);
    assert_eq!(read["problems"].as_array().unwrap().len(), 20);
    assert_eq!(read["problems_total"], 20);
    assert_eq!(read["measures"].as_array().unwrap().len(), 30);
    assert_eq!(read["times"].as_array().unwrap().len(), 10);
    assert_eq!(read["fields"].as_array().unwrap().len(), 40);
    let logs = logs.text();
    for (asset, case, why) in assets {
        assert_eq!(of(asset), &serde_json::Value::Null, "{case}");
        let line = logs
            .lines()
            .find(|line| line.contains(&format!("asset={asset}")))
            .unwrap_or_else(|| panic!("nothing logged of {case}: {logs}"));
        assert!(line.contains(why), "{case}: {line}");
        assert!(line.contains("sdk/README.md"), "{case}: {line}");
        assert!(
            line.len() < 1000,
            "{case}: a line of {} bytes: {line:.1000}",
            line.len()
        );
    }
    assert!(
        !logs.contains(&format!("asset={limits}")),
        "nothing to say of the answer at the limits: {logs}"
    );
}

/// Live details are the agents' to read: an add-on's token does not open them, nor does no one.
#[sqlx::test]
async fn only_agents_read_live_details(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let everything: Vec<String> = crate::addons::SCOPES
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let registered =
        crate::addons::register(&db, "watchtower", "http://127.0.0.1:9", &[], &everything)
            .await
            .unwrap();
    let bot = Client::new_with_token(&db, &registered.token, api.agent);
    let uri = format!("/api/customers/{brightfield}/assets/live-details");
    let (status, _) = bot.call("GET", &uri, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = Client::anonymous(crate::http::AppState::for_tests(&db))
        .call("GET", &uri, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// The specification describes the call the core makes to an add-on for live details, as a
/// webhook beside the events: `GET <url>/assets/{reference}`, signed, answered with the state,
/// fields, links and the remote access the add-on offers, and the problems, measures and times it
/// may give, which an add-on that gives none leaves out.
#[test]
fn the_specification_describes_the_live_details_an_addon_serves() {
    let spec = serde_json::to_value(crate::http::openapi()).unwrap();
    let operation = &spec["webhooks"]["live_details"]["get"];
    let parameters: Vec<&str> = operation["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(parameters, ["reference", "hd-timestamp", "hd-signature"]);
    let answer = &operation["responses"]["200"]["content"]["application/json"]["schema"]["$ref"];
    let name = answer.as_str().unwrap().rsplit('/').next().unwrap();
    let schema = &spec["components"]["schemas"][name];
    let mut fields: Vec<&str> = schema["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort();
    assert_eq!(
        fields,
        [
            "fields",
            "links",
            "measures",
            "problems",
            "problems_total",
            "remote_access",
            "state",
            "times"
        ]
    );
    assert_eq!(schema["required"], json!(["state", "fields", "links"]));
}

/// The add-on contract gives the limits the core keeps on problems, measures and times.
#[test]
fn the_addon_contract_gives_the_limits_of_typed_live_details() {
    use crate::live_details::{
        MAX_FIELDS, MAX_MEASURES, MAX_PROBLEM_NAME, MAX_PROBLEMS, MAX_SEVERITY, MAX_TIMES,
        MAX_UNIT_TEXT, MAX_VOLUME_NAME,
    };
    let contract = include_str!("../../../../sdk/README.md")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for said in [
        format!("Up to {MAX_FIELDS} values"),
        format!("Up to {MAX_PROBLEMS} open problems"),
        format!("at most {MAX_PROBLEM_NAME} characters"),
        format!("at most {MAX_SEVERITY} characters"),
        format!("Up to {MAX_MEASURES} measures"),
        format!("at most {MAX_UNIT_TEXT} characters shown as given"),
        format!("Up to {MAX_TIMES} instants"),
        format!("A volume name has at most {MAX_VOLUME_NAME} characters"),
    ] {
        assert!(
            contract.contains(&said),
            "sdk/README.md does not say {said:?}"
        );
    }
}
