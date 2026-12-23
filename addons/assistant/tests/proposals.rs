//! Each event against a fake core and a fake model on local ports: the right proposals reach
//! the core, and an unusable answer from the model reaches it as no proposal at all.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use hd_addon_sdk::api::Priority;
use hd_addon_sdk::events::{HEADER_SIGNATURE, HEADER_TIMESTAMP};
use hd_addon_sdk::{Client, Content, Envelope, Rationale, Target, Triage, Verifier, signature};
use hd_assistant::config::{ModelSettings, Provider};
use hd_assistant::model::Model;
use hd_assistant::{Assistant, Proposed, server};
use serde_json::{Value, json};
use uuid::Uuid;

const TOKEN: &str = "assistant-test-token";
const BRIGHTFIELD: &str = "0e7b6a52-5d0f-4d5e-8a8e-3f2b1c0d9e8f";
const NORTHGATE: &str = "1f8c7b63-6e10-4e6f-9b9f-4a3c2d1e0f90";
const PC: &str = "5a1d0c3e-7b2f-4e6a-9c8d-1f0e2d3c4b5a";
const PRINTER: &str = "6b2e1d4f-8c30-4f7b-8d9e-2a1f3e4d5c6b";
const HOSTED_MAIL: &str = "8c9d0e1f-2a3b-4c5d-9e6f-7a8b9c0d1e2f";
const BACKUP: &str = "9d0e1f2a-3b4c-4d5e-8f6a-7b8c9d0e1f2a";
const MESSAGE: &str = "7b8c9d0e-1f2a-4b3c-8d5e-6f7a8b9c0d1e";

fn uuid(s: &str) -> Uuid {
    Uuid::parse_str(s).unwrap()
}

// ----- the fake core -----

#[derive(Default)]
struct Core {
    tickets: HashMap<i64, Value>,
    /// Open tickets by requester address.
    of_requester: HashMap<String, Value>,
    /// Ticket numbers on which every proposal is refused, as if just closed.
    refuse_on: Vec<i64>,
    /// The topics agents can give; none unless a test sets them.
    topics: Vec<Value>,
    /// Whether the core predates topics, and so does not know `/api/addon/topics`.
    without_topics: bool,
    proposals: Vec<Value>,
    calls: Vec<String>,
}

type SharedCore = Arc<Mutex<Core>>;

fn authorized(headers: &HeaderMap) -> bool {
    headers.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {TOKEN}"))
}

fn problem(status: StatusCode, sentence: &str) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": sentence })))
}

async fn start(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    url
}

async fn fake_core(core: SharedCore) -> String {
    async fn customers(
        State(core): State<SharedCore>,
        headers: HeaderMap,
    ) -> (StatusCode, Json<Value>) {
        if !authorized(&headers) {
            return problem(StatusCode::UNAUTHORIZED, "Not signed in.");
        }
        core.lock().unwrap().calls.push("customers".into());
        (
            StatusCode::OK,
            Json(json!([
                {"id": BRIGHTFIELD, "name": "Brightfield", "is_help_desk": false,
                 "domains": ["brightfield.test"]},
                {"id": NORTHGATE, "name": "Northgate Studio", "is_help_desk": true,
                 "domains": ["northgate.test"]}
            ])),
        )
    }
    async fn assets(State(core): State<SharedCore>, Path(id): Path<Uuid>) -> Json<Value> {
        core.lock().unwrap().calls.push(format!("assets {id}"));
        if id != uuid(BRIGHTFIELD) {
            return Json(json!([]));
        }
        Json(json!([
            {"id": PC, "customer_id": BRIGHTFIELD, "customer_name": "Brightfield",
             "kind": "computer", "name": "PC-0042", "source_addon": null, "retired_at": null},
            {"id": PRINTER, "customer_id": BRIGHTFIELD, "customer_name": "Brightfield",
             "kind": "printer", "name": "Printer on the second floor", "source_addon": null,
             "retired_at": null}
        ]))
    }
    async fn services(State(core): State<SharedCore>, Path(id): Path<Uuid>) -> Json<Value> {
        core.lock().unwrap().calls.push(format!("services {id}"));
        if id != uuid(BRIGHTFIELD) {
            return Json(json!([]));
        }
        Json(json!([
            {"id": HOSTED_MAIL, "name": "Posta ospitata", "description": "Caselle gestite",
             "customers": 3, "retired_at": null},
            {"id": BACKUP, "name": "Backup notturno", "description": "", "customers": 2,
             "retired_at": null}
        ]))
    }
    async fn tickets(
        State(core): State<SharedCore>,
        Query(q): Query<HashMap<String, String>>,
    ) -> Json<Value> {
        let core = core.lock().unwrap();
        let email = q.get("requester_email").cloned().unwrap_or_default();
        Json(core.of_requester.get(&email).cloned().unwrap_or(json!([])))
    }
    async fn ticket(
        State(core): State<SharedCore>,
        Path(number): Path<i64>,
    ) -> (StatusCode, Json<Value>) {
        let mut core = core.lock().unwrap();
        core.calls.push(format!("ticket {number}"));
        match core.tickets.get(&number) {
            Some(t) => (StatusCode::OK, Json(t.clone())),
            None => problem(StatusCode::NOT_FOUND, "Ticket not found."),
        }
    }
    async fn propose(
        State(core): State<SharedCore>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        if !authorized(&headers) {
            return problem(StatusCode::UNAUTHORIZED, "Not signed in.");
        }
        let mut core = core.lock().unwrap();
        if let Some(n) = body["ticket_number"].as_i64()
            && core.refuse_on.contains(&n)
        {
            return problem(StatusCode::CONFLICT, "The ticket is closed.");
        }
        core.proposals.push(body);
        (StatusCode::CREATED, Json(json!({"id": Uuid::new_v4()})))
    }
    async fn topics(
        State(core): State<SharedCore>,
        headers: HeaderMap,
    ) -> (StatusCode, Json<Value>) {
        if !authorized(&headers) {
            return problem(StatusCode::UNAUTHORIZED, "Not signed in.");
        }
        let mut core = core.lock().unwrap();
        core.calls.push("topics".into());
        if core.without_topics {
            return problem(StatusCode::NOT_FOUND, "Not found.");
        }
        (StatusCode::OK, Json(Value::from(core.topics.clone())))
    }
    async fn whoami(State(core): State<SharedCore>) -> Json<Value> {
        core.lock().unwrap().calls.push("whoami".into());
        Json(
            json!({"name": "assistant", "scopes": ["directory:read", "tickets:read",
            "proposals:write"], "languages": ["en", "it"]}),
        )
    }
    async fn give_display_name(
        State(core): State<SharedCore>,
        Json(body): Json<Value>,
    ) -> StatusCode {
        let given = body["display_name"].as_str().unwrap_or_default();
        core.lock()
            .unwrap()
            .calls
            .push(format!("display-name {given}"));
        StatusCode::NO_CONTENT
    }
    let app = Router::new()
        .route("/api/addon/whoami", get(whoami))
        .route("/api/addon/display-name", put(give_display_name))
        .route("/api/addon/customers", get(customers))
        .route("/api/addon/customers/{id}/assets", get(assets))
        .route("/api/addon/customers/{id}/services", get(services))
        .route("/api/addon/topics", get(topics))
        .route("/api/addon/tickets", get(tickets))
        .route("/api/addon/tickets/{number}", get(ticket))
        .route("/api/addon/proposals", post(propose))
        .with_state(core);
    start(app).await
}

