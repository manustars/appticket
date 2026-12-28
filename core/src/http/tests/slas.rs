//! SLAs, their versions and the installation's settings that go with them (ADR 0019,
//! docs/domain-rules.md "SLAs"): every agent reads them, and an agent who manages SLAs and has
//! access to all customers makes, renames, edits and retires SLAs, chooses the default and
//! changes the settings. What the calculator of working time cannot count is refused.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, addon, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// Monday to Friday from 08:30 to 18:00, national holidays closed, and a time or two for each
/// priority.
pub(super) fn office_hours() -> Value {
    let day = |day: &str| json!({"day": day, "opens": "08:30", "closes": "18:00"});
    json!({
        "coverage": [
            day("monday"), day("tuesday"), day("wednesday"), day("thursday"), day("friday"),
        ],
        "national_holidays_closed": true,
        "closed_days": [],
        "times": {
            "low": {
                "first_response": {"amount": 1, "unit": "working_days"},
                "solution": {"amount": 5, "unit": "working_days"},
                "at_all_hours": false,
            },
            "normal": {
                "first_response": {"amount": 4, "unit": "hours"},
                "solution": {"amount": 3, "unit": "working_days"},
                "at_all_hours": false,
            },
            "high": {
                "first_response": {"amount": 1, "unit": "hours"},
                "solution": {"amount": 8, "unit": "hours"},
                "at_all_hours": false,
            },
            "urgent": {
                "first_response": {"amount": 30, "unit": "minutes"},
                "solution": {"amount": 4, "unit": "hours"},
                "at_all_hours": false,
            },
        },
    })
}

/// A content with `coverage` and one time, the solution time of normal tickets.
fn with_one_time(coverage: Value, solution: Value, at_all_hours: bool) -> Value {
    json!({
        "coverage": coverage,
        "national_holidays_closed": false,
        "times": {"normal": {"solution": solution, "at_all_hours": at_all_hours}},
    })
}

