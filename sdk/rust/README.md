# hd-addon-sdk

The Rust SDK for add-ons of the help desk core, following the contract in [`../README.md`](../README.md).
Apache-2.0, like the rest of `sdk/`.

- `events`: the envelope the core posts to `<url>/events`, with typed data for `message.received`,
  `ticket.opened` and `ticket.state_changed`; unknown kinds come through as `Event::Other`.
  `TicketStateChanged` carries the old and new `TicketState` and `changed_by`, a
  `StateChangedBy`: an `Agent` with their `id` and `name`, a `Message` that reopened the ticket,
  an `Addon`, by name, that resolved a ticket it opened, the `Product` itself, which returns a
  ticket that waited for an agreed date to Open on that day, or `Other` for a kind of changer this
  version does not know; on a change to Waiting, its `waiting_reason`, a `WaitingReason`, and the
  `agreed_date` of an agreed intervention; and the add-on's ticket reference (`reference`), when it
  opened it with one.
- `signature`: `Verifier` checks `hd-signature` (HMAC-SHA-256 over `<hd-timestamp>.<raw body>`) in
  constant time and refuses timestamps more than five minutes off; its clock can be replaced in
  tests. `sign` computes the header, for testing an add-on.
- `Client`: the add-on API (`whoami`, `give_display_name` for the name of the add-on's system
  agents read, given at every start, or `offer_display_name`, which only logs a refusal,
  `topics` for the topics agents can give a ticket, `customers`, `offboarded_references` for the
  external references of offboarded customers, without the customers, `customer_assets`, `customer_services`,
  `open_tickets_of_requester`, `open_tickets_of_customer`, `ticket`, `propose`, `open_ticket`,
  `ticket_by_reference`, `opened_tickets`, `add_note` and `resolve_ticket` for the tickets the
  add-on opens, `supply_asset`,
  `update_asset`, `retire_asset` for the assets the add-on is the source of, `unlink_asset`
  for those it is linked to, `replace_names` for the names of its system,
  `replace_conflicts` for the conflicts it reports, and `end_remote_session` to say that a remote
  session ended). Errors carry the
  core's sentence. Answers keep only the fields an add-on needs and ignore the rest.
  A `Ticket` says whether an agent has worked on it (`worked_on_by_agent`, true from a core that
  does not say), without giving its notes, so that an add-on resolves only what its rules allow.
  `whoami` lists the `languages` of the agents' UI;
  each `Customer` carries its `external_references`. `api::SuppliedAsset` is an asset as the add-on
  supplies it, known by its own `reference`, with its `hardware_uuid`, the system UUID the
  computer's firmware reports (SMBIOS), as the add-on's system gives it: the core normalises it
  and stores a placeholder or a value that is no UUID as none, so the add-on sends it unfiltered,
  and one left as none is not sent, as by add-ons written before it. `supply_asset` answers
  `Supplied::Asset`, telling whether it `created` the asset or updated the one with that
  reference, or `Supplied::LinkProposed` with the `LinkProposal` the core recorded instead, when
  the customer already has an asset with the same hardware UUID, serial number or name, tried in
  that order (`matched_by`). Once agents accept it, the add-on is linked to that asset: its
  reference reaches it, unchanged, and an `Asset` lists its `linked_addons` by name, and
  `retired_at` when supplying it answers one retired meanwhile. An `Asset` carries its
  `hardware_uuid` as the core keeps it (8-4-4-4-12, lower case), or none.
- `proposals`: `Content` and `Triage`, the same JSON as the core, and `Rationale`, one sentence
  per language (`{"en": …, "it": …}`) that `propose` sends; `in_english` makes one with only an
  English sentence, which agents in other languages then read.
- `tickets`: `NewTicket`, the ticket without a requester that `open_ticket` sends, with the
  add-on's ticket reference (`reference`), such as the id of the problem it is about; `open_ticket`
  answers `OpenedTicket`, whose `created` is false when the reference named a ticket the add-on
  opened before, which the core answers unchanged instead of opening a second one. A `Ticket` and
  a `TicketSummary` the add-on reads carry its own `reference`, never another add-on's;
  `ticket_by_reference` reads the ticket it opened with one, and `opened_tickets` lists those it
  opened that are not closed.
- `names`: `SystemNames`, the whole name list of the add-on's system, under the system's
  name, that `replace_names` sends, such as a monitoring tool's host groups: each a `SystemName`,
  at the `top` or `nested_in` another of the list. Agents who manage customers pick the
  customers' external references in that system from the latest list.