fn ticket_json(
    number: i64,
    state: &str,
    requester: bool,
    linked: &[&str],
    last_from: &str,
) -> Value {
    let linked: Vec<Value> = linked
        .iter()
        .map(|id| json!({"id": id, "kind": "computer", "name": "PC-0042"}))
        .collect();
    let mut timeline = vec![
        json!({
            "kind": "message", "id": Uuid::new_v4(), "direction": "inbound",
            "from_address": "ada@brightfield.test", "from_name": "Ada Ferrini", "to_address": null,
            "author_name": null, "subject": "PC will not start",
            "body_text": "Buongiorno, il PC-0042 mostra solo uno schermo nero e non posso lavorare.",
            "created_at": "2026-11-21T09:00:00Z", "sent_at": null, "last_error": null,
            "gave_up": false
        }),
        json!({
            "kind": "note", "id": Uuid::new_v4(), "author_name": "Marco Lenti",
            "body": "Internal: the customer is late with payments.", "created_at": "2026-11-21T09:01:00Z"
        }),
    ];
    if last_from == "help desk" {
        timeline.push(json!({
            "kind": "message", "id": Uuid::new_v4(), "direction": "outbound",
            "from_address": "helpdesk@helpdesk.test", "from_name": null,
            "to_address": "ada@brightfield.test", "author_name": "Marco Lenti",
            "subject": "Re: PC will not start", "body_text": "We are looking into it.",
            "created_at": "2026-11-21T09:02:00Z", "sent_at": null, "last_error": null,
            "gave_up": false
        }));
    }
    json!({
        "id": Uuid::new_v4(), "number": number, "title": "PC will not start", "state": state,
        "priority": "normal",
        "customer": {"id": BRIGHTFIELD, "name": "Brightfield", "is_help_desk": false},
        "requester": if requester {
            json!({"id": Uuid::new_v4(), "email": "ada@brightfield.test", "name": "Ada Ferrini",
                   "ticket_count": 1})
        } else { Value::Null },
        "assignee": null, "assets": linked, "services": [], "parent": null, "children": [],
        "proposals": [], "created_at": "2026-11-21T09:00:00Z",
        "updated_at": "2026-11-21T09:00:00Z", "timeline": timeline
    })
}

// ----- the fake model -----

#[derive(Default)]
struct ModelServer {
    /// Answers given in order: a status and a body.
    answers: VecDeque<(u16, Value)>,
    /// What each request carried.
    requests: Vec<(HeaderMap, Value)>,
    /// How long each answer takes.
    delay: Duration,
    /// Calls being answered now, and the most there ever were at once.
    in_flight: usize,
    max_in_flight: usize,
}

type SharedModel = Arc<Mutex<ModelServer>>;

async fn fake_model(model: SharedModel) -> String {
    async fn answer(
        State(model): State<SharedModel>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        let (status, body, delay) = {
            let mut m = model.lock().unwrap();
            m.requests.push((headers, body));
            m.in_flight += 1;
            m.max_in_flight = m.max_in_flight.max(m.in_flight);
            let (status, body) = m.answers.pop_front().unwrap_or((
                500,
                json!({"type": "error", "error": {"type": "api_error",
                    "message": "no answer queued"}}),
            ));
            (status, body, m.delay)
        };
        tokio::time::sleep(delay).await;
        model.lock().unwrap().in_flight -= 1;
        (StatusCode::from_u16(status).unwrap(), Json(body))
    }
    let app = Router::new()
        .route("/v1/messages", post(answer))
        .route("/v1/chat/completions", post(answer))
        .with_state(model);
    start(app).await
}

/// A Messages API response whose text is `text`, after an (omitted) thinking block.
fn claude_text(text: &str) -> (u16, Value) {
    (
        200,
        json!({
            "id": "msg_test", "type": "message", "role": "assistant", "model": "claude-opus-5-5",
            "stop_reason": "end_turn", "stop_details": null,
            "content": [
                {"type": "thinking", "thinking": "", "signature": "c2lnbmF0dXJl"},
                {"type": "text", "text": text}
            ],
            "usage": {"input_tokens": 900, "output_tokens": 120}
        }),
    )
}

fn claude(answer: Value) -> (u16, Value) {
    claude_text(&answer.to_string())
}

// ----- the setup -----

struct World {
    core: SharedCore,
    model: SharedModel,
    assistant: Arc<Assistant>,
}

async fn world(provider: Provider) -> World {
    world_with(provider, 4).await
}