/// Makes an SLA called `name` that says `content`; its id.
pub(super) async fn make(api: &Client, name: &str, content: Value) -> String {
    let (status, json) = api
        .call(
            "POST",
            "/api/slas",
            Some(json!({"name": name, "content": content})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    json["id"].as_str().unwrap().to_owned()
}

/// Every SLA as `name`, followed by `(default)` or `(retired)` for one that is, in the list's
/// order.
async fn names(api: &Client) -> Vec<String> {
    api.get("/api/slas")
        .await
        .as_array()
        .unwrap()
        .iter()
        .map(|sla| {
            let name = sla["name"].as_str().unwrap();
            match (sla["is_default"] == true, sla["retired_at"].is_string()) {
                (true, true) => format!("{name} (default, retired)"),
                (true, false) => format!("{name} (default)"),
                (false, true) => format!("{name} (retired)"),
                (false, false) => name.to_owned(),
            }
        })
        .collect()
}

/// The SLA `id` as the list gives it.
async fn read(api: &Client, id: &str) -> Value {
    let slas = api.get("/api/slas").await;
    slas.as_array()
        .unwrap()
        .iter()
        .find(|sla| sla["id"] == id)
        .unwrap_or_else(|| panic!("no SLA {id} in {slas}"))
        .clone()
}

/// How many customers have each SLA, by its name, as `api`'s agent reads them.
async fn customers(api: &Client) -> Vec<(String, i64)> {
    api.get("/api/slas")
        .await
        .as_array()
        .unwrap()
        .iter()
        .map(|sla| {
            let name = sla["name"].as_str().unwrap().to_owned();
            (name, sla["customers"].as_i64().unwrap())
        })
        .collect()
}

/// The code of a refusal, for the UI to say it in the agent's language.
pub(super) async fn code(api: &Client, method: &str, uri: &str, body: Option<Value>) -> Value {
    api.call(method, uri, body).await.1["code"].clone()
}

/// What a call answers: its status and, when refused, its sentence.
pub(super) async fn answer(
    api: &Client,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, String) {
    let (status, json) = api.call(method, uri, body).await;
    (
        status,
        json["error"].as_str().unwrap_or_default().to_owned(),
    )
}

pub(super) fn conflict(sentence: &str) -> (StatusCode, String) {
    (StatusCode::CONFLICT, sentence.to_owned())
}

/// Before the first SLA is made none exists. An SLA is made with its name and what it says, and
/// read back as its first version: the days of its coverage from Monday, its closed days in order
/// and each once, and the times of each priority, none for a priority left out.
#[sqlx::test]
async fn an_sla_is_made_and_read_back_as_its_first_version(db: PgPool) {
    let admin = Client::new(&db).await;
    assert_eq!(admin.get("/api/slas").await, json!([]));

    let content = json!({
        "coverage": [
            {"day": "saturday", "opens": "09:00", "closes": "13:00"},
            {"day": "monday", "opens": "08:30", "closes": "18:00"},
            {"day": "sunday", "opens": "00:00", "closes": "00:00"},
        ],
        "national_holidays_closed": true,
        "closed_days": ["2027-06-29", "2027-03-19", "2027-06-29"],
        "times": {
            "urgent": {
                "first_response": {"amount": 30, "unit": "minutes"},
                "solution": {"amount": 4, "unit": "hours"},
                "at_all_hours": true,
            },
            "normal": {"solution": {"amount": 3, "unit": "working_days"}},
        },
    });
    let id = make(&admin, "  Standard ", content).await;

    let sla = read(&admin, &id).await;
    let nothing = json!({"first_response": null, "solution": null, "at_all_hours": false});
    assert_eq!(
        json!({
            "name": sla["name"],
            "is_default": sla["is_default"],
            "retired_at": sla["retired_at"],
            "number": sla["version"]["number"],
            "content": sla["version"]["content"],
        }),
        json!({
            "name": "Standard",
            "is_default": true,
            "retired_at": null,
            "number": 1,
            "content": {
                "coverage": [
                    {"day": "monday", "opens": "08:30", "closes": "18:00"},
                    {"day": "saturday", "opens": "09:00", "closes": "13:00"},
                    {"day": "sunday", "opens": "00:00", "closes": "00:00"},
                ],
                "national_holidays_closed": true,
                "closed_days": ["2027-03-19", "2027-06-29"],
                "times": {
                    "low": nothing,
                    "normal": {
                        "first_response": null,
                        "solution": {"amount": 3, "unit": "working_days"},
                        "at_all_hours": false,
                    },
                    "high": nothing,
                    "urgent": {
                        "first_response": {"amount": 30, "unit": "minutes"},
                        "solution": {"amount": 4, "unit": "hours"},
                        "at_all_hours": true,
                    },
                },
            },
        })
    );
    assert!(sla["version"]["id"].is_string(), "{sla}");
    assert!(sla["version"]["created_at"].is_string(), "{sla}");
}

/// The first SLA made becomes the default and the ones made after it do not; making another the
/// default takes it from the one before, and making the default the default changes nothing.
#[sqlx::test]
async fn the_first_sla_is_the_default_and_the_default_changes_hands(db: PgPool) {
    let admin = Client::new(&db).await;
    let standard = make(&admin, "Standard", office_hours()).await;
    let premium = make(&admin, "Premium", office_hours()).await;
    assert_eq!(names(&admin).await, ["Premium", "Standard (default)"]);

    let (status, json) = admin
        .call("POST", &format!("/api/slas/{premium}/default"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(names(&admin).await, ["Premium (default)", "Standard"]);

    let (status, json) = admin
        .call("POST", &format!("/api/slas/{premium}/default"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(names(&admin).await, ["Premium (default)", "Standard"]);

    let (status, json) = admin
        .call("POST", &format!("/api/slas/{standard}/default"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(names(&admin).await, ["Premium", "Standard (default)"]);
}

/// An SLA is retired, not deleted: it stays in the list, after those that are not. The default
/// cannot be retired until another SLA is made the default, so the only SLA cannot be; a retired
/// SLA is not retired again, not renamed, not edited and not made the default.
#[sqlx::test]
async fn an_sla_is_retired_but_the_default_is_not(db: PgPool) {
    let admin = Client::new(&db).await;
    let standard = make(&admin, "Standard", office_hours()).await;
    let retire = |id: &str| format!("/api/slas/{id}/retire");

    let default_stays =
        conflict("The default SLA cannot be retired: make another SLA the default first.");
    assert_eq!(
        code(&admin, "POST", &retire(&standard), None).await,
        "retiring_default_sla"
    );
    assert_eq!(
        answer(&admin, "POST", &retire(&standard), None).await,
        default_stays
    );
    let premium = make(&admin, "Premium", office_hours()).await;
    assert_eq!(
        answer(&admin, "POST", &retire(&standard), None).await,
        default_stays
    );
    assert_eq!(names(&admin).await, ["Premium", "Standard (default)"]);

    let (status, json) = admin
        .call("POST", &format!("/api/slas/{premium}/default"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let (status, json) = admin.call("POST", &retire(&standard), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        names(&admin).await,
        ["Premium (default)", "Standard (retired)"]
    );
    let version = read(&admin, &standard).await["version"].clone();

    assert_eq!(
        answer(&admin, "POST", &retire(&standard), None).await,
        conflict("The SLA is already retired.")
    );
    assert_eq!(
        code(&admin, "POST", &retire(&standard), None).await,
        "sla_already_retired"
    );
    assert_eq!(
        answer(
            &admin,
            "PUT",
            &format!("/api/slas/{standard}/name"),
            Some(json!({"name": "Basic"}))
        )
        .await,
        conflict("A retired SLA is not renamed.")
    );
    assert_eq!(
        answer(
            &admin,
            "POST",
            &format!("/api/slas/{standard}/versions"),
            Some(office_hours())
        )
        .await,
        conflict("A retired SLA is not edited.")
    );
    assert_eq!(
        answer(
            &admin,
            "POST",
            &format!("/api/slas/{standard}/default"),
            None
        )
        .await,
        conflict("A retired SLA cannot be the default.")
    );
    assert_eq!(
        code(
            &admin,
            "POST",
            &format!("/api/slas/{standard}/default"),
            None
        )
        .await,
        "retired_sla_as_default"
    );
    assert_eq!(
        names(&admin).await,
        ["Premium (default)", "Standard (retired)"]
    );
    assert_eq!(read(&admin, &standard).await["version"], version);
}

/// Renaming an SLA changes its name and leaves its version alone. A name is of one SLA among
/// those not retired, ignoring case: it is refused while another has it and free once that one is
/// retired. A name is trimmed, and is neither empty, nor over 100 characters, nor on two lines.
#[sqlx::test]
async fn an_sla_is_renamed_and_names_differ_among_those_not_retired(db: PgPool) {
    let admin = Client::new(&db).await;
    let standard = make(&admin, "Standard", office_hours()).await;
    let premium = make(&admin, "Premium", office_hours()).await;
    let version = read(&admin, &premium).await["version"].clone();
    let name = |id: &str| format!("/api/slas/{id}/name");

    let (status, json) = admin
        .call("PUT", &name(&premium), Some(json!({"name": " Gold  "})))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(names(&admin).await, ["Gold", "Standard (default)"]);
    assert_eq!(read(&admin, &premium).await["version"], version);
    // Its own name in other letters is no other SLA's.
    let (status, json) = admin
        .call("PUT", &name(&premium), Some(json!({"name": "GOLD"})))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    assert_eq!(
        answer(
            &admin,
            "PUT",
            &name(&premium),
            Some(json!({"name": "standard"}))
        )
        .await,
        conflict("There is already an SLA called standard.")
    );
    assert_eq!(
        answer(
            &admin,
            "POST",
            "/api/slas",
            Some(json!({"name": "gold", "content": office_hours()}))
        )
        .await,
        conflict("There is already an SLA called gold.")
    );
    for (wrong, why) in [
        ("  ", "The name of an SLA cannot be empty."),
        ("Gold\nSilver", "The name of an SLA is on one line."),
        (
            &"x".repeat(101),
            "The name of an SLA is at most 100 characters long.",
        ),
    ] {
        assert_eq!(
            answer(&admin, "PUT", &name(&premium), Some(json!({"name": wrong}))).await,
            conflict(why)
        );
        assert_eq!(
            answer(
                &admin,
                "POST",
                "/api/slas",
                Some(json!({"name": wrong, "content": office_hours()}))
            )
            .await,
            conflict(why)
        );
    }
    assert_eq!(names(&admin).await, ["GOLD", "Standard (default)"]);

    // A retired SLA's name is free.
    let (status, json) = admin
        .call("POST", &format!("/api/slas/{premium}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let (status, json) = admin
        .call("PUT", &name(&standard), Some(json!({"name": "Gold"})))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    make(&admin, "gOLD 2", office_hours()).await;
    assert_eq!(
        names(&admin).await,
        ["Gold (default)", "gOLD 2", "GOLD (retired)"]
    );
}

/// Editing an SLA makes a new version of it, numbered after the one before, which the SLA then
/// reads as: the SLA is the same one, default as it was.
#[sqlx::test]
async fn editing_an_sla_makes_a_new_version(db: PgPool) {
    let admin = Client::new(&db).await;
    let standard = make(&admin, "Standard", office_hours()).await;
    let first = read(&admin, &standard).await["version"].clone();
    assert_eq!(first["number"], 1);

    let around_the_clock = with_one_time(
        json!([{"day": "monday", "opens": "00:00", "closes": "00:00"}]),
        json!({"amount": 2, "unit": "hours"}),
        true,
    );
    let (status, made) = admin
        .call(
            "POST",
            &format!("/api/slas/{standard}/versions"),
            Some(around_the_clock),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");

    let sla = read(&admin, &standard).await;
    assert_eq!(sla["version"]["id"], made["id"]);
    assert_ne!(sla["version"]["id"], first["id"]);
    assert_eq!(sla["version"]["number"], 2);
    assert_eq!(
        sla["version"]["content"]["coverage"],
        json!([{"day": "monday", "opens": "00:00", "closes": "00:00"}])
    );
    assert_eq!(
        sla["version"]["content"]["times"]["normal"],
        json!({
            "first_response": null,
            "solution": {"amount": 2, "unit": "hours"},
            "at_all_hours": true,
        })
    );
    assert_eq!(
        sla["version"]["content"]["times"]["urgent"]["solution"],
        Value::Null
    );
    assert_eq!(names(&admin).await, ["Standard (default)"]);

    // An edit that changes nothing is an edit all the same: the SLA reads the same in a version
    // of its own.
    let same = sla["version"]["content"].clone();
    let (status, again) = admin
        .call(
            "POST",
            &format!("/api/slas/{standard}/versions"),
            Some(same.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{again}");
    let sla = read(&admin, &standard).await;
    assert_ne!(again["id"], made["id"]);
    assert_eq!(sla["version"]["id"], again["id"]);
    assert_eq!(sla["version"]["number"], 3);
    assert_eq!(sla["version"]["content"], same);
}

/// An SLA is made, edited and retired at the time of the core's clock, which the tests move.
#[sqlx::test]
async fn an_sla_is_stamped_by_the_core_s_clock(db: PgPool) {
    use time::format_description::well_known::Rfc3339;
    let admin = Client::new(&db).await;
    let instant =
        |value: &Value| time::OffsetDateTime::parse(value.as_str().unwrap(), &Rfc3339).unwrap();
    let day = time::Duration::DAY;
    let started = time::OffsetDateTime::now_utc();

    admin
        .state
        .clock
        .advance(std::time::Duration::from_secs(10 * 86_400));
    make(&admin, "Standard", office_hours()).await;
    let premium = make(&admin, "Premium", office_hours()).await;
    let made = instant(&read(&admin, &premium).await["version"]["created_at"]);
    assert!(
        made >= started + 10 * day && made < started + 11 * day,
        "{made}"
    );

    admin
        .state
        .clock
        .advance(std::time::Duration::from_secs(10 * 86_400));
    let (status, json) = admin
        .call(
            "POST",
            &format!("/api/slas/{premium}/versions"),
            Some(office_hours()),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let edited = instant(&read(&admin, &premium).await["version"]["created_at"]);
    assert!(
        edited >= started + 20 * day && edited < started + 21 * day,
        "{edited}"
    );

    admin
        .state
        .clock
        .advance(std::time::Duration::from_secs(10 * 86_400));
    let (status, json) = admin
        .call("POST", &format!("/api/slas/{premium}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let retired = instant(&read(&admin, &premium).await["retired_at"]);
    assert!(
        retired >= started + 30 * day && retired < started + 31 * day,
        "{retired}"
    );
}

/// What the calculator of working time refuses or cannot count is refused with its sentence, as
/// an SLA is made and as it is edited, and nothing is kept: hours that do not close after they
/// open, a day with two intervals, a time counted in a coverage with no hours on any day, in
/// hours as in working days, and a time that reaches further than the calculator looks. Hours
/// not written as hours and minutes, a closed day that is no day of the calendar and a time of
/// less than 1 are refused too.
#[sqlx::test]
async fn what_the_calculator_cannot_count_is_refused(db: PgPool) {
    let admin = Client::new(&db).await;
    let standard = make(&admin, "Standard", office_hours()).await;
    let before = admin.get("/api/slas").await;
    let monday =
        |opens: &str, closes: &str| json!({"day": "monday", "opens": opens, "closes": closes});
    let hours = |amount: i64| json!({"amount": amount, "unit": "hours"});

    let cases = [
        (
            with_one_time(json!([monday("18:00", "08:30")]), hours(4), false),
            "The hours of a day must close after they open.",
        ),
        (
            with_one_time(json!([monday("09:00", "09:00")]), hours(4), false),
            "The hours of a day must close after they open.",
        ),
        (
            with_one_time(
                json!([monday("08:30", "12:00"), monday("14:00", "18:00")]),
                hours(4),
                false,
            ),
            "A day has one interval of hours at most, and Monday has two.",
        ),
        (
            with_one_time(json!([]), hours(4), false),
            "The solution time of normal tickets cannot be counted: the coverage has no hours on \
             any day.",
        ),
        (
            with_one_time(
                json!([]),
                json!({"amount": 1, "unit": "working_days"}),
                false,
            ),
            "The solution time of normal tickets cannot be counted: the coverage has no hours on \
             any day.",
        ),
        (
            with_one_time(
                json!([monday("09:00", "10:00")]),
                json!({"amount": 6000, "unit": "working_days"}),
                false,
            ),
            "The solution time of normal tickets cannot be counted: the working time reaches too \
             far to be counted.",
        ),
        (
            with_one_time(
                json!([monday("00:00", "00:00")]),
                json!({"amount": 2_000_000_000, "unit": "working_days"}),
                true,
            ),
            "The solution time of normal tickets cannot be counted: the working time reaches too \
             far to be counted.",
        ),
        (
            json!({
                "coverage": [],
                "national_holidays_closed": false,
                "times": {"urgent": {"first_response": {"amount": 30, "unit": "minutes"}}},
            }),
            "The first response time of urgent tickets cannot be counted: the coverage has no \
             hours on any day.",
        ),
        (
            with_one_time(json!([monday("08:30", "18:00")]), hours(0), false),
            "The solution time of normal tickets must be at least 1: leave it out for no deadline.",
        ),
        (
            with_one_time(json!([monday("8.30", "18:00")]), hours(4), false),
            "The hours of a day are written as hours and minutes, such as 08:30.",
        ),
        (
            with_one_time(json!([monday("08:30", "24:00")]), hours(4), false),
            "The hours of a day are written as hours and minutes, such as 08:30.",
        ),
        (
            json!({
                "coverage": [],
                "national_holidays_closed": false,
                "closed_days": ["2027-02-30"],
            }),
            "A closed day is written as year, month and day, such as 2027-06-29, and is a day of \
             the calendar.",
        ),
        (
            json!({
                "coverage": [],
                "national_holidays_closed": false,
                "closed_days": ["29/06/2027"],
            }),
            "A closed day is written as year, month and day, such as 2027-06-29, and is a day of \
             the calendar.",
        ),
    ];
    for (content, why) in cases {
        assert_eq!(
            answer(
                &admin,
                "POST",
                "/api/slas",
                Some(json!({"name": "Premium", "content": content}))
            )
            .await,
            conflict(why),
            "{content}"
        );
        assert_eq!(
            answer(
                &admin,
                "POST",
                &format!("/api/slas/{standard}/versions"),
                Some(content.clone())
            )
            .await,
            conflict(why),
            "{content}"
        );
    }
    assert_eq!(admin.get("/api/slas").await, before);
}

/// Every refusal of a name or of a content has a code, for the UI to say it in the agent's
/// language, and says which part of the SLA it is about, for the UI to say it there: the same as an
/// SLA is made and as it is renamed or edited. A retired SLA is refused as a whole.
#[sqlx::test]
async fn a_refusal_says_which_part_of_the_sla_it_is_about(db: PgPool) {
    let admin = Client::new(&db).await;
    make(&admin, "Standard", office_hours()).await;
    let premium = make(&admin, "Premium", office_hours()).await;
    let [rename, versions] = ["name", "versions"].map(|what| format!("/api/slas/{premium}/{what}"));
    let about = async |method: &str, uri: &str, body: &Value| {
        let (status, json) = admin.call(method, uri, Some(body.clone())).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        json!([json["code"], json["field"]])
    };

    for (name, code) in [
        (" ".to_owned(), "sla_name_missing"),
        ("x".repeat(101), "sla_name_too_long"),
        ("Gold\nSilver".to_owned(), "sla_name_not_on_one_line"),
        ("standard".to_owned(), "sla_name_taken"),
    ] {
        let expected = json!([code, "name"]);
        let made = json!({"name": name, "content": office_hours()});
        assert_eq!(about("POST", "/api/slas", &made).await, expected);
        assert_eq!(
            about("PUT", &rename, &json!({"name": name})).await,
            expected
        );
    }

    let day = |day: &str, opens: &str, closes: &str| json!({"day": day, "opens": opens, "closes": closes});
    let monday = || day("monday", "09:00", "10:00");
    let hours = |amount: i64| json!({"amount": amount, "unit": "hours"});
    let closed_days = |days: Vec<String>| json!({"coverage": [], "national_holidays_closed": false, "closed_days": days});
    let too_many = (0..1001).map(|n| format!("{}-01-{:02}", 2027 + n / 28, 1 + n % 28));
    for (content, code, field) in [
        (
            with_one_time(
                json!([monday(), day("friday", "9", "13:00")]),
                hours(4),
                false,
            ),
            "day_hours_not_written",
            "coverage.friday",
        ),
        (
            with_one_time(
                json!([monday(), day("friday", "13:00", "09:00")]),
                hours(4),
                false,
            ),
            "day_closes_before_it_opens",
            "coverage.friday",
        ),
        (
            with_one_time(
                json!([day("tuesday", "09:00", "10:00"), monday(), monday()]),
                hours(4),
                false,
            ),
            "day_with_two_intervals",
            "coverage.monday",
        ),
        (
            closed_days(vec!["2027-02-30".to_owned()]),
            "closed_day_not_a_day",
            "closed_days",
        ),
        (
            closed_days(too_many.collect()),
            "too_many_closed_days",
            "closed_days",
        ),
        (
            with_one_time(json!([monday()]), hours(0), false),
            "sla_time_under_one",
            "times.normal.solution",
        ),
        (
            json!({
                "coverage": [],
                "national_holidays_closed": false,
                "times": {"urgent": {"first_response": {"amount": 30, "unit": "minutes"}}},
            }),
            "sla_time_without_coverage",
            "times.urgent.first_response",
        ),
        (
            with_one_time(
                json!([monday()]),
                json!({"amount": 6000, "unit": "working_days"}),
                false,
            ),
            "sla_time_too_far",
            "times.normal.solution",
        ),
    ] {
        let expected = json!([code, field]);
        let made = json!({"name": "Gold", "content": content});
        assert_eq!(about("POST", "/api/slas", &made).await, expected);
        assert_eq!(about("POST", &versions, &content).await, expected);
    }

    let (status, json) = admin
        .call("POST", &format!("/api/slas/{premium}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let retired = json!(["retired_sla_changed", null]);
    assert_eq!(
        about("PUT", &rename, &json!({"name": "Gold"})).await,
        retired
    );
    assert_eq!(about("POST", &versions, &office_hours()).await, retired);
}

/// A version lists a thousand closed days at most, a day written twice counting once: more are
/// refused, as an SLA is made and as it is edited, and nothing is kept.
#[sqlx::test]
async fn more_closed_days_than_a_version_lists_are_refused(db: PgPool) {
    let admin = Client::new(&db).await;
    let days = |count: usize| -> Vec<String> {
        (0..count)
            .map(|n| format!("{}-01-{:02}", 2027 + n / 28, 1 + n % 28))
            .collect()
    };
    let content = |days: Vec<String>| json!({"coverage": [], "national_holidays_closed": false, "closed_days": days});
    let too_many = conflict("An SLA lists at most 1000 closed days.");

    assert_eq!(
        answer(
            &admin,
            "POST",
            "/api/slas",
            Some(json!({"name": "Standard", "content": content(days(1001))}))
        )
        .await,
        too_many
    );
    assert_eq!(admin.get("/api/slas").await, json!([]));
    // A thousand days, one of them written twice.
    let mut repeated = days(1000);
    repeated.push("2027-01-01".to_owned());
    let standard = make(&admin, "Standard", content(repeated)).await;
    assert_eq!(
        read(&admin, &standard).await["version"]["content"]["closed_days"],
        json!(days(1000))
    );

    assert_eq!(
        answer(
            &admin,
            "POST",
            &format!("/api/slas/{standard}/versions"),
            Some(content(days(1001)))
        )
        .await,
        too_many
    );
    assert_eq!(read(&admin, &standard).await["version"]["number"], 1);
}

/// What the calculator counts is kept as it was given: a coverage with no hours whose only time
/// counts at all hours, in working days, a coverage with no time at all, and a day covered up to
/// midnight.
#[sqlx::test]
async fn what_the_calculator_counts_is_kept(db: PgPool) {
    let admin = Client::new(&db).await;
    let nothing = json!({"first_response": null, "solution": null, "at_all_hours": false});
    let on_call = make(
        &admin,
        "On call",
        with_one_time(
            json!([]),
            json!({"amount": 2, "unit": "working_days"}),
            true,
        ),
    )
    .await;
    let no_times = make(
        &admin,
        "No times",
        json!({"coverage": [], "national_holidays_closed": false}),
    )
    .await;
    let evenings = make(
        &admin,
        "Evenings",
        with_one_time(
            json!([{"day": "friday", "opens": "18:00", "closes": "00:00"}]),
            json!({"amount": 1, "unit": "working_days"}),
            false,
        ),
    )
    .await;

    let content = read(&admin, &on_call).await["version"]["content"].clone();
    assert_eq!(content["coverage"], json!([]));
    assert_eq!(
        content["times"]["normal"],
        json!({
            "first_response": null,
            "solution": {"amount": 2, "unit": "working_days"},
            "at_all_hours": true,
        })
    );
    assert_eq!(
        read(&admin, &no_times).await["version"]["content"],
        json!({
            "coverage": [],
            "national_holidays_closed": false,
            "closed_days": [],
            "times": {"low": nothing, "normal": nothing, "high": nothing, "urgent": nothing},
        })
    );
    let content = read(&admin, &evenings).await["version"]["content"].clone();
    assert_eq!(
        content["coverage"],
        json!([{"day": "friday", "opens": "18:00", "closes": "00:00"}])
    );
    assert_eq!(
        content["times"]["normal"]["solution"],
        json!({"amount": 1, "unit": "working_days"})
    );
}

/// An SLA that does not exist is not found, whatever is asked of it and whatever it is asked
/// with: a content that would be refused does not answer before the SLA is looked for, nor
/// before a retired SLA is refused as one.
#[sqlx::test]
async fn an_sla_is_looked_for_before_its_new_content_is_read(db: PgPool) {
    let admin = Client::new(&db).await;
    make(&admin, "Standard", office_hours()).await;
    let premium = make(&admin, "Premium", office_hours()).await;
    let (status, json) = admin
        .call("POST", &format!("/api/slas/{premium}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let uncountable = with_one_time(json!([]), json!({"amount": 4, "unit": "hours"}), false);

    assert_eq!(
        answer(
            &admin,
            "POST",
            &format!("/api/slas/{}/versions", Uuid::new_v4()),
            Some(uncountable.clone())
        )
        .await,
        (StatusCode::NOT_FOUND, "SLA not found.".to_owned())
    );
    assert_eq!(
        answer(
            &admin,
            "POST",
            &format!("/api/slas/{premium}/versions"),
            Some(uncountable)
        )
        .await,
        conflict("A retired SLA is not edited.")
    );
    // A name is read after the SLA is looked for, likewise.
    assert_eq!(
        answer(
            &admin,
            "PUT",
            &format!("/api/slas/{}/name", Uuid::new_v4()),
            Some(json!({"name": " "}))
        )
        .await,
        (StatusCode::NOT_FOUND, "SLA not found.".to_owned())
    );
    assert_eq!(
        answer(
            &admin,
            "PUT",
            &format!("/api/slas/{premium}/name"),
            Some(json!({"name": " "}))
        )
        .await,
        conflict("A retired SLA is not renamed.")
    );
}

/// An SLA that does not exist is not found, whatever is asked of it.
#[sqlx::test]
async fn an_sla_that_does_not_exist_is_not_found(db: PgPool) {
    let admin = Client::new(&db).await;
    make(&admin, "Standard", office_hours()).await;
    let nobody = Uuid::new_v4();
    for (method, action, body) in [
        ("PUT", "name", Some(json!({"name": "Gold"}))),
        ("POST", "versions", Some(office_hours())),
        ("POST", "default", None),
        ("POST", "retire", None),
    ] {
        assert_eq!(
            answer(
                &admin,
                method,
                &format!("/api/slas/{nobody}/{action}"),
                body
            )
            .await,
            (StatusCode::NOT_FOUND, "SLA not found.".to_owned()),
            "{action}"
        );
    }
    assert_eq!(names(&admin).await, ["Standard (default)"]);
}

/// The settings start as the upgrade leaves them: Italy, Europe/Rome, 90% of deadlines to respect
/// and at risk under 25%. An agent who manages SLAs changes them, and making or editing an SLA
/// afterwards leaves them alone, as changing them leaves the SLAs alone.
#[sqlx::test]
async fn the_settings_are_read_and_changed(db: PgPool) {
    let admin = Client::new(&db).await;
    assert_eq!(
        admin.get("/api/sla-settings").await,
        json!({
            "country": "IT",
            "time_zone": "Europe/Rome",
            "deadlines_to_respect_percent": 90,
            "at_risk_below_percent": 25,
        })
    );
    make(&admin, "Standard", office_hours()).await;
    let slas = admin.get("/api/slas").await;

    let changed = json!({
        "country": "IT",
        "time_zone": "Europe/Lisbon",
        "deadlines_to_respect_percent": 95,
        "at_risk_below_percent": 10,
    });
    let (status, json) = admin
        .call("PUT", "/api/sla-settings", Some(changed.clone()))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(admin.get("/api/sla-settings").await, changed);
    // Nothing is counted again: the SLAs read as they did.
    assert_eq!(admin.get("/api/slas").await, slas);

    make(&admin, "Premium", office_hours()).await;
    assert_eq!(admin.get("/api/sla-settings").await, changed);
}

/// Settings the product cannot work with are refused with a sentence, and nothing changes: a time
/// zone the time-zone database does not have by that name, letter for letter, and values outside
/// their range. A country the product does not know is no value of the request at all.
#[sqlx::test]
async fn settings_the_product_cannot_work_with_are_refused(db: PgPool) {
    let admin = Client::new(&db).await;
    let before = admin.get("/api/sla-settings").await;
    let with = |field: &str, value: Value| {
        let mut settings = before.clone();
        settings[field] = value;
        settings
    };
    let unknown_zone = "The time zone is not one the product knows: give its name in the IANA \
                        time-zone database, letter for letter, such as Europe/Rome.";

    let (zone, share, threshold) = (
        "unknown_time_zone",
        "share_to_respect_out_of_range",
        "at_risk_out_of_range",
    );
    for (settings, why, coded) in [
        (
            with("time_zone", json!("Europe/Atlantis")),
            unknown_zone,
            zone,
        ),
        (with("time_zone", json!("europe/rome")), unknown_zone, zone),
        (with("time_zone", json!("")), unknown_zone, zone),
        (
            with("deadlines_to_respect_percent", json!(0)),
            "The share of deadlines to respect goes from 1 to 100 percent.",
            share,
        ),
        (
            with("deadlines_to_respect_percent", json!(101)),
            "The share of deadlines to respect goes from 1 to 100 percent.",
            share,
        ),
        (
            with("at_risk_below_percent", json!(-1)),
            "The threshold for at risk goes from 0 to 100 percent.",
            threshold,
        ),
        (
            with("at_risk_below_percent", json!(101)),
            "The threshold for at risk goes from 0 to 100 percent.",
            threshold,
        ),
    ] {
        assert_eq!(
            answer(&admin, "PUT", "/api/sla-settings", Some(settings.clone())).await,
            conflict(why),
            "{settings}"
        );
        assert_eq!(
            code(&admin, "PUT", "/api/sla-settings", Some(settings.clone())).await,
            coded,
            "{settings}"
        );
    }
    let (status, json) = admin
        .call(
            "PUT",
            "/api/sla-settings",
            Some(with("country", json!("FR"))),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(admin.get("/api/sla-settings").await, before);
}

/// A time zone the core no longer knows, as after its database of time zones changed, does not keep
/// the other settings from changing: sent back as it is, it stays. Another one it does not know is
/// refused, and nothing changes.
#[sqlx::test]
async fn a_time_zone_no_longer_known_does_not_keep_the_other_settings(db: PgPool) {
    let admin = Client::new(&db).await;
    sqlx::query("UPDATE installation_settings SET time_zone = 'Europe/Atlantis'")
        .execute(&db)
        .await
        .unwrap();
    let mut settings = admin.get("/api/sla-settings").await;
    settings["deadlines_to_respect_percent"] = json!(95);
    let put = |settings: &Value| Some(settings.clone());
    let (status, json) = admin.call("PUT", "/api/sla-settings", put(&settings)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(admin.get("/api/sla-settings").await, settings);

    let mut unknown = settings.clone();
    unknown["time_zone"] = json!("Europe/Lemuria");
    assert_eq!(
        code(&admin, "PUT", "/api/sla-settings", put(&unknown)).await,
        "unknown_time_zone"
    );
    assert_eq!(admin.get("/api/sla-settings").await, settings);
    // Until it is set again no SLA can be counted: which of the two is wrong has a code of its own.
    let made = json!({"name": "Standard", "content": office_hours()});
    assert_eq!(
        code(&admin, "POST", "/api/slas", put(&made)).await,
        "installation_time_zone_unknown"
    );
    settings["time_zone"] = json!("Europe/Rome");
    let (status, json) = admin.call("PUT", "/api/sla-settings", put(&settings)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
}

/// The calls that need the permission to manage SLAs, on the SLA `id`: those that change the SLAs or
/// the settings, and the one that tells how a draft would have gone.
fn changes(id: &str) -> Vec<(&'static str, String, Option<Value>)> {
    vec![
        (
            "POST",
            "/api/slas".to_owned(),
            Some(json!({"name": "Premium", "content": office_hours()})),
        ),
        (
            "PUT",
            format!("/api/slas/{id}/name"),
            Some(json!({"name": "Gold"})),
        ),
        (
            "POST",
            format!("/api/slas/{id}/versions"),
            Some(office_hours()),
        ),
        (
            "POST",
            format!("/api/slas/{id}/what-if"),
            Some(office_hours()),
        ),
        ("POST", format!("/api/slas/{id}/default"), None),
        ("POST", format!("/api/slas/{id}/retire"), None),
        (
            "PUT",
            "/api/sla-settings".to_owned(),
            Some(json!({
                "country": "IT",
                "time_zone": "Europe/Lisbon",
                "deadlines_to_respect_percent": 95,
                "at_risk_below_percent": 10,
            })),
        ),
    ]
}

/// An agent whose role does not allow managing SLAs, with every other permission and access to
/// all customers, is refused on every call that changes them or the settings, and reads both as
/// every agent does. Nothing changes.
#[sqlx::test]
async fn managing_slas_needs_its_permission(db: PgPool) {
    let admin = Client::new(&db).await;
    let standard = make(&admin, "Standard", office_hours()).await;
    let other = make(&admin, "Other", office_hours()).await;
    let others: Vec<Permission> = Permission::ALL
        .into_iter()
        .filter(|p| *p != Permission::ManageSlas)
        .collect();
    let ines = agent_with(&db, "ines@northgate.test", &others, &CustomerAccess::All).await;
    let (slas, settings) = (
        admin.get("/api/slas").await,
        admin.get("/api/sla-settings").await,
    );

    for (method, uri, body) in changes(&other) {
        assert_eq!(
            answer(&ines, method, &uri, body).await,
            (
                StatusCode::FORBIDDEN,
                "Your role does not allow managing SLAs.".to_owned()
            ),
            "{method} {uri}"
        );
    }
    assert_eq!(ines.get("/api/slas").await, slas);
    assert_eq!(ines.get("/api/sla-settings").await, settings);
    assert_eq!(read(&ines, &standard).await["is_default"], true);
}

/// An agent whose role allows managing SLAs and nothing else and who has access to all customers,
/// without being an Administrator, succeeds at each call that changes the SLAs or the settings.
#[sqlx::test]
async fn an_agent_who_manages_slas_does_all_of_it(db: PgPool) {
    let ines = agent_with(
        &db,
        "ines@northgate.test",
        &[Permission::ManageSlas],
        &CustomerAccess::All,
    )
    .await;
    let standard = make(&ines, "Standard", office_hours()).await;
    let other = make(&ines, "Other", office_hours()).await;

    // Each call of `changes`, with the default passed to the other SLA and the first one retired.
    let mut calls = changes(&other);
    let retire = calls
        .iter_mut()
        .find(|(_, uri, _)| uri.ends_with("/retire"))
        .unwrap();
    retire.1 = format!("/api/slas/{standard}/retire");
    for (method, uri, body) in calls {
        let (status, json) = ines.call(method, &uri, body).await;
        assert!(status.is_success(), "{method} {uri}: {status} {json}");
    }
    assert_eq!(
        names(&ines).await,
        ["Gold (default)", "Premium", "Standard (retired)"]
    );
    assert_eq!(read(&ines, &other).await["version"]["number"], 2);
    assert_eq!(
        ines.get("/api/sla-settings").await["time_zone"],
        "Europe/Lisbon"
    );
}

/// An agent limited to some customers whose role allows managing SLAs is refused on every call
/// that changes them or the settings, for an SLA that exists as for one that does not, as SLAs
/// belong to the whole help desk; they read the SLAs and the settings whole, as every agent does,
/// also with a role that allows nothing. Only how many customers have an SLA is of their customers.
/// Nothing changes.
#[sqlx::test]
async fn a_limited_agent_reads_the_slas_and_the_settings_and_changes_neither(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::customer(&db, "Oakmont").await;
    make(&admin, "Standard", office_hours()).await;
    let other = make(&admin, "Other", office_hours()).await;
    let (slas, settings) = (
        admin.get("/api/slas").await,
        admin.get("/api/sla-settings").await,
    );
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &Permission::ALL,
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let noel = agent_with(
        &db,
        "noel@northgate.test",
        &[],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    for id in [other, Uuid::new_v4().to_string()] {
        for (method, uri, body) in changes(&id) {
            assert_eq!(
                answer(&lena, method, &uri, body).await,
                (
                    StatusCode::FORBIDDEN,
                    "Only an agent with access to all customers can manage SLAs.".to_owned()
                ),
                "{method} {uri}"
            );
        }
    }
    let mut of_theirs = slas.clone();
    of_theirs[1]["customers"] = json!(1);
    for agent in [&lena, &noel] {
        assert_eq!(agent.get("/api/slas").await, of_theirs);
        assert_eq!(agent.get("/api/sla-settings").await, settings);
    }
    assert_eq!(admin.get("/api/slas").await, slas);
    assert_eq!(admin.get("/api/sla-settings").await, settings);
}

/// Each SLA says how many customers have it: the default those on the default and those that have
/// it by name, another those that have it by name, a retired one those that keep it. A customer
/// with none counts nowhere, nor does an offboarded one. The count follows
/// the default as it changes hands. For a limited agent it is of their customers only, and none for
/// one with no customers.
#[sqlx::test]
async fn an_sla_says_how_many_customers_have_it(db: PgPool) {
    let admin = Client::new(&db).await;
    let standard = make(&admin, "Standard", office_hours()).await;
    let premium = make(&admin, "Premium", office_hours()).await;
    let counted = |premium: i64, standard: i64| {
        vec![
            ("Premium".to_owned(), premium),
            ("Standard".to_owned(), standard),
        ]
    };
    assert_eq!(customers(&admin).await, counted(0, 0));

    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::customer(&db, "Oakmont").await;
    let elmwood = testing::customer(&db, "Elmwood").await;
    let ashford = testing::customer(&db, "Ashford").await;
    let hazelton = testing::customer(&db, "Hazelton").await;
    for (customer, choice) in [
        (brightfield, json!({"choice": "named", "sla_id": premium})),
        (elmwood, json!({"choice": "named", "sla_id": standard})),
        (ashford, json!({"choice": "none"})),
    ] {
        let uri = format!("/api/customers/{customer}/sla");
        let (status, json) = admin.call("PUT", &uri, Some(choice)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    }
    // Oakmont and Hazelton are on the default.
    assert_eq!(customers(&admin).await, counted(1, 3));
    crate::customers::offboard(&db, hazelton).await.unwrap();
    assert_eq!(customers(&admin).await, counted(1, 2));

    let limited = |email, only| {
        let db = &db;
        async move { agent_with(db, email, &[], &CustomerAccess::Only(only)).await }
    };
    let lena = limited("lena@northgate.test", vec![brightfield, elmwood, hazelton]).await;
    let noel = limited("noel@northgate.test", vec![]).await;
    assert_eq!(customers(&lena).await, counted(1, 1));
    assert_eq!(customers(&noel).await, counted(0, 0));

    let (status, json) = admin
        .call("POST", &format!("/api/slas/{premium}/default"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(customers(&admin).await, counted(2, 1));
    let (status, json) = admin
        .call("POST", &format!("/api/slas/{standard}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(customers(&admin).await, counted(2, 1));
    assert_eq!(customers(&lena).await, counted(1, 1));
}

/// Nobody reads the SLAs or the settings, or changes them, without being signed in as an agent:
/// not who is signed out, and not an add-on with its token, with every scope there is.
#[sqlx::test]
async fn the_slas_are_only_for_who_is_signed_in_as_an_agent(db: PgPool) {
    let admin = Client::new(&db).await;
    let standard = make(&admin, "Standard", office_hours()).await;
    let (slas, settings) = (
        admin.get("/api/slas").await,
        admin.get("/api/sla-settings").await,
    );
    let nobody = Client::anonymous(crate::http::AppState::for_tests(&db));
    let watchtower = addon(&db, &admin, "watchtower", crate::addons::SCOPES).await;

    for client in [&nobody, &watchtower] {
        for uri in ["/api/slas", "/api/sla-settings"] {
            let (status, json) = client.call("GET", uri, None).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "GET {uri}: {json}");
        }
        for (method, uri, body) in changes(&standard) {
            let (status, json) = client.call(method, &uri, body).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}: {json}");
        }
    }
    assert_eq!(admin.get("/api/slas").await, slas);
    assert_eq!(admin.get("/api/sla-settings").await, settings);
}

/// How many SLAs that are not retired are the default, and how many are not retired.
async fn defaults(api: &Client) -> (usize, usize) {
    let slas = api.get("/api/slas").await;
    let kept: Vec<&Value> = slas
        .as_array()
        .unwrap()
        .iter()
        .filter(|sla| sla["retired_at"].is_null())
        .collect();
    (
        kept.iter().filter(|sla| sla["is_default"] == true).count(),
        kept.len(),
    )
}

/// Exactly one SLA is the default also when the changes come at the same moment: of several
/// SLAs made at once on an empty list one becomes the default; when each is made the default at
/// once one ends up being it; and when each is retired at once while another is made the default,
/// every one but the default is retired or refused, and the default stays.
#[sqlx::test]
async fn one_sla_is_the_default_whatever_is_asked_at_the_same_moment(db: PgPool) {
    let admin = Client::new(&db).await;
    let made = futures_util::future::join_all((0..6).map(|n| {
        let admin = &admin;
        async move { make(admin, &format!("SLA {n}"), office_hours()).await }
    }))
    .await;
    assert_eq!(defaults(&admin).await, (1, 6));

    let answers = futures_util::future::join_all(made.iter().map(|id| {
        let uri = format!("/api/slas/{id}/default");
        let admin = &admin;
        async move { admin.call("POST", &uri, None).await.0 }
    }))
    .await;
    assert_eq!(answers, [StatusCode::NO_CONTENT; 6]);
    assert_eq!(defaults(&admin).await, (1, 6));

    let answers = futures_util::future::join_all(made.iter().flat_map(|id| {
        ["retire", "default"].map(|action| {
            let uri = format!("/api/slas/{id}/{action}");
            let admin = &admin;
            async move { (action, admin.call("POST", &uri, None).await.0) }
        })
    }))
    .await;
    let retired = answers
        .iter()
        .filter(|answer| **answer == ("retire", StatusCode::NO_CONTENT))
        .count();
    for (action, status) in answers {
        assert!(
            [StatusCode::NO_CONTENT, StatusCode::CONFLICT].contains(&status),
            "{action}: {status}"
        );
    }
    assert_eq!(defaults(&admin).await, (1, 6 - retired));
}

/// Managing SLAs is one of the permissions the product defines, which the list every role's
/// permissions are chosen from gives after managing topics.
#[sqlx::test]
async fn managing_slas_is_on_the_list_of_permissions(db: PgPool) {
    let admin = Client::new(&db).await;
    let permissions = admin.get("/api/admin/permissions").await;
    let names: Vec<&str> = permissions
        .as_array()
        .unwrap()
        .iter()
        .map(|permission| permission.as_str().unwrap())
        .collect();
    let at = names.iter().position(|name| *name == "slas.manage");
    assert_eq!(
        at.map(|at| names[at - 1]),
        Some("topics.manage"),
        "{names:?}"
    );
}

/// Changes that cross on a name or on one SLA end cleanly, as each takes its turn. Of several
/// SLAs made at once with one name, in whatever case, one is made and the others are refused as
/// a name taken is; of two SLAs renamed at once to one name, one is and the other is refused
/// likewise; and the edits of one SLA made at once each make a version, numbered one after the
/// other.
#[sqlx::test]
async fn changes_that_cross_on_a_name_or_an_sla_end_cleanly(db: PgPool) {
    let admin = Client::new(&db).await;
    let taken = |name: &str| conflict(&format!("There is already an SLA called {name}."));

    let spellings = [
        "Standard", "standard", "STANDARD", "StAnDaRd", "sTANDARD", "standarD",
    ];
    let answers = futures_util::future::join_all(spellings.map(|name| {
        let admin = &admin;
        async move {
            let body = json!({"name": name, "content": office_hours()});
            (name, answer(admin, "POST", "/api/slas", Some(body)).await)
        }
    }))
    .await;
    let made: Vec<_> = answers
        .iter()
        .filter(|(_, (status, _))| *status == StatusCode::CREATED)
        .collect();
    assert_eq!(made.len(), 1, "{answers:?}");
    for (name, answer) in &answers {
        assert!(
            answer.0 == StatusCode::CREATED || *answer == taken(name),
            "{name}: {answer:?}"
        );
    }
    assert_eq!(defaults(&admin).await, (1, 1));

    let silver = make(&admin, "Silver", office_hours()).await;
    let bronze = make(&admin, "Bronze", office_hours()).await;
    let answers = futures_util::future::join_all([&silver, &bronze].map(|id| {
        let uri = format!("/api/slas/{id}/name");
        let admin = &admin;
        async move { answer(admin, "PUT", &uri, Some(json!({"name": "Gold"}))).await }
    }))
    .await;
    let mut statuses: Vec<StatusCode> = answers.iter().map(|answer| answer.0).collect();
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::NO_CONTENT, StatusCode::CONFLICT],
        "{answers:?}"
    );
    assert!(answers.contains(&taken("Gold")), "{answers:?}");

    let answers = futures_util::future::join_all((0..6).map(|_| {
        let uri = format!("/api/slas/{silver}/versions");
        let admin = &admin;
        async move { admin.call("POST", &uri, Some(office_hours())).await.0 }
    }))
    .await;
    assert_eq!(answers, [StatusCode::CREATED; 6]);
    assert_eq!(read(&admin, &silver).await["version"]["number"], 7);
}
