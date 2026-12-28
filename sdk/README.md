# Add-on contract

An add-on is a separate program that the help desk core switches on and off. This folder holds the
contract between the two; it is Apache-2.0 so that add-ons can carry any license. Design and
reasons: [ADR 0005](../docs/adr/0005-add-on-communication.md).

## Registering

An administrator registers the add-on on the core:

```sh
hd addon add assistant --url https://assistant.example.com --event message.received
```

The core prints two secrets once: the add-on's **token**, for its calls to the core, and its
**event secret**, to check the events it receives and the core's reads of live details and requests
for links:

- The token and the event secret are printed once: the core keeps only a hash of the token, and no
  command shows either again. Store them where the add-on reads them right away;
  `hd addon new-token <name>` issues new ones when they were not kept.
- `hd addon set-url <name> <url>` changes the URL, as
  [Changing the URL or the secrets](#changing-the-url-or-the-secrets) says.
- The name, the events and the scopes cannot be changed, and nothing removes an add-on. A second
  `hd addon add` with the same name is refused (`there is already an add-on called assistant`).
- The name is an identifier: agents read the name of the add-on's system as it is written, which
  the add-on gives the core itself (see [Display name](#display-name)). A name that another add-on
  shows as its display name, in any case, is refused too.
- The URL is the address the add-on itself answers at. The core calls it there and nowhere else: no
  call of the core to an add-on follows a redirect, such as one from `http` to `https` or to
  another path. An event answered with one is not delivered: it is retried as any other, and
  Administration shows the redirect as the reason; a read of live details or asset states, or a
  request for a link, gets nothing from the add-on.

`hd addon disable <name>` switches it off: its token is refused and its events wait;
`hd addon enable <name>` delivers them.

A mistake in the name, the events or the scopes is put right by registering the add-on again under
another name, which gets a token and event secret of its own, and switching the old one off with
`hd addon disable`. The old one keeps its names, so agents read the new one by its registered name
unless it gives a display name of its own (see [Display name](#display-name)): choose a name that
reads well. What the old one did stays its own: the tickets it opened, and the assets it
supplied, which keep it as their source; the new one's assets are matched to them as link
proposals for an agent to accept, as
[the Zabbix add-on's README](../addons/zabbix/README.md#registering-it-on-the-core) says for its
hosts.

### Changing the URL or the secrets

`hd addon set-url <name> <url>` changes the URL the core reaches the add-on at, checked as
`hd addon add` checks it: the core sends the add-on's events and asks for its live details there
from then on, and retries its undelivered events there at once. Those who manage add-ons can also
change it on the Administration page, on the add-on's row.

`hd addon new-token <name>` issues the add-on a new token and a new event secret together,
printed once in the lines `hd addon add` prints: the old token is refused from then on, and the
core signs its events, its reads of live details and its requests for links with the new event
secret. Events not delivered yet are not lost: they wait, and go out signed with the new event
secret, those whose delivery failed before retried at once. In this order:

1. `hd addon disable <name>`: its events wait.
2. `hd addon new-token <name>`.
3. Give the add-on the new token and event secret where it reads them, and restart it.
4. `hd addon enable <name>`: the events that waited go out, signed with the new event secret.

Until the add-on has them, the core refuses its calls, and the add-on refuses the core's events
and reads, which are signed with a secret it does not know.

## Events: core to add-on

The core sends each event as `POST <url>/events` with a JSON body:

```json
{
  "id": "6f1c…",
  "kind": "message.received",
  "created_at": "2026-11-21T09:00:00Z",
  "data": { … }
}
```

and these headers:

| Header | Value |
|---|---|
| `hd-event-id` | The event's id; the same on every retry, so the add-on can skip duplicates. |
| `hd-timestamp` | Seconds since the Unix epoch when this attempt was sent. |
| `hd-signature` | `sha256=` and the hex HMAC-SHA-256 of `<hd-timestamp>.<raw body>`, keyed with the event secret. |

The add-on must check the signature over the raw body before parsing it, and should refuse a
timestamp more than five minutes away from its own clock. The `hd-event-id` header is not signed:
to skip duplicates, use the `id` inside the verified body.

Answer quickly and do the work in the background: the core waits at most 10 seconds and delivers to
add-ons one event at a time. Once the core has a 2xx answer it does not send that event again, so an
add-on that fails later must retry the work itself. Any 2xx answer counts as delivered; anything
else, a redirect included, or no answer within 10 seconds, is retried after 30 seconds, then with a
doubling delay up to an hour, twelve times in all. Take bodies of up to 8 MiB, as the SDK's events
router does: an e-mail's text is at most 1 MiB, but JSON can write a character in six bytes. Events
may arrive more than once and, across retries, out of order.

### `message.received`

A message arrived and the core routed it to a ticket or to the inbox, or a requester wrote it in
the portal, opening a ticket with it or on a ticket (then on the ticket, without a Message-ID,
from the address they signed in with, and its subject is the ticket's title; written on a closed
ticket, it opens a new one, as an e-mail answering it does).

| Field | Meaning |
|---|---|
| `message_id` | The message's id in the core. |
| `ticket_number` | The ticket it joined or opened, or `null` when it waits in the inbox. |
| `from_address`, `from_name` | The sender. An e-mail's sender name is at most 200 characters: a longer one is cut, and ends with an ellipsis. |
| `subject`, `body_text` | The subject and the plain-text body. An e-mail's subject is at most 500 characters, cut as the name is. Its body is at most 1 MiB: a longer one is cut, and its last line says so. Of an e-mail over the core's size limit, or that the mail server does not give whole, at most the headers are read: its `body_text` says so in place of the body. |
| `automatic` | `true` when a mail system wrote the message by itself, such as an out-of-office reply, as its headers say (`Auto-Submitted`, `Precedence`). It joined the ticket it answers without changing anything else there, or waits in the inbox; it never opens a ticket. A delivery report is not marked. Missing, take it as `false`: in an event from a core older than this field, or recorded before the core was upgraded. |

### `ticket.opened`

An agent opened a ticket, by hand or from an inbox message, or an add-on opened one with
`POST /api/addon/tickets`. (A ticket opened by an incoming message, or by a requester in the
portal, is announced by its first message's `message.received`, with its `ticket_number`.)

| Field | Meaning |
|---|---|
| `ticket_number` | The new ticket. |

### `ticket.state_changed`

A ticket moved from one state to another (`open`, `waiting`, `resolved`, `closed`), recorded in
the same transaction as the change. A move that leaves the state as it was sends nothing, and a
closed ticket never moves again. A ticket is closed only once resolved, so an agent who finishes
with one that is open or waiting sends you two changes, first to `resolved` and then to `closed`; by a
core older than this rule, one closed from another state sends `closed` alone.

```json
{ "ticket_number": 42, "old_state": "waiting", "new_state": "open",
  "changed_by": { "kind": "agent", "agent": { "id": "…", "name": "Marco Bellini" } } }
```

| Field | Meaning |
|---|---|
| `ticket_number` | The ticket. |
| `old_state`, `new_state` | The state it left and the state it is in now; never the same. |
| `changed_by` | Who or what changed it, by `kind`. |
| `waiting_reason` | Why the ticket waits, when `new_state` is `waiting`: `customer`, `third_party` (a supplier or another third party) or `agreed_intervention`, one agreed for a date. Left out with any other state, by a core older than this field, and in the changes recorded before the core was upgraded. More reasons may come: skip one you do not know. |
| `agreed_date` | With the reason `agreed_intervention`, the day it is agreed for, by the help desk's time zone, as year, month and day: `2027-06-29`. Left out otherwise. |
| `reference` | Your ticket reference, when you opened the ticket with one (see [Tickets](#tickets)); left out otherwise, and never sent to other add-ons. |

| `kind` | When | Other fields |
|---|---|---|
| `agent` | An agent moved the ticket by hand, with a reply (to the state they picked), by attaching an inbox message to it (which reopens a waiting or resolved ticket), or by resolving the children of a parent ticket (one event per child that changed). | `agent`: the agent's `id` and `name`. |
| `message` | A received message joined the ticket and reopened it. Its sender is not always the ticket's requester: a key requester's answer, for one, joins the ticket too. | `message_id`: the message, which `message.received` announces too. |
| `addon` | An add-on resolved a ticket it opened, with `POST /api/addon/tickets/{number}/resolve`; `new_state` is then `resolved`. | `addon`: the add-on's name, as in `opened_by_addon`. |
| `product` | The product itself, with nobody asking: a ticket that waited for an intervention agreed for a date returned to Open on that day. `old_state` is then `waiting` and `new_state` is `open`. | None. |

A waiting ticket whose reason or date alone changes sends nothing, as its state is the same: the
reason you were told can be another by the time you act.

More kinds may come: skip a `kind` you do not know. Receiving the event needs no scope; reading
the ticket afterwards needs `tickets:read`. A ticket being opened is no change of state: it is
announced by `ticket.opened` or `message.received`.

## Live details: core to add-on

Whenever agents look at an asset, the core asks the add-on the asset comes from (its source) and
each add-on linked to it for the asset's live details, each with its own reference for it: on the
asset's page; on a ticket, for all its assets in one read, whose first open problems and measures
show beside the conversation; and on a customer's page, to name the open problems of the first 20
assets listed with a problem or a warning, under the page's filters, those with a problem first, at
most 4 assets at a time. Each of these pages asks again every minute while it is open:

```
GET <url>/assets/{reference}
```

The reference is percent-encoded as one path segment, so `host 10/42` arrives as
`/assets/host%2010%2F42`. The request carries `hd-timestamp` and `hd-signature`, made as for
events but over `GET /assets/<reference>`, with the reference as the add-on gave it (not
percent-encoded), in place of a body: check them before answering. The add-on answers 200 with:

```json
{ "state": "warning",
  "fields": [{ "label": { "en": "Disk /var", "it": "Disco /var" }, "value": "91% full" },
             { "label": "Uptime", "value": "12 days" }],
  "links": [{ "label": { "en": "Open in Watchtower" },
              "url": "https://watchtower.example.com/hosts/1042" }] }
```

| Field | Meaning |
|---|---|
| `state` | `ok`, `warning` or `problem`: how the asset is doing in the add-on's system. |
| `fields` | Up to 40 values, each with its `label`. A value is written as a label is, `{ "en": "Off", "it": "Disattivato" }` or a single string taken as English, at most 500 characters in each language, and may be blank. Optional. |
| `links` | Up to 10 `http` or `https` links (at most 2000 characters each) into the add-on's system, each with its `label`. Optional. |

A `label` (at most 100 characters) is written in every language of the agents' UI, as a
rationale is (`GET /api/addon/whoami` lists them); a single string is taken as English. Agents
read the label in their language; when it is missing, in English; and only when both are
missing, in the first language the add-on gave. They read a field's value the same way, so give in
every language a value that the add-on's system words in them, as an availability, and as a single
string one that has no language, as a name or an address. They see the fields, state and links
beside the asset. A core older than values per language (0.11.0 and earlier) takes an answer with
one as unavailable as a whole: there, give every value as a single string.

Beside its fields, an add-on may give typed values: the asset's open problems, measures such as
CPU, memory and disks, and times such as when it started
([ADR 0018](../docs/adr/0018-live-details-carry-typed-values-and-one-add-on-speaks-for-each-standard-measure.md)).
Typed values carry no language: the core formats numbers, units, sizes and times in each agent's
language. All of them are optional, and a key the core does not know is left out, so an older
core reads the rest of the answer as before and an add-on that gives none of them is read as
before; an older core reads at most 20 fields, though, and an answer with more is unavailable
there. An answer with all of them:

```json
{ "state": "problem",
  "problems": [{ "name": "CPU utilization is over 90% for 5 minutes", "state": "problem",
                 "severity": "High", "since": "2026-12-07T07:12:00Z",
                 "url": "https://watchtower.example.com/problems/7731" },
               { "name": "Less than 10% free on C:", "state": "warning",
                 "severity": { "en": "Warning", "it": "Bassa" } }],
  "problems_total": 3,
  "measures": [{ "label": { "en": "CPU" }, "value": 97.5, "unit": "percent", "state": "problem",
                 "measure": "cpu", "as_of": "2026-12-07T09:58:00Z" },
               { "label": { "en": "Disk C:", "it": "Disco C:" }, "value": 461708984320,
                 "unit": "bytes", "max": 511101108224, "state": "warning",
                 "measure": "volume:C:" },
               { "label": { "en": "CPU temperature", "it": "Temperatura CPU" }, "value": 71,
                 "unit": "celsius" },
               { "label": { "en": "Disk I/O" }, "value": 240, "unit": { "text": "IOPS" } }],
  "times": [{ "label": { "en": "Started", "it": "Avviato" }, "at": "2026-11-21T06:40:00+01:00",
              "measure": "boot" }],
  "fields": [{ "label": { "en": "Operating system", "it": "Sistema operativo" },
               "value": "Windows Server 2022 Standard", "measure": "os" },
             { "label": { "en": "Firewall" }, "value": { "en": "Off", "it": "Disattivato" },
               "state": "warning", "as_of": "2026-12-07T06:00:00Z" }],
  "links": [{ "label": { "en": "Open in Watchtower" },
              "url": "https://watchtower.example.com/hosts/1042" }] }
```

| Field | Meaning |
|---|---|
| `problems` | Up to 20 open problems, worst first as the add-on orders them. Optional. |
| `problems[].name` | What is wrong, in the language of the add-on's system, at most 300 characters. |
| `problems[].state` | `warning` or `problem`. |
| `problems[].severity` | The severity in the words of the add-on's system, written as a label is: in every language of the agents' UI, `{ "en": "Warning", "it": "Bassa" }`, or a single string taken as English, at most 50 characters in each language. Agents read it in their language, else in English, as a label; one with no text is no severity. Optional. |
| `problems[].since` | When the problem started. Optional. |
| `problems[].url` | An `http` or `https` link to the problem in the add-on's system, as links are. Optional. |
| `problems_total` | How many problems are open, when there are more than those listed; not fewer than those listed. Optional. |
| `measures` | Up to 30 measures. Optional. |
| `measures[].label` | As a field's label. |
| `measures[].value` | A number. |
| `measures[].unit` | `percent`, `bytes`, `bits_per_second`, `celsius` or `rpm`; or `{ "text": "IOPS" }`, at most 20 characters shown as given, for any other unit. |
| `measures[].max` | The largest the value can be, as a disk's size, which makes the measure a bar; above 0. A `percent` is a bar out of 100 without it. Without it, other units show the value as a number. The value may be below 0 or above `max`. Optional. |
| `measures[].state` | `ok`, `warning` or `problem`: how the add-on's system judges the value, which colours it. The core sets no thresholds of its own. Optional. |
| `measures[].measure` | The standard measure the value is, below. Optional. |
| `measures[].as_of` | When the value was read, if not now: agents see when once it is older than 15 minutes. When the add-on's system keeps a value that has not changed without reading it again, the latest instant the add-on knows the value still held. Optional. |
| `times` | Up to 10 instants, as when the asset started, which agents see as how long ago. Optional. |
| `times[].label` | As a field's label. |
| `times[].at` | The instant. |
| `times[].measure`, `times[].as_of` | As for measures. Optional. |
| `fields[].state` | `ok`, `warning` or `problem`, which colours that field alone, as a firewall that is off. Optional. |
| `fields[].measure`, `fields[].as_of` | As for measures. Optional. |

Instants (`since`, `at`, `as_of`) are RFC 3339, with their offset: `2026-12-07T07:12:00Z`. A
state of a problem, measure or field does not change the asset's state, which is the answer's
`state` alone. The whole answer stays within 64 KiB, even where each list keeps its own limits:
an add-on that fills every list to its most, with the longest texts, must leave some out.

A **standard measure** says that a value is one that other add-ons may give of the same asset:
`cpu`, `memory`, `volume:<name>` (a volume by its name, as `volume:C:` or `volume:/var`), `boot`
(when the asset started) or `os` (its operating system). When two add-ons of an asset give the
same one, agents see the value of the add-on that comes first in the order the help desk sets,
and the next one's only when the first does not answer or does not give it. A value whose `as_of`
is more than 15 minutes old by the core's clock yields to the first later add-on whose value of
the same standard measure is current, with an `as_of` within 15 minutes or none; when no later
one is, the first's shows however old it is. An add-on with one old value of a standard measure
yields that measure as a whole, so give `as_of` as when the value was read, or the latest instant
the add-on knows it still held, and leave it out only for a value read now.
Volume names compare ignoring case, the spaces around them and trailing `/` and `\`, with any
spaces between those, and a drive letter reads as the drive: `C:\`, `C: \`, `c:` and `C:` are the
volume `C:`, `/var/` and `/Var /` are `/var`, and `/` stays `/`. A volume name has at most 200
characters. Values that are not one of these, such as a temperature or an antivirus, name no
standard measure and are always shown.

An add-on answers for every asset it supplies or is linked to. The core
asks every add-on at once, at most 8 reads of one add-on at a time, the others waiting their
turn, and all of them end within one deadline 2 seconds after the agents' page asked, whatever
is still under way, so one slow add-on holds nothing else up. On a ticket, an add-on is asked
first for the assets with a problem, then those with a warning, then the rest, by the states the
core last had from the add-ons' bulk reads (see below), so that a slow add-on leaves those that
need attention the last without an answer; the ticket shows its assets in its own order all the
same. When the add-on does not answer by
then, answers any other status (404 included), or answers anything that does not keep to the
above as a whole (an unknown state, unit or standard measure, too many fields, problems,
measures or times, a text too long, an instant that is not RFC 3339, a link to another scheme,
more than 64 KiB), agents see its details as unavailable, and the core's log says why. The core does
not follow redirects (see [Registering](#registering)). A switched-off add-on is not
asked: its details are unavailable. Answer from what the add-on already knows rather than asking its
own system on every read.

Retired assets and the assets of offboarded customers are not asked about. Being asked needs no
scope. A linked add-on is asked with the reference it was linked by, the one its link proposal
carried.

## Asset states: core to add-on

Agents see the assets of all their customers in one list, grouped by their asset state, and the
number of assets with a problem beside it
([ADR 0015](../docs/adr/0015-the-asset-list-reads-every-add-on-s-states-at-once-and-keeps-them-only-in-memory.md)).
Asking for the live details of hundreds of assets one at a time would be too slow, so an add-on
may also answer, in one read, the state of every asset it supplies or is linked to:

```
GET <url>/assets
```

The read is optional: an add-on that does not offer it answers 404 and keeps working as before,
its assets having no state from it in the list. The request carries `hd-timestamp` and
`hd-signature`, made as for events but over `GET /assets` in place of a body: check them before
answering. The add-on answers 200 with:

```json
{ "assets": [
    { "reference": "host-1042", "state": "problem",
      "summary": { "en": "2 problems, severity High", "it": "2 problemi, gravità Alta" },
      "remote_access": { "views": ["desktop", "terminal"], "online": true } },
    { "reference": "host-1043", "state": "ok", "summary": "online for 3 days" } ] }
```

| Field | Meaning |
|---|---|
| `reference` | The add-on's reference for the asset: the one it supplied the asset with, or was linked by. Each asset once. |
| `state` | `ok`, `warning` or `problem`, as in the asset's live details. |
| `summary` | Why, in a line, written as a label is in live details, at most 200 characters in each language; agents read it as the add-on wrote it. Optional. |
| `remote_access` | The views of remote access the add-on offers on the asset, as in its [live details](#offering-it). Optional. |

The answer lists at most 10,000 assets and weighs at most 4 MiB. The core asks each switched-on
add-on that is the source of, or is linked to, an asset an agent's list, count or single asset
read is about to show, or an asset of a ticket the agents' ticket list is about to show (each row
says whether one of the ticket's assets has a problem), waits for it at most 5 seconds and keeps
what it answered, or that it did not, 30 seconds in its memory, shared by every agent; it never
stores it. Meanwhile it asks the add-on no more: one read in 30 seconds, and every request that
arrives while that read is under way, of the ticket list as of the list of assets, waits for it,
at most 5 seconds. Each replica of the core keeps its own.

What agents see of each of the add-on's assets in the list:

- the state and summary it gave;
- no answer, when it did not answer within 5 seconds or could not be reached, or left the asset
  out of its answer;
- nothing from it, when it answered any other status (404 included) or anything that does not
  keep to the above as a whole (an unknown state, an asset given twice, a summary too long, more
  than 10,000 assets or 4 MiB); the core's log says why.

The asset's state is the worst its add-ons give: problem, then warning, then no answer, then ok.
The list never falls back to asking for live details one asset at a time for the states. On a
customer's page it asks the live details of the first 20 assets listed with a problem or a warning,
under the page's filters, those with a problem first, at most 4 assets at a time, only to name
their open problems, as
[Live details](#live-details-core-to-add-on) says. Answer from what the add-on already
knows, as for live details, rather than asking its own system on every read. Being asked needs
no scope.

## Remote access: core to add-on

An add-on can offer agents remote access to the assets it supplies or is linked to: one view of
the device, its `desktop`, `terminal` or `files`, opened through a link that ends after a while
and is made at each opening
([ADR 0014](../docs/adr/0014-remote-access-by-short-lived-links-an-add-on-makes-for-one-device.md)).
It is off unless the add-on's configuration turns it on, since the add-on's account in its system
then needs the rights to control devices remotely. The help desk decides who may open it: agents
whose role controls assets remotely, on assets of their customers. It records every remote
session and refused attempt, since in the add-on's system the session runs as the add-on's
account, labelled with the agent's name.

### Offering it

The add-on says in the asset's [live details](#live-details-core-to-add-on) which views it offers
and whether the device can be reached now:

```json
{ "state": "ok",
  "remote_access": { "views": ["desktop", "terminal", "files"], "online": true } }
```

| Field | Meaning |
|---|---|
| `views` | The views it opens on that asset. A view the core does not know is left out, and an empty list, like no `remote_access` at all, offers none. |
| `online` | Whether the device can be reached now: agents see the views of a device that is offline, but cannot open them. |

Agents whose role allows it see Desktop, Terminal and Files on the asset's page, and beside it
on a customer's assets and on a ticket, for the views offered.

### The link

When an agent opens a view, the core checks the agent's permission and customer access, that the
asset is active and the add-on switched on, and reads the asset's live details again: the view
must be offered and the device online. It records the remote session, then asks the add-on:

```
POST <url>/assets/{reference}/remote-access
```

```json
{ "view": "desktop", "agent_name": "Marco Bellini" }
```

The reference is percent-encoded as one path segment, as for live details. The request carries
`hd-timestamp` and `hd-signature`, made as for events but over `POST
/assets/<reference>/remote-access`, a line feed and the raw body, with the reference as the add-on
gave it (not percent-encoded), in place of the body alone: check them before answering. Label the
session in the add-on's system with `agent_name`, so that its log shows who it was for. The
add-on answers 200 with:

```json
{ "url": "https://mesh.example.com/sharing?c=…", "ends_at": "2026-12-04T10:00:00Z",
  "id": "a1b2c3" }
```

| Field | Meaning |
|---|---|
| `url` | An `http` or `https` URL, at most 2000 characters as written and once percent-encoded, that opens that view of that device without signing in. The agent's browser goes there in a window of its own. |
| `ends_at` | When the link ends (RFC 3339), and with it the session: the add-on chooses, 60 minutes unless it is set otherwise. It must be later than now and at most 485 minutes from now: the longest session, 480 minutes, and five for the clocks to differ. |
| `id` | The add-on's identifier for the session, such as the share's id in its system: once trimmed, not empty, at most 255 characters, without control characters, and given before to no other session or refused attempt. The help desk's record keeps it, so that a session in the add-on's system's log is matched to the agent. |

or 409 with the reason it gives no link:

| `refused` | When |
|---|---|
| `offline` | The device cannot be reached now. |
| `no_rights` | The add-on's account in its system lacks the rights to open it. |
| `not_offered` | The add-on no longer offers that view on the asset, or does not know the asset by that reference. |

The core waits 10 seconds and follows no redirect. Anything else (another status, no answer in
time, a link that is not `http` or `https` or is longer than 2000 characters, an `ends_at` already
past or too far ahead, an `id` that is empty, longer than 255 characters, has control characters
or was given before to another session or refused attempt, more than 16 KiB) is the add-on's
failure: the record says so, the agent reads that the core's log says why, and the log does, and
the agent's browser gets no link. A link the core refuses for its `url` or its `ends_at` keeps its
`id` in the record, unless given before, so that what the add-on made in its system is matched to
the attempt, which is no session. The link itself goes to the agent's browser and nowhere else: the core neither keeps
nor logs it, and an add-on should keep it no longer than its system needs to end the session.

### The end

With the scope `remote_sessions:write`, the add-on says when a session ended, such as when its
system reports that the agent closed it:

```
POST /api/addon/remote-sessions/end
```

```json
{ "id": "a1b2c3" }
```

The core ends the session in its record then (204). Saying so again, or after the link's end,
changes nothing (204 again); an `id` the add-on gave no session, another add-on's or that of a
link the core refused included, is not found (404). The call is optional: a session whose end the
add-on never says has ended at the link's end, which the record says. The scopes of a registered
add-on do not change (see [Registering](#registering)), so an add-on registered without this one
tells the core nothing, and its sessions end at their links' end.

## Calls: add-on to core

The add-on calls the core's API with `Authorization: Bearer <token>`. Each operation needs a scope
given at registration (`hd addon add … --scope <scope>`); without it the core answers 409 with a
sentence saying which scope is missing.

| Call | Scope | What it does |
|---|---|---|
| `GET /api/addon/whoami` | none | The add-on's name, scopes and the languages of the agents' UI. |
| `PUT /api/addon/display-name` | none | Gives the name of the add-on's system as it is written, which agents read (see [Display name](#display-name)). |
| `GET /api/addon/customers` | `directory:read` | Customers that can get tickets, with their mail domains and external references. |
| `GET /api/addon/external-references/offboarded` | `directory:read` | The external references of offboarded customers, without the customers. |
| `GET /api/addon/customers/{id}/assets` | `directory:read` | A customer's active assets. |
| `GET /api/addon/customers/{id}/services` | `directory:read` | The active services a customer uses. |
| `GET /api/addon/topics` | `directory:read` | The topics agents can give a ticket, at every level of the list, each followed by the topics under it, with its `path` in each language of the agents' UI (`{"en": "Account › Unlock", "it": "Account › Sblocco"}`); retired ones are left out. |
| `GET /api/addon/tickets?requester_email=…` or `?customer=…` | `tickets:read` | Tickets that are not closed, of the requester the address belongs to (any of their addresses) or of a customer. |
| `GET /api/addon/tickets/{number}` | `tickets:read` | A ticket with its messages (each with `automatic`, as in [`message.received`](#messagereceived), and with `sent_on_ticket`, the number and title of the other ticket a reply was sent on, when the children of a parent were resolved together and the requester of several got the message once: nothing more was sent for this one), links and open proposals, whether an agent has worked on it, in `follows` the closed ticket a message on it opened this one from (by e-mail, in the portal or by an agent from the inbox), and in `followed_by` the tickets that follow this one, newest first, each by number and title; internal notes, announcements and remote sessions are never given to add-ons. |
| `GET /api/addon/tickets/by-reference?reference=…` | `tickets:read` | The ticket the add-on opened with that ticket reference, in any state. |
| `GET /api/addon/tickets/opened` | `tickets:read` | Every ticket the add-on opened that is not closed, with its ticket reference. |
| `POST /api/addon/proposals` | `proposals:write` | Proposes something to the agents. |
| `POST /api/addon/assets` | `catalog:write` | Creates an asset of a customer known by the add-on's reference, or updates the one the add-on supplied with that reference; proposes a link instead when the customer already has a matching asset. |
| `PUT /api/addon/assets/{id}` | `catalog:write` | Updates an asset the add-on is the source of. |
| `POST /api/addon/assets/{id}/retire` | `catalog:write` | Retires an asset the add-on is the source of. |
| `POST /api/addon/assets/{id}/unlink` | `catalog:write` | Unlinks the add-on from an asset it is linked to, which stays as it was. |
| `POST /api/addon/tickets` | `tickets:write` | Opens a ticket without a requester for a customer, or answers the one the add-on opened before with the same ticket reference. |
| `POST /api/addon/tickets/{number}/notes` | `tickets:write` | Adds an internal note to a ticket. |
| `POST /api/addon/tickets/{number}/resolve` | `tickets:write` | Resolves a ticket the add-on opened. |
| `PUT /api/addon/names` | `names:write` | Replaces the name list of the add-on's system, which agents pick customers' external references from. |
| `PUT /api/addon/conflicts` | `conflicts:write` | Replaces the list of conflicts the add-on reports, which those who manage add-ons read in its state. |
| `POST /api/addon/remote-sessions/end` | `remote_sessions:write` | Says that a remote session the add-on opened has ended (see [Remote access](#the-end)). |

A requester has one or more e-mail addresses, each belonging to exactly one requester. A ticket's
`requester` carries them all in `addresses`, the first registered first; `reply_to` is the address
the requester last wrote from on that ticket, where a reply goes, and is empty when they have not
written on it; `last_picked` is then the address an agent picked for the last reply there.
`email`, there and in `requester_email` of the ticket lists, is the address a reply goes to:
`reply_to` when there is one, else `last_picked`, else the first address.

An asset, in a customer's asset list, has its `kind` (a name from the help desk's list of asset
kinds) and `name`, its `serial_number`, its `hardware_uuid` and its own `site` (`{"id", "name"}`,
one of its customer's sites) when it has them, `source_addon`, the add-on it came from, if any,
and `linked_addons`, the names of the other add-ons linked to it (see
[Linked add-ons](#linked-add-ons)), with
`reference`, the add-on's own reference for it, when the add-on reading it is its source or linked
to it; another add-on's reference is not given. Add-ons are not told its holder, the requester it
has been given to, nor the site it is at through them.

A customer's `external_references` are the names other systems use for it, each a `system` and a
`name` in it, such as a group in a monitoring tool: `[{"system": "Watchtower", "name":
"Brightfield/Offices"}]`. A customer can have several in the same system, and a name names exactly
one customer within its system. The core compares systems and names ignoring case, so an add-on
looking up a name of its own system should too. Agents who manage customers set them, picking
from the names the add-on lists in a system it lists them for (see
[Names of the add-on's system](#names-of-the-add-ons-system)); add-ons only read them. Offboarded
customers are not listed, and neither are their references there;
`GET /api/addon/external-references/offboarded` gives those references alone, as `system` and
`name`, without saying whose they are, since a name an offboarded customer has stays covered and
nothing of it is imported (see below).

The full request and response shapes are in the core's OpenAPI specification
(`hd openapi`, or `/api/openapi.json` on a running core), which also describes the body of
`ticket.state_changed`, the read of live details (`live_details`) and the request for a link
(`remote_access`) among its `webhooks`.

### Display name

The name an add-on is registered with is an identifier, for commands, configuration and the API.
What agents read is the name of the add-on's system as it is written, which the add-on gives the
core itself, so that nobody types it at registration:

```json
{ "display_name": "Watchtower" }
```

- `PUT /api/addon/display-name` gives it (204); it needs no scope. The core keeps the latest one
  given, and agents read it wherever the add-on is named: the asset page and list, a ticket's
  assets, live details, remote access, proposals, Administration and the core's sentences to them.
  It is one name, not one per language: it is a product's name.
- Trimmed, it is at most 50 characters, without control characters; one that does not fit is
  refused (409) with a sentence, and the one given before stays. An empty one, or `null`, gives
  none. The field is required: a body without it is refused (422) and changes nothing.
- An add-on has its display name to itself: one that equals, case aside, the registered name or the
  display name of another add-on is refused (409) with a sentence that names that add-on, which
  counts switched off too, and the add-on keeps the one it had, or none. The registered name of the
  add-on itself is free to it, and so is the display name it has, given again as it is. Of two
  add-ons of the same system on one core, the first to give the name has it, and agents read the
  other by its registered name; add-ons that had the same one before the core refused it keep it.
- An add-on that gives none, such as one of an earlier version, is read by its registered name:
  the UI writes it with a capital letter, the core's sentences as registered.
- Give it at every start, where the add-on first calls the core, and again whenever the core did
  not take it, such as at every round or wherever the add-on calls `whoami` again: a running
  installation then reads it from the add-on's next start on. A call the core refuses, or a core
  older than the call (404), should not stop the add-on: the SDK's `offer_display_name` logs a
  warning and goes on.
- It is not the `system` of the add-on's name list (see
  [Names of the add-on's system](#names-of-the-add-ons-system)), which names where external
  references are and which an installation may set.

The Rust SDK gives it with `Client::give_display_name`; the Zabbix, MeshCentral and Assistant
add-ons give "Zabbix", "MeshCentral" and "Assistant" at every round, or with the agents' languages.

### Supplying assets

An add-on such as an inventory or monitoring integration supplies the assets of its system to the
help desk's catalog. It is their source: only it changes what it supplied, and it changes nothing
else.

```json
{ "reference": "host-1042", "customer_id": "…", "kind": "Laptop", "name": "PC-0042",
  "serial_number": "SN-0042", "hardware_uuid": "{7D3A9C1E-5B2F-4E8A-9C61-0F2B8D4E6A13}",
  "site": "Head office" }
```

- `reference` is the add-on's own identifier for the asset, such as a host's id in its system,
  compared exactly once trimmed. `POST /api/addon/assets` with a reference the add-on has not
  given before creates the asset (201); with one it has, it updates that asset instead (200), so
  the add-on can send its whole inventory again safely. A reference names one asset of one
  customer for good: an asset never changes customer, and the core refuses (409) a reference of
  another customer's asset.
- `kind` is the name of an asset kind of the help desk's list and `site` the name of one of the
  customer's active sites, both compared ignoring case; the add-on maps its own kinds and places
  to them in its configuration. An unknown kind, or a site that is not one of the customer's
  active sites, is refused (409) with a sentence saying which. A kind's icon is the agents' to
  choose: nothing an add-on sends sets it.
- `hardware_uuid` is the system UUID the computer's firmware reports (SMBIOS), which identifies
  the machine across systems. The core keeps it in the 8-4-4-4-12 form, lower case
  (`7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a13` above), whatever the case, surrounding white space or
  pair of braces it comes with. A value that is not a UUID in that form, 32 digits without hyphens
  or a `urn:uuid:` prefix included, and the placeholders some firmware reports
  (`00000000-0000-0000-0000-000000000000`, `ffffffff-ffff-ffff-ffff-ffffffffffff`,
  `03000200-0400-0500-0006-000700080009`) are stored as none, and the asset is supplied all the
  same: send what your system reports, without filtering it.
- Each call sends the whole asset: a `serial_number`, `hardware_uuid` or `site` left out is
  cleared. The answer is the asset as add-ons read it, with its `id` and `reference`.
- `PUT /api/addon/assets/{id}` updates an asset by its id, with the same fields but `reference`
  and `customer_id`; `POST /api/addon/assets/{id}/retire` retires it when it leaves the add-on's
  system (204, also when it is already retired). A retired asset stays on its tickets and loses
  its holder. Supplying it again with its reference (`POST`) brings it back; updating it by its
  id is refused (409), since what the add-on sends then may be older than the retirement.
- An add-on never gives an asset a holder: a `holder_id` or `holder` is refused (409). Agents
  choose the holder, and supplying the asset again leaves it. An asset entered by hand or
  supplied by another add-on, or one of an offboarded customer, is refused (409) by both calls.

Agents see which add-on an asset comes from; they still give it a holder, but do not change its
kind, name, serial number, hardware UUID or site, nor retire it, except by linking it into another
asset (see [Linked add-ons](#linked-add-ons)).

An add-on brings the catalog in line with its system in rounds, as often as it chooses. In one
round it reads its whole system, then the assets it is the source of or linked to from each
customer's asset list (`GET /api/addon/customers/{id}/assets`, telling the two apart by
`source_addon`), and then:

- supplies every asset it wants now, except those it is linked to, which it leaves as they are
  (see [Link proposals](#link-proposals) and [Linked add-ons](#linked-add-ons)); one whose
  reference answers it retired, since its source retired it, it unlinks itself from;
- retires the assets it is the source of and no longer wants, and unlinks itself from the linked
  assets it no longer wants;
- leaves as they are the assets of what is in conflict, such as a host in groups of two customers;
- leaves as they are all the assets of a customer with an external reference to a name the
  add-on no longer sees in its system, because it was deleted or the add-on lost access to it
  ([ADR 0011](../docs/adr/0011-an-add-on-leaves-alone-what-it-no-longer-sees.md)). The add-on
  does not know which name each asset came from, so it retires and unlinks none of that
  customer's assets, but still supplies and updates those it sees. It reports the name as a
  conflict, saying that it is no longer visible and that its external reference should be removed
  if it was deleted; once no external reference has the name, the next round retires what left
  its system as usual. A renamed name behaves the same: the old one is no longer seen. When the
  add-on's references for its assets do not contain the name, as a monitoring tool's host ids do
  not, then once agents pick the new name the add-on supplies the same assets under it, holders
  included; a reference that contains the name changes with it, and gives new assets;
- replaces its list of conflicts at the end.

When a read fails, of its system or of the core, the round stops before it supplies or retires
anything, and the next round tries again; a call the core refuses is counted, and the round goes
on. What the add-on no longer wants is what it did not find in its system, so a read of its
system that is partial, such as one that gave up half way, would retire everything missing from
it: the add-on reads its whole system successfully before it supplies or retires anything. The
Rust SDK runs such a round from the core's reads on (`catalog::Round`,
[`rust/README.md`](rust/README.md)): it stops only when a read of the core fails, so the add-on
reads its system before calling it, and finds the names it no longer sees with
`coverage::Coverage::unseen`. The round reports those names as conflicts itself, before the
add-on's own.

### Link proposals

When `POST /api/addon/assets` would create an asset (a reference the add-on has not given before)
and the customer already has an active asset with the same hardware UUID, else the same serial
number, else the same name, serial numbers and names compared ignoring case, entered by hand or
supplied by another add-on, the core does not create a second one. It records a link proposal,
that the add-on's asset is that existing one, and answers 202 with it:

```json
{ "id": "…", "addon": "watchtower", "reference": "host-1042", "customer_id": "…",
  "name": "PC-FRONTDESK", "serial_number": null,
  "hardware_uuid": "7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a13", "matched_by": "hardware_uuid",
  "asset_id": "…", "asset_name": "WIN-3K2F8QJ1",
  "asset_hardware_uuid": "7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a13", "matched_asset": null,
  "created_at": "2026-11-27T09:00:00Z" }
```

- `asset_id` and `asset_name` name the asset that matched, `asset_hardware_uuid` is its hardware
  UUID as it is now, and `matched_by` says by what:
  `hardware_uuid`, `serial_number` or `name`. The hardware UUID decides over the serial number,
  which decides over the name, when they match different assets; among several, the oldest asset
  is proposed. `hardware_uuid` is the one the add-on sent, as the core keeps it (see
  [Supplying assets](#supplying-assets)), or null.
- Two hardware UUIDs that both exist and differ are two machines: an asset whose hardware UUID
  differs from the one the add-on sent never matches, whatever its serial number or name, and is
  left out before the oldest is taken. A hardware UUID missing on either side, or stored as none,
  blocks nothing: the serial number and the name match as without it, so an add-on that never
  sends one sees no change.
- It is always a proposal, even when the hardware UUIDs are the same: only agents link an add-on
  to an asset.
- The add-on's own assets never match: two assets with the same name in the add-on's system are
  two assets. Retired assets and assets of other customers do not match either.
- Sending the asset again while the proposal is open records no second proposal: the answer is
  the same proposal, still 202, now with the `name`, `serial_number` and `hardware_uuid` just
  sent, so that agents compare what the add-on sends now. It stays open, proposing the same asset
  for the same reason, even when that asset was renamed or retired meanwhile, or what the add-on
  sends now would match another asset or none: an agent decides. Only when agents link that asset
  into another by hand (see [Linked add-ons](#linked-add-ons)) is the proposal about another asset:
  `asset_id`, `asset_name` and `asset_hardware_uuid` are then of the one they chose, while
  `matched_asset` (`id` and `name`), null until then, is the one that matched. If agents could not
  accept it on the chosen asset, it is discarded instead. When `hardware_uuid` and
  `asset_hardware_uuid` both exist and differ by then, the two are two machines: agents are told
  so, and can only discard the proposal. The reference stays with its customer meanwhile: sending
  it for another customer is refused (409).
- Agents who manage the catalog see the proposal on the customer's assets and accept or discard
  it. Once discarded, the add-on's next attempt with that reference creates its own asset (201),
  and later ones update it as usual. Once accepted, the add-on is linked to the asset that matched,
  with that reference (see below). Updating an asset by its id (`PUT`) never proposes a link.
- An asset the add-on is linked to matches none of its other references, as its own assets do not.
  Agents cannot accept a proposal on an asset retired meanwhile, nor a second proposal of the same
  add-on on an asset it is already linked to, nor one whose `hardware_uuid` and
  `asset_hardware_uuid` both exist and differ; they discard it instead.

### Linked add-ons

An asset has at most one source and can be linked to any number of other add-ons, each with its
own reference to it, such as a server one integration monitors and another reaches remotely. A
linked add-on changes nothing of the asset: it only supplies live details and links.

- From then on the add-on's reference reaches the linked asset. `POST /api/addon/assets` with it
  answers 200 with the asset, changing nothing, when it sends what the asset has: its kind, name,
  serial number and site, names and serial numbers compared ignoring case as when they matched,
  so that sending again what produced the proposal is safe. Any other change is refused (409), and
  so is one sent with `PUT /api/addon/assets/{id}`. A `hardware_uuid` is compared once normalised,
  and only when both the asset and the add-on have one: a hardware UUID other than the asset's is
  refused, while one left out (or stored as none, such as a placeholder), or sent for an asset
  that has none, is not compared and changes nothing, so that an add-on that never sends one, or
  whose system cannot read it, keeps working. It never brings back a retired asset: only its
  source does. Once the asset is retired, `POST` answers it as it is, retired (`retired_at` set),
  whatever the add-on sends, so that the add-on, which no longer finds it in the customer's asset
  list, learns it is retired and unlinks itself. An add-on whose own name or serial number for the
  asset differs (when the hardware UUID or the serial number matched) should leave the assets it is
  linked to out of its inventory, recognising them in a customer's asset list by its `reference`
  when it is not their `source_addon`.
- `POST /api/addon/assets/{id}/retire` is refused (409) to a linked add-on. When the asset leaves
  its system it unlinks itself with `POST /api/addon/assets/{id}/unlink` (204, also when it has
  already unlinked itself): the asset stays as it was, and the reference no longer reaches it. An
  add-on that never was linked to the asset, nor to one agents linked into it by hand, is refused
  (409), its source included, and so is an asset of an offboarded customer.
- After unlinking, the add-on's next attempt with that reference is treated as new: when the asset
  still matches, the core records a new link proposal for the agents.
- Agents who manage the catalog may also link by hand, for the pair no link proposal matched, such
  as a computer one system knows by hardware UUID and the other without one, under another serial
  number and name, which the add-on supplied as an asset of its own beside the one the customer
  had. They link the add-on's asset into another active asset of its customer that it is: the
  add-on is then linked to that asset with the reference it knew its own by, exactly as when a link
  proposal is accepted, and its own asset is retired and has no reference any more. In the
  customer's asset list the reference is then on the chosen asset, whose `source_addon` is not the
  add-on, and the retired asset is not listed; supplying the reference again reaches the chosen
  asset, never the retired one. The add-on needs to do nothing: its next round leaves the asset as
  it is, as any asset it is linked to, whatever name it has for it, and it unlinks itself when the
  asset leaves its system. Its old asset, by its id, is refused (409) by `PUT` and retired already.
  The other add-ons linked to the retired asset become linked to the chosen one, each with its own
  reference, and need to do nothing either; an add-on that knows both assets, by two references,
  keeps agents from linking them until it unlinks itself from the first. Agents cannot undo it.

### Names of the add-on's system

An add-on with `names:write`, such as a monitoring integration, sends its name list: the names of
its system that a customer can be known by there, such as its host groups, so that agents who
manage customers pick a customer's external references from them rather than typing them:

```json
{ "system": "Watchtower",
  "names": [{ "name": "Brightfield" },
            { "name": "Brightfield/Offices", "parent": "Brightfield" },
            { "name": "Harbor Lane" }] }
```

- `PUT /api/addon/names` sends the whole list, under `system`, the name of the add-on's system as
  external references name it; the core keeps the latest list (204), also while the add-on is
  switched off, so that agents still pick from it. Send it again whenever the names change.
- A name appears once in the list, compared ignoring case, and `parent`, when given, is the name
  it is nested in, another of the list's. Trimmed, a name is at most 255 characters and the
  system's name at most 100, neither blank nor with control characters; a list holds at most
  10000 names, in at most 21 MiB of JSON, which the largest list fits with its names written as
  UTF-8 rather than `\u` escapes (a larger body is refused with 413).
- A name twice, a `parent` the list does not name, a name nested in itself, however far up, or a
  name or system that does not fit the above refuses the whole list (409) with a sentence naming
  it, and the list before stays.
- A system's names come from one add-on: a `system` another add-on lists, compared ignoring case,
  is refused (409).
- In that system, agents add a customer's external reference by picking one of the names, spelled
  as the list spells it and the system; a name that is already an external reference of a
  customer cannot be picked for another, while the names nested in it, and the one it is nested
  in, still can. Agents cannot add a name the list does not have, by hand or by importing it.
- Replacing the list never changes the customers' external references: one whose name leaves the
  list, or one typed by hand before the add-on listed its names, stays, and add-ons still read it
  in `GET /api/addon/customers`.
- Sending the list under another `system` renames nothing: the references picked under the old
  name stay in the old system, which no add-on lists any more, so agents may type names there
  again, and the add-on does not find them under the new name. Agents pick the names again in
  the new system, and remove the old references once they no longer need them.
- An external reference covers the names nested in it too, unless one of them is an external
  reference of another customer, which then covers it and the names nested in it. The add-on's
  state, where those who manage add-ons see them, lists the names of its latest list that no
  external reference covers, so that agents give them a customer. A name an offboarded customer
  has is covered, and so are the names nested in it, even inside an active customer's name:
  import nothing of them for either customer. The add-on reads those names with
  `GET /api/addon/external-references/offboarded`, and finds who covers each of its names as the
  core does: its own external reference, else that of the nearest name it is nested in. The Rust
  SDK does this in its `coverage` module ([`rust/README.md`](rust/README.md)).

### Conflicts

An add-on with `conflicts:write` reports what of its system it does not import because no
external reference covers it or two do, such as a host in two groups that two customers have, or
leaves as it is because it no longer sees it, such as a customer's group it lost access to, each
with a sentence those who manage add-ons can act on:

```json
{ "conflicts": [
    { "sentence": { "en": "The host db-03 is in Brightfield and Harbor Lane, which two customers have: it is not imported.",
                    "it": "L'host db-03 è in Brightfield e Harbor Lane, che due clienti hanno: non è importato." } },
    { "sentence": "The host web-07 is in no group a customer has: it is not imported." } ] }
```

- `PUT /api/addon/conflicts` sends the whole list; the core keeps the latest one (204) and shows
  it in the add-on's state, in the order sent, also while the add-on is switched off. Send it
  again whenever the conflicts change, and an empty list once there are none.
- A `sentence` is written in every language of the agents' UI, as a rationale is
  (`GET /api/addon/whoami` lists them); a single string is taken as English. Those who manage
  add-ons read it in their language, else in English, else in the first language given.
- Trimmed, a sentence is at most 500 characters in each of at most 4 languages, without control
  characters; empty ones are dropped, and at least one is left. A list holds at most 1000
  conflicts, in at most 8 MiB of JSON, which the largest list fits written as UTF-8 rather than
  `\u` escapes (a larger body is refused with 413).
- A conflict that does not fit the above refuses the whole list (409) with a sentence naming it,
  and the list before stays.
- The Rust SDK writes the conflicts of things in names of different customers in English and
  Italian, within these limits (`conflicts::between_customers`, [`rust/README.md`](rust/README.md)),
  and keeps an add-on's own conflicts within them (`conflicts::shown`, `conflicts::capped`). Its
  catalog round adds those of the names the add-on no longer sees, keeping the whole list within
  them.

### Proposals

A proposal is about an inbox message (`message_id`) or a ticket (`ticket_number`), never both, and
carries a `content` and a `rationale`: one sentence per language of the agents' UI, so that each
agent reads it in the language they chose. `GET /api/addon/whoami` lists those languages; a single
string is accepted too and taken as English, which is also what agents see when their language is
missing.

```json
{ "message_id": "…", "content": { "kind": "triage", "action": "open_ticket", "customer_id": "…" },
  "rationale": { "en": "The sender writes from Brightfield's domain.",
                 "it": "Il mittente scrive dal dominio di Brightfield." } }
```

A draft reply (`kind: reply`) is for the requester, so it is written in the requester's language,
not in the agents'.

| `kind` | On | Content |
|---|---|---|
| `triage` | message | `action`: `open_ticket` with `customer_id`, `attach` with `ticket_number`, or `discard` |
| `priority` | ticket | `priority`: `low`, `normal`, `high` or `urgent` |
| `assets` | ticket | `asset_ids`: active assets of the ticket's customer |
| `services` | ticket | `service_ids`: active services the ticket's customer uses |
| `reply` | ticket | `body`: a draft reply; an accepted draft becomes the agent's saved draft on the ticket, it is never sent by itself |
| `topic` | ticket without a topic | `topic_id`: one of the topics `GET /api/addon/topics` lists, at any level of the list; accepted, it becomes the ticket's topic as an agent giving it does |

A new proposal replaces the open one of the same kind on the same message or ticket. The core
refuses (409) a proposal that does not apply any more: a message already out of the inbox, a closed
ticket, an asset of another customer, a retired topic, a topic for a ticket that has one; a topic
that does not exist is not found (404). Nothing takes effect until an agent accepts it, and a
proposal that stopped applying since it was made, such as a topic retired or a ticket closed
meanwhile, cannot be accepted: the agent discards it. A topic proposal is closed by itself when an
agent gives the ticket a topic by hand.

A ticket read with `GET /api/addon/tickets/{number}` or by its ticket reference carries its open
`proposals`. The `content` of one is null when this version of the core does not know it: a stored
proposal of another kind, or of a known kind with a content it cannot read. Agents can only discard
it. Proposing something the core does not know is refused (422).

### Tickets

An add-on with `tickets:write`, such as a monitoring integration, opens tickets by itself
([ADR 0010](../docs/adr/0010-monitoring-add-ons-open-tickets-by-explicit-rules.md)). A ticket is for
an active customer and has no requester, so the agents' replies on it go to the customer's key
requesters:

```json
{ "customer_id": "…", "title": "SRV-01: disk almost full",
  "description": "Disk /var is 97% full since 03:10.", "priority": "high",
  "asset_ids": ["…"], "service_ids": ["…"], "reference": "4711" }
```

`description` is optional and becomes the ticket's first internal note, by the add-on: agents read
it, the customer never does. `priority` is `low`, `normal` (when omitted), `high` or `urgent`.
`asset_ids` are active assets of the customer, `service_ids` active services it uses, both
optional. The core answers 201 with the ticket's `number`, or refuses the whole ticket (409) with a
sentence naming what does not fit: an offboarded customer, an asset of another customer, a retired
asset or service, a service the customer does not use. A customer, asset or service that does not
exist is not found (404), as when an agent links it.

`reference` is optional: the add-on's ticket reference, its own name for the ticket, such as the
id of the problem of its system the ticket is about. It names that ticket for good, so the add-on
can retry, or catch up after being down, without opening a second ticket: opening again with a
ticket reference it gave before opens nothing and answers 200 (not 201) with the `number` of the
ticket opened then, in any state, closed included, and changes nothing on it, whatever else the
request says. An open that comes while another with the same ticket reference is still under way
waits for it and is answered the same way, one 201 and one 200, even when the rest of what it sends
would be refused on its own. A ticket reference is at most 255 characters once trimmed, neither
blank nor with control characters, and is compared exactly (case counts); one that does not fit
is refused (409) with a sentence. Ticket references are each add-on's own: another add-on can give
the same one to a ticket of its own. Without one, every call opens a new ticket.

The add-on finds its tickets by ticket reference.
`GET /api/addon/tickets/by-reference?reference=…` answers the ticket it opened with that ticket
reference, in any state, as `GET /api/addon/tickets/{number}` does; one it never gave, another
add-on's included, is not found (404). `GET /api/addon/tickets/opened` lists every ticket it opened
that is not closed, with or without a ticket reference, most recent first and without the limit of
the other ticket lists. Both need `tickets:read`. The add-on's own reads of a ticket it opened with
a ticket reference, those ticket lists included, and the `ticket.state_changed` events it receives
about it carry it as `reference`; other add-ons and agents never read it.

`POST /api/addon/tickets/{number}/notes` with `{"body": "…"}` adds an internal note to any ticket,
closed ones too. Agents see the add-on as the author of the ticket and of its notes; a ticket read
with `tickets:read` names the add-on that opened it in `opened_by_addon`, and the display name it
gave in `opened_by_addon_display_name`, null when it gave none (see [Display name](#display-name)).
Notes are still never given to add-ons, theirs included.

`POST /api/addon/tickets/{number}/resolve` resolves a ticket the add-on opened, open or waiting
(204), such as when the problem it was opened for recovers; `ticket.state_changed` then names the
add-on in `changed_by`. Resolving a ticket already resolved changes nothing and sends no event
(204 again). A ticket an agent opened, one a message opened and one another add-on opened are
refused (409), and so is a closed one; a ticket that does not exist is not found (404). As for an
agent's resolution, a message that joins the ticket reopens it.

An agent resolves a ticket only with its solution written, a reply or an internal note, and closes
only a resolved one; nothing of this is asked of an add-on, which resolves without a text. Add a note
when the ticket should say why. Once your add-on has resolved a ticket, an agent can close it.

The core does not refuse a ticket an agent has worked on: whether to resolve it then is the
add-on's rule ([ADR 0010](../docs/adr/0010-monitoring-add-ons-open-tickets-by-explicit-rules.md):
by default, only when no agent has). So that it can tell, a ticket read with `tickets:read` says
`worked_on_by_agent`: `true` once an agent has been its assignee, written a reply (sent or still
in the outbox), a note or an announcement on it, or changed it by hand: its state (even to the
one it had, as when attaching an inbox message to it), priority, topic, assets or services or customer,
or a child attached to or detached from it, or it to or from a parent. It stays `true`, also once
the agent is unassigned or the ticket resolved again. Notes of add-ons, the opener's description included, and messages received
do not count, and the notes themselves are still not given. Read the ticket just before resolving
it: an agent may pick it up in between, so an add-on that needs both calls holds both scopes,
`tickets:read` and `tickets:write`.

An add-on never replies, assigns, or changes anything else on a ticket: its token opens none of
the agents' calls.