- `coverage`: `Coverage` applies the rules on external references
  ([Names of the add-on's system](../README.md#names-of-the-add-ons-system)) to the add-on's names.
  It takes the names, how they nest (`Nesting::Flat`, or `Nesting::BySeparator('/')`, where a name
  is nested in the nearest name of the list that its spelling extends, as Zabbix's host groups
  `Parent/Child`), the customers with their external references and the offboarded customers'
  references. `of` says who covers a name, compared ignoring case: a `Cover`, an active `Customer`
  by id or `Offboarded`, or none. `name_list` is the `SystemNames` to send with `replace_names`,
  each name once ignoring case, and `offboarded_names` the names an offboarded customer covers,
  of which nothing is imported. `place` says where a thing in some names goes: a `Placement`,
  `Customer` with its id, `Uncovered`, `Offboarded`, or `Conflict` with its names that are
  covered, each a `CoveredName`. `unseen` lists the names that external references of active
  customers have and that are not among the add-on's names, each an `UnseenName` with its
  customer: the add-on no longer sees them, deleted or out of its reach, and leaves those
  customers' assets alone
  ([ADR 0011](../../docs/adr/0011-an-add-on-leaves-alone-what-it-no-longer-sees.md)).
- `conflicts`: `Conflict`, what of its system the add-on does not import, with a `sentence` per
  language (`new` from `(tag, sentence)` pairs, `in_english` with only English), in the whole
  list that `replace_conflicts` sends; those who manage add-ons read the latest list in the
  add-on's state. `between_customers` writes the list for the things in names of different
  customers (each a `ConflictBetweenCustomers`, the thing's name and its `CoveredName`s), in
  English and Italian, in the add-on's `Terms`: what its things and names are called, such as
  hosts in host groups, the Italian ones each a `Noun` with its article and `Gender`. The list
  keeps within the core's limits (`MAX_SENTENCE`, `MAX_CONFLICTS`): names are cut, those that do
  not fit in a sentence are counted, control characters become spaces, and past the limit the
  last conflict counts the things left out. `UnseenName::to_conflict` writes the conflict of a
  name the add-on no longer sees, in the same languages and terms: it is no longer visible,
  deleted or out of the add-on's reach, none of its customer's assets is retired meanwhile, and
  its external reference should go if it was deleted; the catalog round reports these itself. An
  add-on's conflicts of its own keep within the same limits with `shown`, which cuts a name and
  turns its control characters into spaces, and `capped`, which writes a conflict per thing and,
  past `MAX_CONFLICTS`, ends the list with the one it is given that counts the things left out,
  such as the devices of MeshCentral's groups that share a name.
- `catalog`: `Round`, the round with which an add-on brings the catalog in line with its system
  ([Supplying assets](../README.md#supplying-assets)). The add-on reads its whole system first,
  and gives the round its name (as `whoami` says it), the customers whose assets it reads, the
  `assets` it wants now, each a `SuppliedAsset`, `in_conflict`, which says of a reference of its
  whether that asset is in conflict, whatever its customer, and is then left as it is, the
  `unseen` names that `Coverage::unseen` gives, whose customers' assets are then left as they
  are, the `terms` its things and names are called by, and its own `conflicts`. The round stops
  only on the core's reads: an asset of the add-on's missing from `assets` is retired, so an
  add-on whose read of its system failed or gave only part of it does not run it. `run` reads
  each customer's assets first, and a read that fails stops it with `ReadFailed`, naming the
  customer, before anything is supplied or retired. It then supplies each asset but those the
  add-on is linked to, unlinks the add-on from a linked asset that supplying answers retired,
  retires the assets the add-on is the source of and no longer wants, unlinks it from the linked
  ones it no longer wants, except those of the customers with an unseen name, and replaces the
  list of conflicts last: one for each unseen name, then the add-on's own, within
  `MAX_CONFLICTS`, the last one counting the conflicts left out when there are more. It answers a
  `Summary`: how many assets were `created`, `updated`, `proposed` as links, `retired` and
  `unlinked`, and the calls the core `refused`, each a `Refusal` with the reference and the
  core's error, for the add-on to log in its own words.
- `live_details`: `LiveDetails`, what the add-on answers when the core asks for the live details
  of an asset it is the source of or is linked to: a `DetailState` (`Ok`, `Warning`, `Problem`), `Field`s and
  `Link`s, each with a `Label` per language (`in_english` makes one with only English).
  `TypedDetails` add typed values beside them
  ([ADR 0018](../../docs/adr/0018-live-details-carry-typed-values-and-one-add-on-speaks-for-each-standard-measure.md)),
  built from `TypedDetails::new` with `problem`, `problems_total`, `measure`, `time`, `field`,
  `link` and `remote_access`: each `Problem` with its name, `ProblemState` (`Warning`,
  `Problem`) and optional `since`, `url` and severity, given as one text taken as English
  (`severity`) or as a `Label` per language (`severity_in`), which is written as one text when it
  has only English, as before; each `Measure` with its label, value and
  `Unit` (`Percent`, `Bytes`, `BitsPerSecond`, `Celsius`, `Rpm` or `Text`), and optional `max`,
  `state`, `standard_measure` and `as_of`; each `Time` with its label, instant and optional
  `standard_measure` and `as_of`. A `Field` takes an optional `state`, `standard_measure` and
  `as_of` too, and its value as one text taken as English (`Field::new`) or as a `Label` per
  language (`Field::new_in`), which is written as one text when it has only English, as before. A `StandardMeasure` is `cpu`, `memory`, `volume(name)`, `boot` or `os`; a
  volume's name is read as the core reads it, so `volume("C:\\")`, `volume("c:")` and
  `volume("C:")` are `volume:C:` and `volume("/Var/")` is `volume:/var`. `TypedDetails::answer`
  gives the JSON, or why the core would refuse it as a whole: a `ContractBreach` naming the limit
  it breaks and where (`measures[2].max: not above 0`). It checks the counts
  (`MAX_FIELDS`, `MAX_PROBLEMS`, `MAX_MEASURES`, `MAX_TIMES`, `MAX_LINKS`), the lengths of
  texts once trimmed, labels, links, a `max` above 0, finite numbers, instants that RFC 3339
  can write, a `problems_total` not below the problems listed and `MAX_ANSWER_BYTES` for the
  whole. `LiveDetails` and an `Offering` convert into `TypedDetails`, and are checked the same.
- `remote_access`: what an add-on that offers remote access
  ([Remote access](../README.md#remote-access-core-to-add-on)) answers. An `Offering` is the
  asset's `LiveDetails` with the `RemoteAccess` offered on it, if any: the `View`s (`Desktop`,
  `Terminal`, `Files`) and whether the device is `online`; without it, the JSON is that of the
  live details alone. The core's `LinkRequest` names the `view` and the `agent_name` to label the
  session with; the add-on answers a `LinkAnswer`: a `Link`, a `RemoteLink` with its `url`, its
  `ends_at` and the add-on's `id` for the session, or `Refused` with a `Refusal` (`Offline`,
  `NoRights`, `NotOffered`). A `RemoteLink`'s `Debug` leaves its URL out, since whoever holds it
  reaches the device. `Client::end_remote_session` says, by that `id`, that the session ended
  (scope `remote_sessions:write`).
- `asset_states`: what an add-on that offers the bulk read of its asset states
  ([Asset states](../README.md#asset-states-core-to-add-on)) answers: an `Entry` for every asset
  it supplies or is linked to, with its `reference`, its `DetailState`, a `summary`, a `Label` per
  language as those of live details, and the `RemoteAccess` it offers on it, if any. The core
  takes the answer only as a whole, within `MAX_ASSETS` entries, each asset once, and
  `MAX_ANSWER_BYTES`, each summary's text trimmed and at most `MAX_SUMMARY` characters, with
  language tags of 2 to 8 lowercase letters. To keep a summary's text within 200 characters,
  pass it through `conflicts::shown(text, MAX_SUMMARY)`, which cuts it with an ellipsis and turns
  its control characters into spaces.
- `server` (feature `axum`): `events_router` turns a handler into a `POST /events` endpoint that
  only passes verified envelopes on, and `live_details_router` turns one into a
  `GET /assets/{reference}` endpoint that only passes on reads the core signed for that
  reference, answering 200 with the handler's `LiveDetails`, 404 when it gives none and 503 when
  it fails, and 500, logging why, when they break the contract, rather than send what the core
  would refuse as a whole and show as unavailable. `typed_live_details_router` does the same with
  a handler that gives `TypedDetails`, and `typed_remote_access_router` is `remote_access_router`
  with one, the remote access offered set in the `TypedDetails`.
  `signature::signed_read` is what the core signs for a read, for testing an add-on.
  An add-on that offers remote access uses `remote_access_router` in its place, with a handler of
  reads that gives an `Offering` and one of requests for a link: it also serves
  `POST /assets/{reference}/remote-access`, passing on only the requests the core signed for
  that reference and body (`signature::signed_link_request`), and answers 200 with the link, 409
  with the refusal, also for a view the SDK does not know, and 503 when the handler fails, whose
  error it logs and which must therefore not quote the link. Its documentation has an example.
  An add-on that offers the bulk read merges `asset_states_router` too, with a handler that
  gives the entries: it serves `GET /assets`, passing on only the reads the core signed
  (`signature::SIGNED_BULK_READ`), and answers 200 with `{"assets": [...]}`, 503 when the handler
  fails, and 500, logging why, when the entries break the contract, rather than send what the
  core would refuse. Until the add-on knows its assets' states, as before its first read of its
  system, the handler gives no entries (`Ok(vec![])`): the core shows its assets as no answer,
  which is honest and ranks above ok; an error, for real faults only, leaves them with no state
  from the add-on at all. An add-on without the router answers 404 and keeps working as before.
  Its documentation has an example.

```rust
use hd_addon_sdk::{Client, Content, Target, Verifier, server::{events_router, live_details_router}};

let core = Client::new("https://helpdesk.example.com", &token)?;
let verifier = Verifier::new(event_secret);
let app = events_router(verifier.clone(), move |envelope| async move {
    // Answer within 10 seconds: start slow work in the background.
    Ok(())
})
.merge(live_details_router(verifier, move |reference| async move {
    // Answer within 2 seconds, from what the add-on already knows; None answers 404, which
    // agents see as unavailable: answer for every asset the add-on supplies.
    Ok(None)
}));
```

The [Assistant](../../addons/assistant) is built on it.