/// A world whose Assistant makes at most `concurrency` model calls at once.
async fn world_with(provider: Provider, concurrency: usize) -> World {
    let core: SharedCore = Arc::default();
    let model: SharedModel = Arc::default();
    let core_url = fake_core(core.clone()).await;
    let model_url = fake_model(model.clone()).await;
    let anthropic = provider == Provider::Anthropic;
    let settings = ModelSettings {
        provider,
        url: if anthropic {
            model_url
        } else {
            format!("{model_url}/v1")
        },
        model: if anthropic {
            "claude-opus-5-5".into()
        } else {
            "a-local-model".into()
        },
        api_key: Some("model-test-key".into()),
        effort: anthropic.then(|| "medium".into()),
        azure_api_version: None,
        thinking: None,
        concurrency,
    };
    let assistant = Arc::new(Assistant::new(
        Client::new(&core_url, TOKEN).unwrap(),
        Model::new(settings)
            .unwrap()
            .with_retry_delays(vec![Duration::ZERO]),
    ));
    World {
        core,
        model,
        assistant,
    }
}

impl World {
    fn answer(&self, answer: (u16, Value)) -> &Self {
        self.model.lock().unwrap().answers.push_back(answer);
        self
    }

    fn requests(&self) -> Vec<(HeaderMap, Value)> {
        self.model.lock().unwrap().requests.clone()
    }

    fn posted(&self) -> Vec<Value> {
        self.core.lock().unwrap().proposals.clone()
    }

    async fn process(&self, kind: &str, data: Value) -> Vec<Proposed> {
        self.assistant.process(&envelope(kind, data)).await.unwrap()
    }
}

fn envelope(kind: &str, data: Value) -> Envelope {
    serde_json::from_value(json!({
        "id": Uuid::new_v4(), "kind": kind, "created_at": "2026-11-21T09:00:00Z", "data": data
    }))
    .unwrap()
}

fn inbox_message(from: &str, subject: &str, body: &str) -> Value {
    json!({
        "message_id": MESSAGE, "ticket_number": null, "from_address": from,
        "from_name": "Ada Ferrini", "subject": subject, "body_text": body
    })
}

fn triage(
    action: &str,
    customer: Option<&str>,
    ticket: Option<i64>,
    evidence: Option<&str>,
) -> Value {
    json!({
        "action": action, "customer": customer, "ticket_number": ticket, "evidence": evidence,
        "rationale": {"en": "A test rationale.", "it": "Una motivazione di prova."}
    })
}

/// The rationale both test sentences make.
fn both() -> Rationale {
    Rationale::from([
        ("en".to_owned(), "A test rationale.".to_owned()),
        ("it".to_owned(), "Una motivazione di prova.".to_owned()),
    ])
}

const SIGNED: &str =
    "My laptop will not connect to the VPN.\n\nAda Ferrini\nBrightfield, accounting";

// ----- inbox messages -----

#[tokio::test]
async fn a_message_tied_to_a_customer_gets_an_open_ticket_proposal() {
    let w = world(Provider::Anthropic).await;
    w.answer(claude(triage(
        "open_ticket",
        Some("C1"),
        None,
        Some("Brightfield,  Accounting"),
    )));
    let made = w
        .process(
            "message.received",
            inbox_message("ada@home-mail.test", "VPN", SIGNED),
        )
        .await;
    assert_eq!(
        made,
        [Proposed {
            target: Target::Message(uuid(MESSAGE)),
            content: Content::Triage(Triage::OpenTicket {
                customer_id: uuid(BRIGHTFIELD)
            }),
            rationale: both(),
        }]
    );
    assert_eq!(
        w.posted(),
        [
            json!({"message_id": MESSAGE, "content": {"kind": "triage", "action": "open_ticket",
            "customer_id": BRIGHTFIELD}, "rationale": {"en": "A test rationale.",
            "it": "Una motivazione di prova."}})
        ]
    );

    // The request follows the Messages API: structured output, explicit effort, fallbacks.
    let (headers, body) = &w.requests()[0];
    assert_eq!(headers["x-api-key"], "model-test-key");
    assert_eq!(headers["anthropic-version"], "2026-10-21");
    assert_eq!(headers["anthropic-beta"], "server-side-fallback-2026-07-01");
    assert_eq!(body["model"], "claude-opus-5-5");
    assert_eq!(body["fallbacks"], "default");
    assert_eq!(body["output_config"]["effort"], "medium");
    assert_eq!(body["output_config"]["format"]["type"], "json_schema");
    assert_eq!(
        body["output_config"]["format"]["schema"]["properties"]["action"]["enum"],
        json!(["open_ticket", "attach", "discard", "none"])
    );
    for absent in ["temperature", "thinking", "tool_choice"] {
        assert!(body.get(absent).is_none(), "{absent} is not sent");
    }
    let input = body["messages"][0]["content"].as_str().unwrap();
    assert!(input.contains("C1: Brightfield; mail domains: brightfield.test"));
    assert!(input.contains("C2: Northgate Studio (the help desk's own organization)"));
    assert!(input.contains("Sender's domain: home-mail.test"));
}

#[tokio::test]
async fn a_follow_up_is_attached_to_the_senders_ticket() {
    let w = world(Provider::Anthropic).await;
    w.core.lock().unwrap().of_requester.insert(
        "ada@home-mail.test".into(),
        json!([{"number": 41, "title": "VPN drops", "state": "waiting", "priority": "normal",
                "customer_id": BRIGHTFIELD, "requester_email": "ada@home-mail.test",
                "updated_at": "2026-11-20T09:00:00Z"}]),
    );
    w.answer(claude(triage("attach", None, Some(41), None)));
    let made = w
        .process(
            "message.received",
            inbox_message("ada@home-mail.test", "VPN", "Still broken."),
        )
        .await;
    assert_eq!(
        made[0].content,
        Content::Triage(Triage::Attach { ticket_number: 41 })
    );
    let input = w.requests()[0].1["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(input.contains("#41: \"VPN drops\" (waiting, customer C1)"));

    // A ticket that is not one of the sender's is not proposed.
    w.answer(claude(triage("attach", None, Some(40), None)));
    assert!(
        w.process(
            "message.received",
            inbox_message("ada@home-mail.test", "VPN", "Again.")
        )
        .await
        .is_empty()
    );
}

#[tokio::test]
async fn newsletters_are_proposed_for_discarding_and_doubt_gives_nothing() {
    let w = world(Provider::Anthropic).await;
    w.answer(claude(triage("discard", None, None, None)));
    let made = w
        .process(
            "message.received",
            inbox_message("news@offers.test", "Our autumn deals", "Unsubscribe here."),
        )
        .await;
    assert_eq!(made[0].content, Content::Triage(Triage::Discard));

    w.answer(claude(triage("none", None, None, None)));
    assert!(
        w.process(
            "message.received",
            inbox_message("x@unknown.test", "Hello", "Call me.")
        )
        .await
        .is_empty()
    );
    assert_eq!(w.posted().len(), 1);
}

#[tokio::test]
async fn an_unjustified_customer_is_not_proposed() {
    let w = world(Provider::Anthropic).await;
    let message = || inbox_message("ada@home-mail.test", "VPN", SIGNED);
    // A customer reference that was not in the list.
    w.answer(claude(triage(
        "open_ticket",
        Some("C9"),
        None,
        Some("Brightfield"),
    )));
    // Evidence that the message does not contain.
    w.answer(claude(triage(
        "open_ticket",
        Some("C1"),
        None,
        Some("Harbor Lane"),
    )));
    // No evidence at all.
    w.answer(claude(triage("open_ticket", Some("C1"), None, None)));
    // An id in place of a reference.
    w.answer(claude(triage(
        "open_ticket",
        Some(BRIGHTFIELD),
        None,
        Some("Brightfield"),
    )));
    // The right quote with the wrong reference: C2 is the help desk's own organization.
    w.answer(claude(triage(
        "open_ticket",
        Some("C2"),
        None,
        Some("Brightfield, accounting"),
    )));
    // A quote from the message that does not name the customer.
    w.answer(claude(triage(
        "open_ticket",
        Some("C1"),
        None,
        Some("connect to the VPN"),
    )));
    for _ in 0..6 {
        assert!(w.process("message.received", message()).await.is_empty());
    }
    assert_eq!(w.requests().len(), 6, "the model was asked each time");
    assert!(w.posted().is_empty());
}

#[tokio::test]
async fn unusable_answers_give_no_proposal() {
    let w = world(Provider::Anthropic).await;
    let message = || inbox_message("ada@home-mail.test", "VPN", SIGNED);
    w.answer(claude_text("I think this is Brightfield."));
    w.answer(claude(
        json!({"action": "teleport", "rationale": "Why not."}),
    ));
    w.answer(claude(json!({"verdict": "open"})));
    w.answer((
        200,
        json!({"type": "message", "stop_reason": "refusal",
        "stop_details": {"type": "refusal", "category": null, "explanation": null},
        "content": []}),
    ));
    w.answer((
        200,
        json!({"type": "message", "stop_reason": "max_tokens",
        "content": [{"type": "text", "text": "{\"action\": \"open_"}]}),
    ));
    for _ in 0..5 {
        assert!(w.process("message.received", message()).await.is_empty());
    }
    assert_eq!(w.requests().len(), 5, "the model was asked each time");
    assert!(w.posted().is_empty());

    // A model service that refuses the request is a failure to report, not a proposal.
    w.answer((
        400,
        json!({"type": "error", "error": {"type": "invalid_request_error",
        "message": "model: not found"}}),
    ));
    let failed = w
        .assistant
        .process(&envelope("message.received", message()))
        .await;
    assert!(
        matches!(failed, Err(hd_assistant::Failure::Permanent(why)) if why.contains("model: not found"))
    );
}

#[tokio::test]
async fn a_busy_model_is_asked_again() {
    let w = world(Provider::Anthropic).await;
    w.answer((
        529,
        json!({"type": "error", "error": {"type": "overloaded_error",
        "message": "Overloaded"}}),
    ));
    w.answer(claude(triage("discard", None, None, None)));
    let made = w
        .process(
            "message.received",
            inbox_message("news@offers.test", "Deals", "Buy."),
        )
        .await;
    assert_eq!(made.len(), 1);
    assert_eq!(w.requests().len(), 2);

    // Still busy after the retries: the event is worth trying again later.
    w.answer((529, json!({})));
    w.answer((503, json!({})));
    let failed = w
        .assistant
        .process(&envelope(
            "message.received",
            inbox_message("a@b.test", "x", "y"),
        ))
        .await;
    assert!(matches!(failed, Err(hd_assistant::Failure::Transient(_))));
}

// ----- tickets -----

fn ticket_answer(priority: Option<&str>, assets: &[&str], reply: Option<&str>) -> Value {
    json!({
        "priority": priority,
        "priority_rationale": {"en": "The requester cannot work.",
            "it": "La richiedente non può lavorare."},
        "assets": assets,
        "assets_rationale": {"en": "The message names PC-0042.", "it": "Il messaggio cita PC-0042."},
        "services": [],
        "services_rationale": {"en": "", "it": ""},
        "reply": reply,
        "reply_rationale": {"en": "Asks for the missing details.",
            "it": "Chiede i dettagli che mancano."}
    })
}

const DRAFT: &str = "Buongiorno Ada,\n\ngrazie per la segnalazione. Il PC si accende? Vede delle luci?\n\nCordiali saluti";

#[tokio::test]
async fn a_new_ticket_gets_priority_assets_and_a_draft_reply() {
    let w = world(Provider::Anthropic).await;
    w.core
        .lock()
        .unwrap()
        .tickets
        .insert(7, ticket_json(7, "open", true, &[], "requester"));
    w.answer(claude(ticket_answer(Some("high"), &["a1"], Some(DRAFT))));
    let made = w
        .process("ticket.opened", json!({"ticket_number": 7}))
        .await;
    let contents: Vec<_> = made.iter().map(|p| p.content.clone()).collect();
    assert_eq!(
        contents,
        [
            Content::Priority {
                priority: Priority::High
            },
            Content::Assets {
                asset_ids: vec![uuid(PC)]
            },
            Content::Reply { body: DRAFT.into() },
        ]
    );
    assert!(made.iter().all(|p| p.target == Target::Ticket(7)));
    assert_eq!(w.posted().len(), 3);

    let body = &w.requests()[0].1;
    let input = body["messages"][0]["content"].as_str().unwrap();
    assert!(input.contains("A1: computer \"PC-0042\""));
    assert!(input.contains("A2: printer \"Printer on the second floor\""));
    assert!(input.contains("Current priority: normal"));
    assert!(
        input.contains("Name to greet: Ada\n"),
        "the requester's name is given for the greeting"
    );
    assert!(input.contains("schermo nero"));
    assert!(
        !input.contains("late with payments"),
        "internal notes stay out"
    );
    assert_eq!(
        body["output_config"]["format"]["schema"]["required"][0],
        "priority"
    );
}

#[tokio::test]
async fn a_message_on_a_ticket_leads_to_ticket_proposals() {
    let w = world(Provider::Anthropic).await;
    w.core
        .lock()
        .unwrap()
        .tickets
        .insert(8, ticket_json(8, "waiting", true, &[], "requester"));
    w.answer(claude(ticket_answer(Some("urgent"), &[], None)));
    let mut data = inbox_message("ada@brightfield.test", "Re: PC", "Now nobody can work.");
    data["ticket_number"] = json!(8);
    let made = w.process("message.received", data).await;
    assert_eq!(
        made.iter().map(|p| p.content.clone()).collect::<Vec<_>>(),
        [Content::Priority {
            priority: Priority::Urgent
        }]
    );
    assert_eq!(w.core.lock().unwrap().calls[0], "ticket 8");
}

#[tokio::test]
async fn only_valid_and_useful_parts_are_proposed() {
    let w = world(Provider::Anthropic).await;
    {
        let mut core = w.core.lock().unwrap();
        core.tickets
            .insert(9, ticket_json(9, "open", true, &[PC], "requester"));
        core.tickets
            .insert(10, ticket_json(10, "open", false, &[], "requester"));
        core.tickets
            .insert(11, ticket_json(11, "open", true, &[], "help desk"));
    }
    // The priority it already has, an asset already linked, and an asset that was not listed.
    w.answer(claude(ticket_answer(Some("normal"), &["A1"], None)));
    w.answer(claude(ticket_answer(None, &["A2", "A7"], None)));
    assert!(
        w.process("ticket.opened", json!({"ticket_number": 9}))
            .await
            .is_empty()
    );
    assert!(
        w.process("ticket.opened", json!({"ticket_number": 9}))
            .await
            .is_empty()
    );

    // No requester, whose language a draft would be in (its replies go to key requesters); or the
    // help desk wrote last.
    w.answer(claude(ticket_answer(None, &[], Some(DRAFT))));
    w.answer(claude(ticket_answer(None, &[], Some(DRAFT))));
    assert!(
        w.process("ticket.opened", json!({"ticket_number": 10}))
            .await
            .is_empty()
    );
    assert!(
        w.process("ticket.opened", json!({"ticket_number": 11}))
            .await
            .is_empty()
    );

    // A ticket without a requester gives no name to greet.
    let inputs: Vec<String> = w
        .requests()
        .iter()
        .map(|(_, b)| b["messages"][0]["content"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        inputs
            .iter()
            .any(|i| i.contains("Requester: none\nName to greet: none (use a neutral greeting)\n"))
    );

    // Bad JSON and a priority that does not exist.
    w.answer(claude_text("{\"priority\": \"high\", "));
    w.answer(claude(ticket_answer(Some("whenever"), &[], None)));
    assert!(
        w.process("ticket.opened", json!({"ticket_number": 9}))
            .await
            .is_empty()
    );
    assert!(
        w.process("ticket.opened", json!({"ticket_number": 9}))
            .await
            .is_empty()
    );
    assert!(w.posted().is_empty());
}

/// The out-of-office reply of the ticket's requester, as the core gives it on a ticket.
fn out_of_office() -> Value {
    json!({
        "kind": "message", "id": Uuid::new_v4(), "direction": "inbound",
        "from_address": "ada@brightfield.test", "from_name": "Ada Ferrini", "to_address": null,
        "author_name": null, "subject": "Automatic reply", "body_text": "Torno lunedì.",
        "created_at": "2026-11-21T09:03:00Z", "sent_at": null, "last_error": null,
        "gave_up": false, "automatic": true
    })
}

/// An automatic message that joins a ticket says nothing new of it: nothing is proposed, so that a
/// draft waiting there is not superseded by one that answers a mail system.
#[tokio::test]
async fn an_automatic_message_on_a_ticket_leads_to_no_proposal() {
    let w = world(Provider::Anthropic).await;
    let mut ticket = ticket_json(8, "waiting", true, &[], "requester");
    ticket["timeline"]
        .as_array_mut()
        .unwrap()
        .push(out_of_office());
    w.core.lock().unwrap().tickets.insert(8, ticket);
    w.answer(claude(ticket_answer(Some("high"), &[], Some(DRAFT))));
    let mut data = inbox_message("ada@brightfield.test", "Automatic reply", "Torno lunedì.");
    data["ticket_number"] = json!(8);
    data["automatic"] = json!(true);
    assert!(w.process("message.received", data).await.is_empty());
    assert!(w.posted().is_empty());
    assert!(w.requests().is_empty(), "the model is not asked");
}

/// Whether the requester wrote last is judged without the automatic messages: one after the help
/// desk's reply is no answer, nor is one a ticket was opened from, and one after what the requester
/// wrote leaves that to be answered. The model is shown which messages are automatic.
#[tokio::test]
async fn an_automatic_message_does_not_count_as_the_requester_s_answer() {
    let w = world(Provider::Anthropic).await;
    let after = |last_from: &str| {
        let mut ticket = ticket_json(14, "open", true, &[], last_from);
        let timeline = ticket["timeline"].as_array_mut().unwrap();
        timeline.push(out_of_office());
        ticket
    };
    let mut alone = after("requester");
    alone["timeline"] = json!([out_of_office()]);
    for (ticket, drafts) in [(after("help desk"), 0), (alone, 0), (after("requester"), 1)] {
        w.core.lock().unwrap().tickets.insert(14, ticket);
        w.answer(claude(ticket_answer(None, &[], Some(DRAFT))));
        let opened = json!({"ticket_number": 14});
        let made = w.process("ticket.opened", opened).await;
        assert_eq!(made.len(), drafts, "{made:?}");
    }
    let requests = w.requests();
    let body = &requests[2].1;
    let input = body["messages"][0]["content"].as_str().unwrap();
    assert!(input.contains("<message from=\"requester side, ada@brightfield.test\">"));
    assert!(input.contains("<message from=\"automatic, ada@brightfield.test\">"));
}

#[tokio::test]
async fn a_closed_ticket_is_left_alone_and_late_refusals_are_not_errors() {
    let w = world(Provider::Anthropic).await;
    {
        let mut core = w.core.lock().unwrap();
        core.tickets
            .insert(12, ticket_json(12, "closed", true, &[], "requester"));
        core.tickets
            .insert(13, ticket_json(13, "open", true, &[], "requester"));
        core.refuse_on.push(13);
    }
    assert!(
        w.process("ticket.opened", json!({"ticket_number": 12}))
            .await
            .is_empty()
    );
    assert!(w.requests().is_empty(), "the model is not asked");

    // Closed between reading and proposing: the core refuses with 409.
    w.answer(claude(ticket_answer(Some("high"), &[], None)));
    assert!(
        w.process("ticket.opened", json!({"ticket_number": 13}))
            .await
            .is_empty()
    );
}

// ----- a local model -----

#[tokio::test]
async fn an_openai_compatible_server_works_the_same() {
    let w = world(Provider::OpenAiCompatible).await;
    let fenced = format!(
        "```json\n{}\n```",
        triage(
            "open_ticket",
            Some("C1"),
            None,
            Some("Brightfield, accounting")
        )
    );
    w.answer((
        200,
        json!({
            "id": "chatcmpl-test", "object": "chat.completion",
            "choices": [{"index": 0, "finish_reason": "stop",
                         "message": {"role": "assistant", "content": fenced}}]
        }),
    ));
    let made = w
        .process(
            "message.received",
            inbox_message("ada@home-mail.test", "VPN", SIGNED),
        )
        .await;
    assert_eq!(
        made[0].content,
        Content::Triage(Triage::OpenTicket {
            customer_id: uuid(BRIGHTFIELD)
        })
    );
    let (headers, body) = &w.requests()[0];
    assert_eq!(headers["authorization"], "Bearer model-test-key");
    assert_eq!(body["model"], "a-local-model");
    assert_eq!(body["response_format"]["type"], "json_object");
    assert!(
        body["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("JSON Schema")
    );

    w.answer((
        200,
        json!({"choices": [{"finish_reason": "stop",
        "message": {"content": "Sorry, I cannot help with that."}}]}),
    ));
    assert!(
        w.process(
            "message.received",
            inbox_message("ada@home-mail.test", "VPN", SIGNED)
        )
        .await
        .is_empty()
    );
}

// ----- the endpoint -----

#[tokio::test]
async fn the_endpoint_queues_each_verified_event_once() {
    const SECRET: &str = "event-secret-for-tests";
    let (sender, mut receiver) = server::queue();
    let url = start(server::events(Verifier::new(SECRET), sender)).await;
    let http = hd_addon_sdk::http_client(Duration::from_secs(5)).unwrap();
    let event = envelope("ticket.opened", json!({"ticket_number": 7}));
    let body = serde_json::to_vec(&event).unwrap();
    let deliver = |secret: &'static str| {
        let http = http.clone();
        let url = url.clone();
        let body = body.clone();
        async move {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs();
            http.post(format!("{url}/events"))
                .header("content-type", "application/json")
                .header(HEADER_TIMESTAMP, now.to_string())
                .header(HEADER_SIGNATURE, signature::sign(secret, now, &body))
                .body(body)
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };
    assert_eq!(deliver(SECRET).await, 204);
    assert_eq!(deliver(SECRET).await, 204, "a retry is acknowledged");
    assert_eq!(deliver("not the secret").await, 401);

    assert_eq!(receiver.recv().await.unwrap(), event);
    assert!(receiver.try_recv().is_err(), "queued once");
}

// ----- rationales in the agents' languages -----

#[tokio::test]
async fn rationales_come_in_each_language_and_english_is_required() {
    let w = world(Provider::Anthropic).await;
    let message = || inbox_message("news@offers.test", "Deals", "Unsubscribe here.");

    // Italian missing (or empty): the proposal goes with English only.
    w.answer(claude(
        json!({"action": "discard", "customer": null, "ticket_number": null,
        "evidence": null, "rationale": {"en": "A newsletter.", "it": "  "}}),
    ));
    let made = w.process("message.received", message()).await;
    assert_eq!(
        made[0].rationale,
        Rationale::from([("en".to_owned(), "A newsletter.".to_owned())])
    );
    assert_eq!(w.posted()[0]["rationale"], json!({"en": "A newsletter."}));

    // English missing: no proposal, even with Italian; a plain string is not taken either.
    w.answer(claude(
        json!({"action": "discard", "customer": null, "ticket_number": null,
        "evidence": null, "rationale": {"it": "Una newsletter."}}),
    ));
    w.answer(claude(
        json!({"action": "discard", "customer": null, "ticket_number": null,
        "evidence": null, "rationale": "A newsletter."}),
    ));
    assert!(w.process("message.received", message()).await.is_empty());
    assert!(w.process("message.received", message()).await.is_empty());
    assert_eq!(w.posted().len(), 1);

    // A language that was not asked for is dropped.
    w.answer(claude(
        json!({"action": "discard", "customer": null, "ticket_number": null,
        "evidence": null, "rationale": {"en": "Spam.", "it": "Spam.", "fr": "Pourriel."}}),
    ));
    let made = w.process("message.received", message()).await;
    assert_eq!(made[0].rationale.keys().collect::<Vec<_>>(), ["en", "it"]);

    // The languages came from whoami, once, and shaped what the model was asked.
    assert_eq!(
        w.core
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| *c == "whoami")
            .count(),
        1
    );
    // The add-on gave its display name with them.
    assert_eq!(
        w.core
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| c.starts_with("display-name"))
            .collect::<Vec<_>>(),
        ["display-name Assistant"]
    );
    let body = &w.requests()[0].1;
    assert_eq!(
        body["output_config"]["format"]["schema"]["properties"]["rationale"]["required"],
        json!(["en", "it"])
    );
    assert!(
        body["system"]
            .as_str()
            .unwrap()
            .contains("\"it\" (Italian)")
    );
}

#[tokio::test]
async fn each_ticket_proposal_needs_its_own_english_rationale() {
    let w = world(Provider::Anthropic).await;
    w.core
        .lock()
        .unwrap()
        .tickets
        .insert(20, ticket_json(20, "open", true, &[], "requester"));
    let mut answer = ticket_answer(Some("high"), &["A1"], Some(DRAFT));
    answer["assets_rationale"] = json!({"it": "Il messaggio cita PC-0042."});
    answer["reply_rationale"] = json!({"en": "Asks for the missing details."});
    w.answer(claude(answer));
    let made = w
        .process("ticket.opened", json!({"ticket_number": 20}))
        .await;
    let kinds: Vec<_> = made.iter().map(|p| p.content.kind()).collect();
    assert_eq!(
        kinds,
        ["priority", "reply"],
        "assets dropped without English"
    );
    assert_eq!(made[0].rationale.len(), 2);
    assert_eq!(
        made[1].rationale,
        Rationale::from([("en".to_owned(), "Asks for the missing details.".to_owned())])
    );
    // The draft reply itself is not touched: it stays in the requester's language.
    assert_eq!(made[1].content, Content::Reply { body: DRAFT.into() });
}

// ----- services -----

#[tokio::test]
async fn services_are_proposed_by_reference_and_checked() {
    let w = world(Provider::Anthropic).await;
    {
        let mut core = w.core.lock().unwrap();
        core.tickets
            .insert(30, ticket_json(30, "open", true, &[], "requester"));
        let mut linked = ticket_json(31, "open", true, &[], "requester");
        linked["services"] = json!([{"id": HOSTED_MAIL, "name": "Posta ospitata"}]);
        core.tickets.insert(31, linked);
    }
    let answer = |services: &[&str]| {
        let mut a = ticket_answer(None, &[], None);
        a["services"] = json!(services);
        a["services_rationale"] =
            json!({"en": "Mail does not arrive.", "it": "La posta non arriva."});
        claude(a)
    };

    // A listed service: proposed, with its rationale in both languages.
    w.answer(answer(&["S1"]));
    let made = w
        .process("ticket.opened", json!({"ticket_number": 30}))
        .await;
    assert_eq!(
        made.iter().map(|p| p.content.clone()).collect::<Vec<_>>(),
        [Content::Services {
            service_ids: vec![uuid(HOSTED_MAIL)]
        }]
    );
    assert_eq!(made[0].rationale.len(), 2);
    assert_eq!(
        w.posted()[0],
        json!({"ticket_number": 30, "content": {"kind": "services", "service_ids": [HOSTED_MAIL]},
            "rationale": {"en": "Mail does not arrive.", "it": "La posta non arriva."}})
    );
    let input = w.requests()[0].1["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        input.contains("S1: \"Posta ospitata\" (Caselle gestite)"),
        "{input}"
    );
    assert!(input.contains("S2: \"Backup notturno\"\n"));
    assert!(input.contains("Services already linked: none"));

    // A reference that was not listed: no services proposal at all.
    w.answer(answer(&["S1", "S9"]));
    assert!(
        w.process("ticket.opened", json!({"ticket_number": 30}))
            .await
            .is_empty()
    );

    // Already linked: nothing to propose.
    w.answer(answer(&["s1"]));
    assert!(
        w.process("ticket.opened", json!({"ticket_number": 31}))
            .await
            .is_empty()
    );
    let input = w.requests()[2].1["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(input.contains("Services already linked: Posta ospitata"));
    assert_eq!(w.posted().len(), 1);
}

// ----- topics -----

const ACCOUNT: &str = "2b3c4d5e-6f70-4a81-9b2c-3d4e5f607182";
const UNLOCK: &str = "3c4d5e6f-7081-4b92-8c3d-4e5f60718293";
const MAIL: &str = "4d5e6f70-8192-4ca3-9d4e-5f60718293a4";

/// The topics agents can give, as the core lists them.
fn topic_list() -> Vec<Value> {
    vec![
        json!({"id": ACCOUNT, "path": {"en": "Account", "it": "Account"}}),
        json!({"id": UNLOCK, "path": {"en": "Account › Unlock", "it": "Account › Sblocco"}}),
        json!({"id": MAIL, "path": {"en": "Mail", "it": "Posta"}}),
    ]
}

/// A ticket answer that proposes nothing but the topic `topic`.
fn topic_answer(topic: Option<&str>) -> Value {
    let mut answer = ticket_answer(None, &[], None);
    answer["topic"] = json!(topic);
    answer["topic_rationale"] =
        json!({"en": "Ada cannot sign in.", "it": "Ada non riesce ad accedere."});
    answer
}

#[tokio::test]
async fn a_ticket_without_a_topic_gets_one_of_the_topics_agents_can_give() {
    let w = world(Provider::Anthropic).await;
    {
        let mut core = w.core.lock().unwrap();
        core.topics = topic_list();
        core.tickets
            .insert(60, ticket_json(60, "open", true, &[], "requester"));
    }
    w.answer(claude(topic_answer(Some("t2"))));
    let made = w
        .process("ticket.opened", json!({"ticket_number": 60}))
        .await;
    assert_eq!(
        made,
        [Proposed {
            target: Target::Ticket(60),
            content: Content::Topic {
                topic_id: uuid(UNLOCK)
            },
            rationale: Rationale::from([
                ("en".to_owned(), "Ada cannot sign in.".to_owned()),
                ("it".to_owned(), "Ada non riesce ad accedere.".to_owned()),
            ]),
        }]
    );
    assert_eq!(
        w.posted(),
        [
            json!({"ticket_number": 60, "content": {"kind": "topic", "topic_id": UNLOCK},
                "rationale": {"en": "Ada cannot sign in.", "it": "Ada non riesce ad accedere."}})
        ]
    );

    // The model sees the topics by their path in English, by reference, and may pick none.
    let body = &w.requests()[0].1;
    let input = body["messages"][0]["content"].as_str().unwrap();
    assert!(
        input.contains("<topics>\nT1: Account\nT2: Account › Unlock\nT3: Mail\n</topics>"),
        "{input}"
    );
    assert!(
        !input.contains("Sblocco"),
        "the topics are shown in English"
    );
    let schema = &body["output_config"]["format"]["schema"];
    assert_eq!(
        schema["properties"]["topic"],
        json!({"anyOf": [{"type": "string"}, {"type": "null"}]})
    );
    assert_eq!(
        schema["properties"]["topic_rationale"]["required"],
        json!(["en", "it"])
    );
    let system = body["system"].as_str().unwrap();
    assert!(system.contains("`topic`"), "{system}");
}

#[tokio::test]
async fn a_topic_is_proposed_only_from_the_list_and_for_a_ticket_without_one() {
    let w = world(Provider::Anthropic).await;
    {
        let mut core = w.core.lock().unwrap();
        core.topics = topic_list();
        core.tickets
            .insert(61, ticket_json(61, "open", true, &[], "requester"));
        let mut with_topic = ticket_json(62, "open", true, &[], "requester");
        with_topic["topic"] = json!({"id": MAIL, "path": {"en": "Mail", "it": "Posta"},
                                     "retired_at": null});
        core.tickets.insert(62, with_topic);
    }
    // A reference that was not listed, a topic's id in place of its reference, no topic, and a
    // topic without an English rationale: no topic proposal, the other proposals as before.
    w.answer(claude(topic_answer(Some("T4"))));
    w.answer(claude(topic_answer(Some(UNLOCK))));
    w.answer(claude(topic_answer(None)));
    let mut no_english = topic_answer(Some("T1"));
    no_english["topic_rationale"] = json!({"it": "Riguarda un account."});
    no_english["priority"] = json!("high");
    w.answer(claude(no_english));
    for _ in 0..3 {
        assert!(
            w.process("ticket.opened", json!({"ticket_number": 61}))
                .await
                .is_empty()
        );
    }
    let made = w
        .process("ticket.opened", json!({"ticket_number": 61}))
        .await;
    assert_eq!(
        made.iter().map(|p| p.content.kind()).collect::<Vec<_>>(),
        ["priority"]
    );

    // A ticket that has a topic: the model is not shown the topics nor asked for one, and a topic
    // in its answer is not proposed.
    w.answer(claude(topic_answer(Some("T1"))));
    assert!(
        w.process("ticket.opened", json!({"ticket_number": 62}))
            .await
            .is_empty()
    );
    let body = &w.requests()[4].1;
    assert!(
        !body["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("<topics>")
    );
    let schema = &body["output_config"]["format"]["schema"];
    assert!(schema["properties"].get("topic").is_none(), "{schema}");
    assert!(!body["system"].as_str().unwrap().contains("`topic`"));

    // No topic agents can give: nothing to propose from, and nothing asked.
    w.core.lock().unwrap().topics.clear();
    w.answer(claude(topic_answer(Some("T1"))));
    assert!(
        w.process("ticket.opened", json!({"ticket_number": 61}))
            .await
            .is_empty()
    );
    let body = &w.requests()[5].1;
    assert!(
        body["output_config"]["format"]["schema"]["properties"]
            .get("topic")
            .is_none()
    );
    assert_eq!(w.posted().len(), 1, "only the priority");
    let topics_read = w
        .core
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|c| *c == "topics")
        .count();
    assert_eq!(topics_read, 5, "read for the tickets without a topic only");
}

#[tokio::test]
async fn a_core_that_predates_topics_still_gets_the_other_proposals() {
    let w = world(Provider::Anthropic).await;
    {
        let mut core = w.core.lock().unwrap();
        core.without_topics = true;
        core.tickets
            .insert(63, ticket_json(63, "open", true, &[], "requester"));
    }
    w.answer(claude(ticket_answer(Some("high"), &[], None)));
    let made = w
        .process("ticket.opened", json!({"ticket_number": 63}))
        .await;
    assert_eq!(
        made.iter().map(|p| p.content.kind()).collect::<Vec<_>>(),
        ["priority"]
    );
    let body = &w.requests()[0].1;
    assert!(
        body["output_config"]["format"]["schema"]["properties"]
            .get("topic")
            .is_none()
    );
}

// ----- how many model calls at once -----

#[tokio::test]
async fn with_one_slot_two_events_never_call_the_model_together() {
    for (concurrency, expected) in [(1, 1), (2, 2)] {
        let w = world_with(Provider::Anthropic, concurrency).await;
        {
            let mut core = w.core.lock().unwrap();
            core.tickets
                .insert(50, ticket_json(50, "open", true, &[], "requester"));
            core.tickets
                .insert(51, ticket_json(51, "open", true, &[], "requester"));
        }
        w.model.lock().unwrap().delay = Duration::from_millis(300);
        w.answer(claude(ticket_answer(Some("high"), &[], None)));
        w.answer(claude(ticket_answer(Some("high"), &[], None)));

        // Through the real queue and workers, as events arrive.
        let (sender, receiver) = server::queue();
        let worker = tokio::spawn(server::work(
            w.assistant.clone(),
            receiver,
            vec![],
            concurrency,
        ));
        for number in [50, 51] {
            sender
                .send(envelope("ticket.opened", json!({"ticket_number": number})))
                .await
                .unwrap();
        }
        let start = std::time::Instant::now();
        while w.posted().len() < 2 && start.elapsed() < Duration::from_secs(10) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        worker.abort();
        assert_eq!(w.posted().len(), 2, "both events handled");
        let model = w.model.lock().unwrap();
        assert_eq!(model.requests.len(), 2);
        assert_eq!(
            model.max_in_flight, expected,
            "with {concurrency} slot(s), at most {expected} call(s) at once"
        );
        if concurrency == 1 {
            // One after the other, in the order the events came.
            let first = model.requests[0].1["messages"][0]["content"]
                .as_str()
                .unwrap()
                .to_owned();
            assert!(first.contains("Number: 50"));
        }
    }
}
