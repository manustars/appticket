# Deploying the help desk

The help desk ships as four container images, a Helm chart and an archive for Compose:

| | |
|---|---|
| `ghcr.io/manustars/hd-core` | The core: API, the agents' UI (served by the core itself), mail reading and sending, add-on events. Runs `hd serve`; any other `hd` command runs the same way. |
| `ghcr.io/manustars/hd-assistant` | The Assistant add-on (optional). |
| `ghcr.io/manustars/hd-zabbix` | The Zabbix add-on (optional). |
| `ghcr.io/manustars/hd-meshcentral` | The MeshCentral add-on (optional). |
| `oci://ghcr.io/manustars/charts/hd` | The Helm chart `hd` (its source is `deploy/chart`): the core and the add-ons, the database in one of three modes (a PostgreSQL the chart runs itself, a PostgreSQL cluster through CloudNativePG, or one of your own), backups, an optional test mail server for staging. |
| `hd-compose-1.2.3.tar.gz` | The Compose install for a single host (its source is `deploy/compose`), attached to the GitHub release of each version with its SHA-256 checksum (`hd-compose-1.2.3.tar.gz.sha256`): it unpacks into `hd-compose-1.2.3/`, whose `compose.yaml` runs the images of that version. |

The images are published by `.github/workflows/release.yml` when a version tag (`v1.2.3`) is
pushed: tagged with the version and, for a final version, `latest`. They are built from
`deploy/Dockerfile` (`--target core`, `--target assistant`, `--target zabbix`,
`--target meshcentral`), each for amd64 and arm64 under the same tag (those of 0.6.0 and earlier
for amd64 only), run as the non-root user 10001 and stop cleanly on SIGTERM. The same workflow then publishes the chart with the tag's version
(`1.2.3`, or `1.2.3-rc.1` for a pre-release), and last creates the tag's GitHub release, a
pre-release for a pre-release version, with the Compose archive attached. It publishes nothing
when the tag disagrees with the version in `deploy/chart/Chart.yaml`, or when the archive cannot
be built.

## Quick start

From nothing to a help desk that agents use, in this order; each step's section has its commands:

1. Install it, [on Kubernetes](kubernetes.md#quick-start) or
   [with Compose](compose.md#quick-start), each guide's quick start up to the first agent
   ([Where to install](#where-to-install)).
2. Serve it over HTTPS [behind a reverse proxy](#behind-a-reverse-proxy) that accepts imports
   of 10 MiB, and make the core trust that proxy ([Trusted proxies](#trusted-proxies)).
3. Add the help desk's own organization ([First steps](#first-steps)), then the other agents and
   their roles ([Agents and roles](#agents-and-roles)).
4. If agents are to sign in through the organization's identity provider, set it up and check it
   ([Signing in through an identity provider](#signing-in-through-an-identity-provider)).
5. [Import](importing.md) the customers, their sites, requesters and assets, if they are in CSV
   files.
6. Add the add-ons the help desk uses: [the Assistant](#the-assistant),
   [the Zabbix add-on](#the-zabbix-add-on), [the MeshCentral add-on](#the-meshcentral-add-on).

Later, in each install's guide: [Backups](kubernetes.md#backups) and
[Upgrades](kubernetes.md#upgrades) on Kubernetes, [Backups](compose.md#backups),
[Upgrades](compose.md#upgrades) and [Restore](compose.md#restore) with Compose.

## Where to install

- **On Kubernetes**, with the Helm chart: [Installing on Kubernetes](kubernetes.md) gives the
  prerequisites, the three database modes and how to choose one, the Secrets, the install itself,
  backups, upgrades, and moving from one database mode to another.
- **On a single host**, with Docker Compose or Podman: [Installing with Compose](compose.md) gives
  the install from the release's archive, with its own PostgreSQL or an existing one, HTTPS,
  backups, upgrades, a restore, and moving to Kubernetes.
- **On a PostgreSQL database of your own**, whatever the install:
  [Running on a PostgreSQL database of your own](external-database.md) says what the DBA creates,
  how the core connects and protects the connection, and how secrets are read from files.

The sections below are the same wherever the help desk runs. Their commands are shown for the
Kubernetes install, with the release `hd` in the namespace `helpdesk`, where `hd` runs inside the
core's pod (`kubectl -n helpdesk exec deploy/hd-core -- hd …`), and their settings as values of
the chart beside the environment variables they set. How they read with Compose is in
[First steps](compose.md#first-steps) of the Compose guide.

On Kubernetes, the namespace comes first: [The namespace](kubernetes.md#the-namespace).

## Behind a reverse proxy

The core serves the agents' UI, the requesters' [portal](#the-requesters-portal) and the API over
plain HTTP. HTTPS is the job of a reverse proxy
in front of it: the ingress controller on Kubernetes ([HTTPS](kubernetes.md#https)), the proxy
the host has with Compose, or Caddy of the Compose install
([deploy/compose/reverse-proxy.md](../deploy/compose/reverse-proxy.md)). Whatever the proxy:

- It serves HTTPS at the address of `HD_PUBLIC_URL`, the `https://` address agents open, with no
  path, which the identity provider sends agents back to and requesters' sign-in links lead to.
  It passes every request on, the UI, `/portal/` and `/api/` alike. The session cookies are
  marked `Secure`, so browsers keep them only over HTTPS (Chrome and Firefox also for
  `http://localhost`, which Safari may not).
- It adds the browser's address on the right of `X-Forwarded-For`. That is the only header the
  core reads from a proxy: it reads neither `X-Forwarded-Proto`, `X-Forwarded-Host` nor
  `Forwarded`, and uses no WebSocket.
- It passes on the browser's `Sec-Fetch-Site` and `Origin` as they are, as proxies do unless told
  otherwise: the core [checks them](#requests-from-other-sites). It may name the core in `Host`,
  as nginx does by default, once `HD_PUBLIC_URL` is set.
- It accepts requests of up to 10 MiB, the size of an [import](importing.md). nginx and
  ingress-nginx accept 1 MiB unless told otherwise (`client_max_body_size`, the annotation
  `nginx.ingress.kubernetes.io/proxy-body-size`).

### Headers for the browser

Every answer of the core, errors and redirects included, tells the browser what it may do with it.
The proxy passes these headers on as they are, and adds only the last one of the table:

| Header | What it does |
|---|---|
| `X-Content-Type-Options: nosniff` | The browser takes each file for what the core says it is and does not guess. |
| `Referrer-Policy: same-origin` | A site opened from the help desk, by a link or in the window of a remote session, is not told the address it was opened from. The help desk's own requests to itself keep it. |
| `Content-Security-Policy`, on the pages | The agents' UI and the portal load scripts, styles, fonts and images from the installation alone and connect to it alone; nothing else loads, a script written inside a page does not run, and no form is sent anywhere by the browser itself. `frame-ancestors` in it names the sites that may show the page in a frame: none, unless [set otherwise](#showing-the-help-desk-inside-another-site). |
| `Content-Security-Policy`, on everything else | In an answer of the API or a file opened by itself nothing runs and nothing loads, and no site shows it in a frame. |
| `X-Frame-Options: DENY` | The same as `frame-ancestors 'none'`, for what does not know that. It cannot name a site, so the pages do not carry it once one is allowed. |
| `Strict-Transport-Security` | **Not sent by the core**, which speaks plain HTTP and cannot know whether the whole host name is on HTTPS for good. It belongs to whatever ends TLS in front of the core: set it there, once HTTPS works. |

A proxy that adds something to the help desk's pages, such as a script or a banner from another
address, finds it stopped by the policy.

### Requests from other sites

A request that comes with a session, an agent's or a requester's, and changes something is taken
only when it starts from the help desk's own pages. The core checks it on every route, signing out
included, before it reads or changes anything, beside the browser's own rule for the session
cookies (`SameSite=Lax`):

| What the browser sends | The core |
|---|---|
| `Sec-Fetch-Site: same-origin`, or `none` (the person's own doing, which no page started) | takes the request |
| any other `Sec-Fetch-Site`: `cross-site`, and `same-site`, another host of the same domain | refuses it |
| no `Sec-Fetch-Site`, and an `Origin` that is the origin of `HD_PUBLIC_URL` | takes it |
| no `Sec-Fetch-Site`, and any other `Origin`, `null` included | refuses it |
| neither, as command-line clients do | takes it |

What it refuses is answered 403 with the `code` `not_from_own_pages`, and the log has a warning with
the two headers. The UI and the portal say so where the person asked for the change, but for the
language a requester chooses, which the portal then speaks in that browser without keeping it for
the next. Reads, among them the returns from an identity
provider and opening a sign-in link, are not checked, nor are add-ons, which come with a token and
no session.

**Set `HD_PUBLIC_URL` to the address the help desk is opened at**, scheme and port included, such
as `https://helpdesk.example.com`: in Compose it is a line of `.env`; in the chart it is
`core.publicUrl`, or `https://` and `ingress.host` when that is empty and the Ingress is on.
Only its scheme, host and port count here. Current browsers send `Sec-Fetch-Site` over HTTPS and
to `localhost`, and work whatever the setting says, also at a second address or through a
port-forward. Older ones (Safari before 16.4) send `Origin` alone, and with those the help desk
can be read but not changed at an address other than that of `HD_PUBLIC_URL`. Without the setting,
or when it is not an `https://` or `http://` address, which the core says in the log at start, the
core compares `Origin` with the `Host` of the request: then the proxy must pass on the browser's
`Host`.

Over plain HTTP, but for `localhost`, browsers send no `Sec-Fetch-Site`; they do not keep the
session cookies there either, so nobody is signed in and there is nothing to check.

### Showing the help desk inside another site

No other site shows the help desk in a frame. For one that is to, such as an intranet, name it in
`HD_FRAME_ANCESTORS`, or in the chart:

```yaml
core:
  frameAncestors:
    - https://intranet.example.com
```

`HD_FRAME_ANCESTORS` separates several with commas. Each is an origin: `https://` or `http://`, the
host name and, if it is not the usual one, the port, with no path and no `*`. The core does not
start with anything else, and says which entry is wrong. When a frame is inside another frame, every
site around the help desk must be named. The setting holds for the agents' UI and the portal alike.

What works in the frame depends on where the site is, because the browser keeps the help desk's
session cookies (`SameSite=Lax`) from the pages of other sites:

- **On the same site as the help desk**, that is with the same scheme and the same registered
  domain, such as `https://intranet.example.com` around `https://helpdesk.example.com`, agents sign
  in with their password inside the frame and work there, and whoever is already signed in, in a
  tab of the same browser, is signed in in the frame too. Signing in through the identity provider
  does not start inside a frame: the core refuses it, and the frame shows the browser's own sign of
  a page it may not show, without a reason. Sign in in a tab of the same browser, then reload the
  page around the frame.
- **On any other site**, the frame shows the sign-in page and nobody can sign in there, nor is
  whoever is signed in elsewhere: link to the help desk instead.

### Trusted proxies

A failed sign-in counts under the address of the connection it comes on, which behind a proxy is
the proxy's: with no proxy trusted, a handful of failures by anyone (nine with the defaults)
refuse every agent for a while ([Failed sign-ins](kubernetes.md#failed-sign-ins)). Every request
for a link to the requesters' [portal](#the-requesters-portal) counts the same way, under the
address of its connection, though apart from agents' failed sign-ins: with no proxy trusted,
every requester counts under the proxy's address, so ordinary use of the portal (nine requests
for links within 15 minutes from all requesters together, with the defaults) holds back every
requester's link for a while, without a word on the portal's page. Agents' sign-ins are not
affected by it. The chart trusts no proxy unless `core.signIn.trustedProxies` is set, so a chart
install whose requesters use the portal must set it
([Failed sign-ins](kubernetes.md#failed-sign-ins)); Compose trusts its own network by default.
`HD_TRUSTED_PROXIES` lists the proxies whose `X-Forwarded-For` the core believes, as addresses or
networks separated by commas (`192.0.2.10, 198.51.100.0/24`); empty, it believes none.

The core reads the header from the right and takes the first address that is not a trusted
proxy; what the browser itself wrote on the left is never believed. With a load balancer in front
of the proxy that adds to `X-Forwarded-For` too, list its addresses as well, and make sure the
proxy passes on what the load balancer added. List only proxies that you run: anything that
connects from a listed address can write `X-Forwarded-For`, and so get round the limit per
address. The limit per account still holds.

## First steps

The `hd` command runs inside the core's pod, with the pod's database settings:

```sh
# The help desk's own organization, with its mail domain.
kubectl -n helpdesk exec deploy/hd-core -- hd customer add "Northgate Studio" --help-desk --domain example.com

# The first agent, who gets the Administrator role; a password is generated and printed once.
kubectl -n helpdesk exec deploy/hd-core -- hd agent add agent@example.com --name "Ada Agent"
```

After [The first sign-in](kubernetes.md#the-first-sign-in) the first agent is there already.
To choose the password yourself instead, pass it through the environment of the command:
`kubectl -n helpdesk exec deploy/hd-core -- env HD_AGENT_PASSWORD='…' hd agent add …` (at least 12
characters), or name a file holding it with `HD_AGENT_PASSWORD_FILE` or `--password-file`.
Customers, their domains, assets and services can then be managed in the UI, and so can agents and
roles, under Administration.

A new help desk starts with a list of [asset kinds](../GLOSSARY.md#what-tickets-refer-to):
Desktop, Laptop (which moves with its holder), Network device, Printer and Server, which agents
rename, change and add to under Administration, Asset kinds. The kinds an add-on's configuration names, `assets.default_kind` and those of its
rules, are names on that list; an asset of a kind not on it is refused. A help desk whose database
was already there keeps its list as it is: add there the kinds its add-ons name.

It starts with a list of [topics](../GLOSSARY.md#work) too, named in English and Italian:
Account (Unlock, Password reset, New account), Software (Installation, Problem), Hardware
(Failure), Network (Connection), Mail and Printing, which agents who manage topics
(`topics.manage`) add to, rename, move, hide from requesters, retire and bring back under
Administration, Topics. A help desk whose database was already there gets no topics from the
upgrade, and only the Administrator manages them until a role is given the permission.

No help desk starts with an [SLA](../GLOSSARY.md#slas-and-statistics), a new one or one whose
database was already there: the upgrade that brings SLAs makes none, so nothing changes until
the first is made, which becomes the default. The installation's country is Italy, whose national
holidays an SLA can count as closed days, and its time zone `Europe/Rome`, by whose clock the
hours of every SLA's coverage are read; the share of deadlines to respect is 90% and a ticket
is at risk with less than 25% of a deadline's time left. The core carries its own time-zone
database, so the host's time zone and its `TZ` change nothing. Agents who manage SLAs
(`slas.manage`) and have access to all customers make, rename and edit SLAs, choose the default,
retire SLAs and change these four values in the UI, under Administration, SLA, which every agent with
access to all customers reads. While there is no SLA the page proposes the first with example values,
Monday to Friday from 08:30 to 18:00, and saves nothing until the agent does. While an SLA is
edited, a card beside the form shows how the deadlines it gave in the last 90 days would have gone
with the values typed. Every agent reads the
SLAs and the four values through the API (`/api/slas` and `/api/sla-settings`). An edit of an SLA
holds for the tickets opened from then on and, apart from a change of priority and a move, for none
of those opened before; one of the default holds at once for the inbox time limit too. Changing one
of the four values counts no due instant again, while a new threshold for at risk holds at once for
the tickets already open. Only the Administrator manages SLAs until a role is given the permission.

Messages that wait in the inbox can have a time limit of their own, the [inbox time
limit](../GLOSSARY.md#work), which is not set until the help desk sets it. Agents who manage SLAs
and have access to all customers set it in the UI, under Administration, Mail and signing in, in
minutes or hours, 720 hours at most (`/api/inbox-time-limit` in the API). It counts from when a
message arrived, in the hours of the default SLA, and by the clock while no SLA exists; each message
in the inbox then shows how much is left or by how much it is past, the inbox's count in the bar and
on the bench says when one is near or past it, and nothing else happens to it.
A limit cannot be set while the default SLA has no hours on any day, and one set before is not
counted. From the upgrade that brings it, the core also keeps when each message was sorted, whether
it opened a ticket, was attached to one or was discarded, and by when it should have been sorted,
which is what the statistics count: a limit set or changed later says nothing of the messages sorted
before. Of those that still wait, the statistics count the ones past the limit there is now, as not
sorted in time: a limit set or changed, or another default SLA, changes at once which they are. For
messages sorted before the upgrade, it fills in when and how only where the database tells: for those
discarded, and for those sorted by accepting a proposal, not for one a ticket was opened from, or
attached to one, by hand.

Every customer starts on the default SLA, those already there at the upgrade too, whichever SLA
that is at the time. Agents who manage customers (`customers.manage`) choose another one, or none,
on the customer's page, in the tab SLA, where they also give the customer a share of deadlines to
respect and a threshold for at risk of its own in place of the installation's.

A ticket takes its customer's SLA, as it reads then, when it is opened by e-mail, in the portal or by
an agent, and with it its deadlines, counted from its opening: when its solution is due and, for one
from mail or from the portal, when its first response is, which ends with the first reply an agent
writes, the one that resolves the ticket included. The solution's stops while the ticket waits, and is
due again after what was left once the ticket is open; reopening a resolved ticket has it run on,
without the time spent resolved. A solution written as a note, with nobody to reply to or no mail to
reply by, ends a first response still owed, as missed if it was past, else as neither met nor missed;
and so does closing, which only a resolved ticket can be.
When a ticket's priority changes, its times start again from the change, with those its SLA gives the
new priority as the SLA reads then; when it moves to another customer they start again under that
customer's SLA, or it has none from then on. The first response's starts again only while no agent
has replied, and not on a ticket resolved with a note. The solution's is stopped while the ticket
waits, and on a resolved ticket it starts, whole, only once the ticket is reopened or put in
Waiting: until then the ticket stays judged as it was resolved. A closed ticket that moves with its
requester takes the SLA and starts no time. A deadline missed before stays on the ticket beside the
new one.
Agents see a ticket's nearest deadline on the bench: on its row, by when, how much is left once it is
at risk, or by how much it was missed; and on the open ticket in a sentence, with the SLA's name and
the time it gives the ticket's priority, or that the solution time is stopped and why. How late a
deadline is reads by the clock on the bench, and in the hours of the SLA in the statistics.
From the first SLA on, a box above the queue counts the tickets at risk, or with a deadline missed and
not ended yet, among those of the customers the agent has access to, and narrows the queue to them;
in the API, `at_risk=true` narrows the ticket list likewise and `GET /api/tickets/at-risk-count` counts
them.
The API gives agents a ticket's SLA and every deadline, on the ticket and in the ticket list, with
where each stands, how much of its time is left and which is the nearest; it gives requesters and
add-ons neither the SLA nor the deadlines.
The tickets add-ons open have no SLA, and neither have those opened before their customer had one,
those there at the upgrade included: giving the customer one changes nothing on them, until they move to another customer. If
the SLA gives a time that cannot be counted under the country and the time zone the installation has
since, or the core does not know one of the two, which a time that counts at all hours needs as
well, the ticket is opened, changes priority, moves or, after either, is reopened without that
deadline and the core's log says so with a warning for each, which names the ticket by its number
and the deadline: set the two again, or edit the SLA. The ticket does not get that deadline
afterwards, unless its priority changes or it moves once more. A ticket that starts to wait, or is
open again, meanwhile changes state all the same. A solution deadline that does not start again, in
the hours of a coverage, then stays as it was, with a warning in the log too, and a wait that did
not stop it is not given back afterwards; one at all hours stops and runs on by the clock. While the
time left cannot be counted either, a deadline already running in the hours of a coverage reads as
running until its due instant, never as at risk.

A ticket is put in Waiting only with a [waiting reason](../GLOSSARY.md#work): for the customer, for a
supplier or another third party, or for an intervention agreed for a date, which must not be past by
the help desk's time zone. The bench asks for it when an agent chooses Waiting; a reply that leaves
the ticket waiting means waiting for the customer and asks nothing. The upgrade that brings the
reasons makes every ticket then waiting wait for the customer. A script of yours that puts tickets in
Waiting through the API (`PUT /api/tickets/{number}/state`) has to give a `waiting_reason` from then
on, or it is refused. Add-ons are not concerned: they never put a ticket in Waiting.
The bench shows what a waiting ticket waits for, on its row and beside its state, where the reason and
the date can be changed. A script that changes only the reason or the date sends `"only_if_waiting":
true` too, as the bench does: if the ticket waits no longer, because a message reopened it meanwhile
for instance, it is left as it is and the answer is a 409 with the `code` `ticket_not_waiting`.
Without it the ticket is put back in Waiting. Requesters read the reason and the date in the portal,
where the state of their waiting ticket says them, never the ticket's deadlines.

A ticket is resolved only with its [solution](../GLOSSARY.md#work) written, and closed only once
resolved. On the bench, choosing Resolved opens the composer for it: a reply to the requester or,
without anybody to reply to or where the help desk sends no mail, an internal note. The upgrade that
brings the rule changes no ticket there is: those closed or resolved before stay so. What changes with
it:

- A script of yours that resolves tickets through the API sends the solution with the change. For a
  ticket with a requester, `POST /api/tickets/{number}/replies` with `{"body": "…", "then":
  "resolved"}`; for one without, `POST /api/tickets/{number}/notes` with `{"body": "…", "resolve":
  true}`. `PUT /api/tickets/{number}/state` with `resolved` is refused with a 409 and the `code`
  `solution_missing`, as is an empty text; on a ticket already resolved it still changes nothing.
- A script that closes tickets resolves them first: closing an open or a waiting ticket is a 409 with
  the `code` `ticket_not_resolved`.
- Where the help desk sends mail, resolving a ticket with a requester sends a reply, so it takes the
  permission to reply to requesters (`tickets.reply`) beside the one to work tickets (`tickets.work`).
  Give the first to the roles that resolve tickets and lack it.
- Without `HD_MAIL_FROM` the help desk sends no mail, and every ticket is resolved with an internal
  note, as one without a requester: the same call, and no permission to reply. The bench says that the
  requester will not receive the solution. A reply is refused with a 409 and the `code`
  `mail_not_configured`. `can_send_mail` in `GET /api/tickets/{number}` says whether the help desk sends
  mail.
- `POST /api/tickets/{number}/resolve-children` sends its `body` to the children's requesters, and is
  refused in the same way while the help desk sends no mail. Then `"as_note": true` leaves it as an
  internal note on each child, and writes to nobody; while the help desk sends mail that is a 409 with
  the `code` `mail_configured`. So a script never takes the one for the other.
- With `HD_MAIL_FROM` and without `HD_SMTP_URL` the help desk counts as sending mail: replies are
  written as ever, resolve tickets, and wait in the outbox until it is set. Set both or neither.
- Once mail is set up the tickets resolved before stay so, their notes are never sent, and a ticket with
  a requester is resolved with a reply.
- Add-ons are not concerned: they go on resolving the tickets they opened without a text, and an agent
  can then close those.

A ticket waiting for an intervention agreed for a date stays waiting on that day and after it, with its
solution time stopped, until an agent changes it or its requester writes. The bench says on its row and
on the ticket that the date is today and, from the day after it, that it has passed; the tickets whose
date has passed come first in the Waiting group, the earliest date first. Which day it is goes by the
help desk's time zone: while the core does not know it, no date is said to have come and those tickets
are listed by how long they have waited. Set it again in Administration, SLA. A script reads the same in
`agreed_date_reached` (`today`, `passed` or null), on the ticket and in the ticket list.

The core keeps the [history](../GLOSSARY.md#work) of every ticket: each change of its state, of what
it waits for, of its priority, of its customer and of its assignee, with when it was made and who or
what made it. Agents read the changes of state, of priority, of customer and of assignee in the
ticket's conversation, and all of it through the API (`/api/tickets/{number}/history`); nobody changes or deletes it. The
upgrade that brings it fills it with the changes of state the help desk recorded since it ran
release 0.5.0.
Earlier changes of state, and every change of priority or of assignee and every move to another
customer made before the upgrade, were never recorded: they stay unknown, and the history of a ticket without
recorded changes is empty until it changes again. A ticket that loses its assignee as the agent is
deactivated, or loses the ticket's customer, or as the ticket moves, says so with who made that change;
after `hd agent deactivate` it names nobody. So the history says which agent had each ticket and when,
to every agent who can read the ticket, whether or not [figures per agent](#agents-and-roles) are on.
When tickets are opened and written on, and
the instants of their history, are read from the clock of the machine the core runs on, no longer
from the database's: keep it set by the network, as Kubernetes nodes and most systems do, on every
machine that runs the core, and on the database's, which still gives when a ticket was last changed.
What was written on a ticket while a clock was ahead keeps its instant, as nothing on a ticket goes
back: what follows on that ticket comes just after it, and so does the turn it is, until the real
time has caught up.

### Agents and roles

Every agent has one role ([ADR 0007](adr/0007-roles-and-permissions.md)). The first agent gets
the built-in Administrator role, which allows everything; later agents get the default role
(`Agent`, which works tickets and sorts the inbox) unless `--role` names another. Roles and
agents are managed in the UI by agents whose role allows it, or with the `hd` command:

```sh
hd role permissions                      # the permissions a role can hold
hd role list
hd role add "Front desk" --permission inbox.triage --permission tickets.work
hd role default "Front desk"             # the role new agents get
hd agent add bo@example.com --name "Bo" --role "Front desk"
hd agent set-role bo@example.com Administrator
hd agent set-password bo@example.com     # generated and printed, or from HD_AGENT_PASSWORD(_FILE)
hd agent deactivate bo@example.com       # cannot sign in; their open tickets are unassigned
hd agent reactivate bo@example.com
```

The core always keeps one active agent with the Administrator role. If nobody who can still sign
in has it, `hd agent set-role <e-mail> Administrator` gives it back; the command line is not
limited by roles. Upgrading from a version without roles makes every existing agent an
Administrator.

A second ready-made role, `Supervisor`, holds what the `Agent` role starts with and the permission
to see the figures of other agents (`agents.view_figures`) on the customers of one's customer
access. New help desks start with it, and the upgrade that brings it makes it too, unless a role of
that name, in whatever case, exists already, which stays as it is. The upgrade gives the role to no
agent and the permission to no role there before: besides `Supervisor` only the Administrator has
it, until another role is given it. The help desk changes, renames or removes `Supervisor` as any
other role, and no later start makes it again. While figures per agent are off the permission shows
nothing more to whoever has it.

Figures per agent, the statistics that single out an agent, are off after installing and after
upgrading ([ADR 0021](adr/0021-figures-per-agent-are-off-until-the-help-desk-turns-them-on.md)). An
agent who manages roles and has access to all customers turns them on, and off again, in the UI
under Administration, Roles. They let the work of single people be followed, and laws on monitoring
workers may apply: in Italy, article 4 of
[law 300/1970](https://www.normattiva.it/uri-res/N2Ls?urn:nir:stato:legge:1970-05-20;300~art4) can
ask for an agreement with the workers' representatives or an authorization of the labour
inspectorate, and for workers to be informed. The UI says so before turning them on, and the
product cannot check it: the help desk answers for its own obligations, to look into with its own
labour consultant first. The help desk records who turned them on or off and when each time, which
nobody changes or deletes and only those who can turn them on read; every agent can read
(`GET /api/figures-per-agent`) whether they are on and since when. While they are on, every tab of
the statistics says so and since when to every agent; the Team tab shows each agent the tickets
assigned to them, and the whole page can be filtered on them. With the permission the same goes for
every agent, on the customers of one's customer access. The table of the Team tab counts tickets
and tells no time, in the order of the agents' names, never ranked. The page filtered on an agent
counts the tickets assigned to them, on every tab, and tells no times and no deadlines, neither on paper
nor in its CSV file, to anyone. No CSV file of the tickets has a ticket's assignee beside its times and
deadlines. Made without the filter on an agent, it has the times and no column for the assignee, whoever
makes it and whether figures per agent are on or off. Filtered on an agent, it has no times, and a last
column, `assignee`, only for who has the permission. Each ticket still shows its assignee, its times
and its deadlines to every agent who can read it. Who has the permission can still match the file filtered
on an agent with the one that has the times, by the number of each ticket: weigh it before giving the
permission.

That file has a row for each ticket opened in the period, for the filters of the page, with what became
of the ticket since:

- Its columns and its fixed words are those of the API in every language; its decimals and its topics
  are in the agent's. Times are in hours, counted as the page is set to count them; those an SLA gave
  are in the hours of that SLA, also in a file whose name ends in `_clock-hours`.
- Of several deadlines of a kind, as after a change of priority, it tells the last one, and one that
  ended as neither met nor missed only where there is no other. The SLA tab counts them all, so a count
  made on the file can find fewer missed. Of a deadline from before the ticket moved to another customer
  it says only what the ticket does: when it was due and whether it was met or missed, not the time the
  other customer's SLA gave.
- A ticket opened before the help desk kept changes of state has no times, and says whether it was
  reopened, or its priority changed, only where that is known. The replies of a resolved ticket are
  those until its solution.
- Of the page filtered on an agent it has the same columns, and the assignee's for who has the
  permission. Those of times and deadlines, `first_response_at` and `solution_at` are empty, and its name
  ends in `_without-times-and-deadlines`.
- An apostrophe stands before each `=`, `+`, `-` or `@` that would start a cell in a title or a name,
  so that a spreadsheet reads a text and not a formula.

The core makes each file in memory: at most 32 MB, over a hundred thousand tickets with titles of usual
length, beyond which it asks for a shorter period or a filter; and at most two at a time, counting those
still being downloaded. Another export waits up to 30 seconds for its turn and is then asked to try again
in a minute. So that none keeps the others waiting, a file that takes over three minutes to make, also
because the database no longer answers, is given up, and a download that takes nothing for 30 seconds, or
lasts over five minutes, is broken off.

What the card beside the form of an SLA shows is counted two at a time too: another waits up to 10
seconds for its turn, and one that takes over 20 seconds is given up. The SLA can be saved all the same.

The PDF of the statistics is made by the browser, from its print dialog: every tab for the period and the
filters of the page, with what the agent who makes it sees there, the figures per agent included, and with
nothing kept by the core. Of a long list it has the first ten rows, as the page does, with how many there
are; the tickets opened in the period are all in the CSV file. It holds the names of requesters and the
titles of tickets too, so it is worth a look before it is handed to someone outside the help desk. The
browser's own print command prints only the tab on the page, and says so.

What is meant for a customer is the report for the customer, which the page offers while it is filtered on
one, as a PDF and as a CSV file. It has that customer's volumes, times, shares and missed deadlines, with
its SLA in words; on paper its long lists have their first ten rows too. It leaves out the Team tab, every
agent's name, the inbox, the tickets at risk, the names of requesters and the names of the SLAs, whatever is
turned on. It is not made while the page is filtered on an agent. The titles of the customer's tickets are
in it as agents wrote them, except those of parent tickets, so a title is no place for what the customer
should not read. With its headers and footers on, the browser's print dialog also adds the address of the
page, which is the help desk's: switch them off there.
The CSV file has the columns of the one above, and is named after the customer, as in
`tickets_2026-03-01_2026-03-31_for-Brightfield.csv`. It does not tell when a deadline is due that is still
to come, or that was set by the SLA of a customer the ticket was moved from.

Controlling assets remotely (`assets.remote_control`) opens the desktop, terminal or files of an
asset, beside its live details, through an add-on that offers remote access
([ADR 0014](adr/0014-remote-access-by-short-lived-links-an-add-on-makes-for-one-device.md)). Only
the Administrator has it: the upgrade that brings it gives it to no other role, the default role
included, so other agents get it from a role that holds it (`hd role set` replaces a role's
permissions, so it names those the role keeps too):

```sh
hd role set Agent --permission tickets.work --permission tickets.reply --permission tickets.open \
  --permission tickets.assign --permission tickets.move --permission inbox.triage \
  --permission assets.remote_control
```

The help desk records every remote session and every refused attempt with its reason, and nobody
changes or deletes the record: a session opened from a ticket shows in its history, and
Administration, Remote sessions lists them all, by agent, customer, asset and period, for agents
with access to all customers. An add-on offers remote access only once it is set to, and its
account in its own system then needs the rights to control those devices remotely and to share
them: its token and credentials are worth that much. It says when a session ended with the scope
`remote_sessions:write`, which only registering it gives; otherwise a session ends in the record
at the link's end. The MeshCentral add-on offers it with `[remote_access]` in its configuration
([Remote access](../addons/meshcentral/README.md#remote-access)), and never says when a session
ended.

Every agent also has a customer access
([ADR 0012](adr/0012-customer-access-is-on-the-agent-apart-from-the-role.md)): all customers, or
a list of them, set in the UI under Administration, Agents by an agent who manages agents and has
access to all customers. Agents there before the upgrade that brought it have access to all
customers. New agents, added in the UI, with `hd agent add` or at their first sign-in through the
identity provider, get the installation's default customer access, set there too: all customers
unless it is switched to none, in which case a new agent sees no customer until given some. The
Administrator always has access to all customers: an agent added with the Administrator role gets
it whatever the default, and giving an agent the Administrator role, in the UI or with
`hd agent set-role`, gives it to them too. What belongs to the whole installation needs access to
all customers, whatever the role allows: an agent with a list of customers has no administration
(agents, roles, figures per agent and their record, asset kinds, topics, SLAs and the settings that
go with them, the inbox time limit, add-ons, the state of the mail and of signing in, the record of
remote sessions), does not add, import, offboard or bring back customers, does not register mail domains, and does not add,
change or retire services. They give a requester of their customers
a new address only at a mail domain registered on that customer, also when opening a ticket by hand
or from the inbox, and pass to one the address of a requester who departed from another of their
customers; an agent with access to all customers registers any other address. They see
every service, but on a service's page only their customers among those that use it and their
customers' assets among those it runs on, with a count made of their customers. Of an add-on's name
list they see only the names their customers have, and they give a customer none of its names,
which an agent with access to all customers does; they still type external references in systems no
add-on lists. In the inbox they see, and sort towards their customers and their tickets, only the
messages of a departed requester of their customers, or from an address or domain of their customers
once offboarded, with nothing about the sender leading to another customer. When nobody knows the
sender, as one at the domain of an offboarded customer, and the agent may register the address with
none of the customers they open tickets for, the inbox does not offer to open a ticket, nor to
accept a proposal that opens one, and says that only an agent with access to all customers can; they
still attach or discard the message. The other messages wait for an agent with access to all
customers. Of the Assistant's proposals on those messages they see only the ones that open a ticket
for one of their customers, attach the message to one of their tickets or discard it. On a child
ticket of their customer whose parent belongs to a customer outside their access, usually the help
desk's own organization, they see the parent's number and title only, without opening it; on a
parent they see only their customers' children, the announcements that reached their customers with
only their customers' key requesters, and the messages received from their customers' requesters,
such as answers to an announcement, not those of senders who are nobody's requester. Every agent
sees on a child the announcements its customer's key requesters received, with those recipients
only. Sending an announcement, resolving the children of a parent, and reading and writing internal
notes on a parent need access to all customers.
A ticket is assigned only to an agent with access to its customer: taking a customer away from an
agent unassigns the tickets of that customer assigned to them that are not closed, as deactivating
them does, and the UI says how many.

### Reading the mail

The core reads the new messages of the mailbox in `HD_IMAP_URL` every `HD_IMAP_POLL_SECONDS` (30
by default; `core.mail.pollSeconds` in the chart), one at a time, and leaves them there as they are.
How much of a message it takes is bounded:

- `HD_MAIL_MAX_MESSAGE_BYTES` (`core.mail.maxMessageBytes` in the chart) is the largest message
  read whole, attachments included, in bytes: 26214400, 25 MiB, by default. Of a larger one the core
  reads only the headers. It joins its ticket, opens one or waits in the inbox as any other, and its
  text says, in place of the body, that it was too large to read and how large it was; the message
  itself is in the mailbox, for as long as the mailbox keeps it. The value is a positive number, at
  most 268435456 (256 MiB): with any other the core does not start, and says so. A message is held
  in memory while it is stored, so give the core more memory with a higher limit.
- A message the mail server does not give whole, or gives without its size, is kept with its headers
  in the same way, and its text says so; one whose headers it does not give either waits in the
  inbox without them. When the server says that this is only for now (`[UNAVAILABLE]`), the core
  asks for the message again at the next read.
- Of the headers read alone, only whole ones within the first 256 KiB count.
- The text kept of a message is at most 1 MiB. A longer one is cut there, and its last line says so.
- The subject is kept up to 500 characters and the sender's name up to 200, a longer one cut with an
  ellipsis as the last of them. A ticket opened from the message has the kept subject as its title.
- Of the messages one refers to (its `References` header) the last 100 are read, with all of its
  `In-Reply-To`: by these a reply finds its ticket.
- A message that says it was written by a mail system (`Auto-Submitted` with any value but `no`, or
  else `Precedence: auto_reply`, `bulk` or `junk`), such as an out-of-office reply, neither reopens
  nor opens a ticket: it joins the one it answers, or waits in the inbox. So does the e-mail of a
  device or a monitoring system that sends these headers.

A mail server that stops answering is given up: after 30 seconds to connect and 30 more to agree on
TLS, and then once it has said nothing for 60 seconds. A step, such as logging in or listing the new
messages, has 10 minutes in all, and fetching a message also the time its size takes at 8 KiB a
second, so that a slow server that keeps sending gets it through. The core tries again at the next read, and
the Mail and sign-in tab of Administration shows at which step it stopped.

### Sessions

An agent's session ends at the first of these, the same whether they signed in with a local
password or through the identity provider
([ADR 0013](adr/0013-sessions-end-with-the-browser-on-inactivity-and-within-the-day.md)):

- the browser closing: the session cookie carries no expiry;
- `idleMinutes` without the agent's own activity, 60 unless set otherwise (5 to 480, and not more
  than `maxHours` allows). Opening a page, saving or typing a reply that is saved as a draft is
  activity; the UI's own refreshes of the ticket list, the inbox and an open ticket are not, so a
  help desk left open in a tab still ends;
- `maxHours` after the sign-in, 10 unless set otherwise (1 to 24), whatever the agent does.

```yaml
core:
  session:
    idleMinutes: 60
    maxHours: 10
```

Outside the chart they are `HD_SESSION_IDLE_MINUTES` and `HD_SESSION_MAX_HOURS`. The core keeps
both limits and reads them at every request, so a change applies to the sessions already open
once the core has restarted with it; a value out of bounds keeps the core from starting, and says
which. The UI warns two minutes before the inactivity limit, with a button to stay signed in, and
five minutes before the maximum, saying when the session ends; that one cannot be extended. Once
the session has ended, the sign-in page says why and brings the agent back to the page they were
on. Signing out of a session opened through the identity provider also ends the provider's
session (see below). No setting keeps a session longer, and there is no "remember me".

### The requesters' portal

Requesters have a portal at `/portal/` of the same address, such as
`https://helpdesk.example.com/portal/`
([ADR 0017](adr/0017-requesters-sign-in-to-the-portal-with-an-e-mail-link-or-one-identity-provider.md)).
It needs nothing more from the proxy, which passes every path on, as long as the core
[trusts it](#trusted-proxies): with the chart, set `core.signIn.trustedProxies` to the addresses
the ingress controller connects from, or a handful of requests for links hold back every
requester's link. A requester types one of their addresses and gets a link by e-mail
that signs them in, once and within 15 minutes; a new link voids the ones sent before. An address
of nobody whose domain is registered on a customer gets a link too, and becomes a requester of
that customer when the link is followed, as with a first e-mail. Requests for links are limited
as [failed sign-ins](kubernetes.md#failed-sign-ins) are, with their settings, for the address
asked for and from the browser's address, but counted apart from agents' failed sign-ins: requests
for links to an agent's address do not hold back that agent's password sign-in, nor do wrong
passwords hold back links. Links to addresses of a registered domain that lead to no requester
yet are also limited per domain, to `HD_SIGN_IN_LINKS_PER_DOMAIN` (default 30) within
`HD_SIGN_IN_WINDOW_SECONDS`, so that made-up addresses of one domain do not flood the customer's
mailbox; a requester's addresses are never counted
([Failed sign-ins](kubernetes.md#failed-sign-ins) says how to choose it). The page answers the
same whatever the address, and whether a request was refused or held back for its domain, before
the address is looked up; a slowed one answers later. A failure to send a link is logged without the address. A core that stops waits, once the
requests under way have ended, up to 5 seconds for the links it has answered for to be queued in
the outbox, which a restart keeps; then it logs how many it leaves not on their way, which their
requesters ask for again. People of one office behind one public address share its count of
requests for links, as agents share theirs of failed sign-ins. The link leads to
`HD_PUBLIC_URL`, never to the address a request came to, and the e-mail is sent from
`HD_MAIL_FROM`, named after `HD_MAIL_FROM_NAME` ("Your link to sign in to the Help desk portal"),
through the server of `HD_SMTP_URL` with the replies' retries. Without `HD_PUBLIC_URL`,
`HD_MAIL_FROM` or `HD_SMTP_URL`, or with a public address on
`http://` away from this machine, the core logs at startup that requesters cannot get links, and
the portal says so to whoever asks for one. In the chart, `core.publicUrl` is `https://` and
`ingress.host` when it is empty and the Ingress is on; with the Ingress off, set it.

A requester's session follows the agents' [limits](#sessions), with the same settings and
warnings, apart from the agents': its cookie, `hd_portal_session`, goes to the portal's API
(`/api/portal/`) only, and a person who is both an agent and a requester signs in to each
separately; signing in again in the same browser ends the session it had. Removing an address from
a requester ends the sessions opened with it and voids the links sent to it, at once; a session
opened through the [identity provider](#requesters-signing-in-through-an-identity-provider)
configured, where their account is linked to them, goes on with another of their addresses. The
portal speaks English or Italian, from the requester's browser at their first sign-in, then as they
choose; the e-mail with the link is in the same language. Agents see on a requester's page when they
last signed in to the portal.

Signed in, a requester sees the tickets they are the requester of, never a parent ticket, and reads
each one's conversation: the messages the help desk received on it and the replies it sent to one of
the requester's addresses, once they have left the outbox. Internal notes, drafts, the Assistant's
proposals and announcements are never shown, nor where a reply went.

#### Requesters signing in through an identity provider

Requesters can also sign in through an OpenID Connect identity provider for requesters, apart from
the [agents' one](#signing-in-through-an-identity-provider), such as a realm the help desk keeps for
its customers' people. The portal's sign-in page then shows a "Sign in with …" button beside the
e-mail link. The provider says who the person is, and the help desk recognises them by the rule a
link's address follows. The first time, only an address the provider says is verified counts: a
requester's address signs that requester in, and an address of nobody whose domain is registered on
a customer makes a requester of that customer, named as the provider names them. From then on the
provider's stable identifier (`sub`) finds the requester, even after the address changed there or is
someone else's, verified or not. The address they sign in with, which replies to the tickets they
open in the portal go to, is always one of theirs: the provider's when it is verified and theirs,
else the one they were first linked by while it is theirs, else the first of their addresses. The
provider never says which customer someone belongs to and never changes a requester's name or
addresses; the accounts there are the help desk's to make, and the help desk neither creates nor
syncs them. A requester linked to one account of the provider is not linked to another by their
address. Merging requesters passes the account of the one merged away to the one that remains,
unless that one has their own. With an authorized group, only the provider's users in it sign in,
checked at every sign-in, the first and the later ones; being in it makes nobody a requester the
rules above would not make. A departed requester, one of an offboarded customer, someone not in
the authorized group, an address the provider has not verified at the first sign-in and anyone
else are refused, all with the same message on the portal's page; the core's log line "sign-in to
the portal through the identity provider refused" names the rule (`reason`, such as
`not_in_authorized_group`) and the provider's identifier, never the address.

Signing out of the portal also ends the session at the provider, when it offers an end-session
endpoint, as the [agents'](#signing-in-through-an-identity-provider) does: the portal sends the
requester there with the sign-in's ID token, and the provider sends them back to the portal's
sign-in page. A session opened with an e-mail link, or one that ended on its own, ends only the
portal's.

1. At the provider, register a confidential client for the portal (authorization code flow; the
   core uses PKCE with S256) with the redirect URI
   `<public URL>/api/portal/identity-provider/callback`, such as
   `https://helpdesk.example.com/api/portal/identity-provider/callback`, and the post-logout
   redirect URI `<public URL>/portal/`, such as `https://helpdesk.example.com/portal/`, where the
   provider sends the requester back after signing out.
2. Put its secret in a Secret:

   ```sh
   kubectl -n helpdesk create secret generic hd-portal-oidc --from-literal=client-secret='…'
   ```

3. Set the values, and upgrade:

   ```yaml
   core:
     publicUrl: https://helpdesk.example.com   # empty: https:// and ingress.host
     portalOidc:
       issuer: https://login.example.com/realms/customers
       clientId: helpdesk-portal
       existingSecret: hd-portal-oidc
       label: Northgate Accounts               # the button reads "Sign in with Northgate Accounts"
       authorizedGroup: portal-requesters      # empty: everyone the provider signs in
       groupClaim: groups
   ```

Outside the chart the same settings are environment variables: `HD_PORTAL_OIDC_ISSUER`,
`HD_PORTAL_OIDC_CLIENT_ID`, `HD_PORTAL_OIDC_CLIENT_SECRET` or `HD_PORTAL_OIDC_CLIENT_SECRET_FILE`,
`HD_PUBLIC_URL`, `HD_PORTAL_OIDC_LABEL` (default `OpenID Connect`),
`HD_PORTAL_OIDC_AUTHORIZED_GROUP` (none by default) and `HD_PORTAL_OIDC_GROUP_CLAIM` (default
`groups`). They follow the agents' rules: `https://` addresses, `http://` only on the core's own
machine; nothing changes without an issuer, client id and secret, and with only some of them, or
with an authorized group alone, the core does not start, saying which are missing; the provider
is read when a requester signs in, not at startup. The authorized group is looked for in the ID
token as the [agents'](#the-authorized-group) is: in a claim at the token's top level, a list of
strings or a single string, the value compared exactly; the core's log line "the ID token does
not put the person in the authorized group" says what the claim held. Sign-ins under way are limited
per network address as for agents, counted apart from theirs: only a browser navigating to the
sign-in takes a place, and one that starts again takes the place it had. The e-mail link stays on
the page, unless [switched off](#switching-the-e-mail-link-off), and still needs `HD_PUBLIC_URL`,
`HD_MAIL_FROM` and `HD_SMTP_URL`: without them it says that the help desk cannot send links.

The Mail and sign-in tab of Administration shows, under "Signing in to the portal", whether the
e-mail link is on and which identity provider for requesters is configured.

#### Switching the e-mail link off

Once requesters sign in through the identity provider for requesters, the e-mail link can be
switched off for the whole installation, so that the provider decides who comes in. Whether it is
on is kept in the database, not in the deployment, and changed with `hd`, as
[local sign-in](#switching-local-sign-in-off) is. Switching it off is refused while no identity
provider for requesters is configured: `hd` reads the provider's settings from its environment, so
run it in the core's container, where the chart sets them.

```sh
kubectl -n helpdesk exec deploy/hd-core -- hd sign-in email-link off   # requesters sign in through the provider only
kubectl -n helpdesk exec deploy/hd-core -- hd sign-in email-link       # says whether it is on or off
kubectl -n helpdesk exec deploy/hd-core -- hd sign-in email-link on    # links work again
```

Switching it off voids the links sent and not yet followed and ends every portal session opened
with one, at once; sessions opened through the provider go on. From then on the portal's sign-in
page shows only the "Sign in with …" button, and the API refuses to send links (403, before
counting the request). The command line can always switch it back on, such as when the provider
cannot be reached.

Should the identity provider for requesters later be removed from the deployment while the e-mail
link is off, requesters sign in with links all the same, so that they always have a way in, and
the core logs a warning at every start; the setting stays off, and applies again once a provider
is configured. When the core starts with the e-mail link off and a provider configured, it ends
any session opened with a link that is still there.

### Signing in through an identity provider

Agents can sign in through the organization's OpenID Connect identity provider (such as
Keycloak, Authentik or Google) next to their local password
([ADR 0008](adr/0008-identity-providers-authenticate-the-product-authorizes.md)). The sign-in
page then shows a "Sign in with …" button. Without an [authorized group](#the-authorized-group)
only existing agents sign in this way: someone the provider knows who is not an agent of the help
desk is refused. With one, only the provider's users in that group sign in, and someone in it who
is not an agent yet becomes one at their first sign-in.

1. At the provider, register a confidential client for the help desk (authorization code flow;
   the core uses PKCE with S256) with the redirect URI
   `<public URL>/api/session/identity-provider/callback`, such as
   `https://helpdesk.example.com/api/session/identity-provider/callback`, and the post-logout
   redirect URI `<public URL>/`, such as `https://helpdesk.example.com/`, where the provider
   sends the agent back after signing out.
2. Put its secret in a Secret:

   ```sh
   kubectl -n helpdesk create secret generic hd-oidc --from-literal=client-secret='…'
   ```

3. Set the values, and upgrade:

   ```yaml
   core:
     publicUrl: https://helpdesk.example.com   # empty: https:// and ingress.host
     oidc:
       issuer: https://login.example.com/realms/staff
       clientId: helpdesk
       existingSecret: hd-oidc
       label: Northgate                        # the button reads "Sign in with Northgate"
       authorizedGroup: helpdesk-agents        # empty: only existing agents sign in
       groupClaim: groups
   ```

4. Check that the provider answers and accepts the client, before any agent signs in
   ([Checking the identity provider](#checking-the-identity-provider)).

Outside the chart the same settings are environment variables: `HD_OIDC_ISSUER`,
`HD_OIDC_CLIENT_ID`, `HD_OIDC_CLIENT_SECRET` or `HD_OIDC_CLIENT_SECRET_FILE` (a file holding
the secret, such as a mounted Secret), `HD_PUBLIC_URL`, `HD_OIDC_LABEL` (default `OpenID
Connect`), `HD_OIDC_AUTHORIZED_GROUP` (none by
default) and `HD_OIDC_GROUP_CLAIM` (default `groups`). The issuer and the public URL
must be `https://` addresses; `http://` is accepted only for a server on the core's own machine
(`localhost` or a loopback address), as for the mail servers. Without an issuer, client id and
secret nothing changes; with only some of them, or an authorized group without them, the core
does not start, and says which are missing (the chart already refuses an issuer without a public
URL). The core reads the provider's configuration and keys when an agent signs in, not at
startup, so a provider that is down does not keep the core or local passwords from working.

#### Checking the identity provider

`hd sign-in check` says whether the configured provider answers and accepts the client, before
any agent tries to sign in. It reads the same settings as the core, needs no database, and is run
where the core runs:

```sh
kubectl -n helpdesk exec deploy/hd-core -- hd sign-in check
```

It reads the provider's configuration and keys from `<issuer>/.well-known/openid-configuration`
as a sign-in does, then asks the provider's token endpoint, with the client id and secret, to
exchange a code the provider never issued. A provider that accepts the client refuses only the
code (`invalid_grant`), and the check passes; the provider may log that refusal as a failed
sign-in. This relies on the provider checking the client before the code, as Keycloak does; it
has been tried against Keycloak only, and a provider that checks the code first would refuse it
the same way whatever the secret, so with another provider a passed check is confirmed by
signing in once. The check fails, exits with 1 and says which of these it found:

- the provider cannot be reached at the issuer (the reason follows: connection refused, a name
  that does not resolve, a timeout, a certificate the core does not trust);
- no OpenID Connect configuration at the issuer, such as a realm that does not exist;
- a wrong issuer: the provider names its issuer otherwise, and `issuer` must match it exactly,
  trailing slash included;
- the client rejected (`invalid_client` or `unauthorized_client`): a wrong client id or secret, or
  a client not allowed to use the authorization code flow;
- an answer that says neither that the provider accepts the client nor that it rejects it, shown
  as the provider gave it.

It also exits with 1, saying so, when no identity provider is configured, or with only some of
its settings. The client secret is never printed. The check does not use the client credentials
grant, which a sign-in client usually may not use. It does not check that the provider accepts the
redirect URI, nor what its ID tokens hold (the e-mail, whether it is verified, the authorized
group's claim): signing in once shows those.

Anyone can open the sign-in through the provider, so at most 20 sign-ins may be under way from
one address at a time (the address is taken as for
[failed sign-ins](kubernetes.md#failed-sign-ins), so set `core.signIn.trustedProxies` behind a
proxy); beyond that the core answers 429 with `Retry-After` until one ends. A sign-in ends when the
agent comes back from the provider signed in there, or after 10 minutes: one cancelled at the
provider, or refused there, keeps its place until then. What counts against the limit:

- A browser navigating to the sign-in. A request the browser marks as anything else, such as an
  image, a script, a frame or a fetch of some page (`Sec-Fetch-Dest` other than `document`, or
  `Sec-Fetch-Mode` other than `navigate`), starts no sign-in and takes no place: the core answers
  403. A client that does not send these headers counts as a navigation.
- One sign-in for each browser: one that starts again, known by the cookie of the sign-in it has
  under way, takes the place it had, and the earlier sign-in can no longer be completed.

How the provider's sign-in finds the agent:

- With an authorized group, only someone in it goes further, at every sign-in: anyone else is
  refused, even an agent.
- The first time, by e-mail, and only when the provider says the address is verified (the
  `email_verified` claim of the ID token; the core asks for the `openid`, `email` and `profile`
  scopes). The identity is then linked to that agent. A provider that does not send
  `email_verified: true` in the ID token links no existing agent: check that yours does.
- The first time, when no agent has the address and the person is in the authorized group: they
  become an agent with the default role (never the Administrator role, not even on an
  installation without agents) and the default customer access, linked to the identity and
  without a local password, with the name and e-mail the provider sends (the e-mail, verified or
  not, names them when there is no name). Without an e-mail there is nobody to link and nothing
  to make an agent with. Add the first agent with `hd agent add` before anyone signs in: once an
  agent exists, `hd agent add` gives the default role too, and
  `hd agent set-role <e-mail> Administrator` hands out the Administrator role.
- From then on, by the provider's stable identifier (`sub`), even after the address changed
  there. The agent's name and e-mail follow the provider at every sign-in, the e-mail whether or
  not the provider says it is verified (that matters only the first time). When the provider
  sends no name or no e-mail, the agent keeps the one they have. A linked agent's name and e-mail
  cannot be edited in the help desk.
- Refused, with the reason on the sign-in page: someone not in the authorized group, a missing
  e-mail or an unverified one with no link yet (an unverified address never picks an existing
  agent), someone who is not an agent while no authorized group is set, a deactivated agent
  found by their link or address (signing in never reactivates one, nor makes a new agent in
  their place; but see [the authorized group](#the-authorized-group)), and an e-mail, verified
  or not, that belongs to another agent, including the first time an agent already linked to
  another identity of the provider.

A session opened through the provider lasts as one opened with a local password does
([Sessions](#sessions)), so an account disabled there loses access within `maxHours` at most.
Signing out also ends the session at the provider, when it offers an end-session endpoint (its
configuration's `end_session_endpoint`, as Keycloak's does): the help desk sends the agent there
with the sign-in's ID token, and the provider sends them back to the help desk's sign-in page,
the post-logout redirect URI registered in step 1. A provider without that endpoint keeps its
session, and only the help desk's ends; so does a session that ends on its own, through the
browser closing, inactivity or the maximum. Existing agents keep their local password
when they are linked. Agents made by a first sign-in have none: while local sign-in is on, a
password typed for them on the sign-in page is refused as a wrong one is (and counts as a
[failed sign-in](kubernetes.md#failed-sign-ins)), and `hd agent set-password` or Administration
can give them one.

#### The authorized group

`authorizedGroup` (`HD_OIDC_AUTHORIZED_GROUP`) is a value the provider sends in the ID token
claim `groupClaim` (`HD_OIDC_GROUP_CLAIM`, default `groups`) for those who may sign in. The claim
must be in the ID token itself, at its top level, as a list of strings or a single string; the
value is compared exactly, case included. A token without the claim, or without the value in it,
is refused. Being in the group says who may enter, not what they may do: an agent's role is
always managed in the help desk ([ADR 0007](adr/0007-roles-and-permissions.md)), and no group of
the provider maps to a role.

The authorized group applies to signing in through the provider only. An agent with a local
password still signs in with it, in the group or not: deactivate an agent to keep them out, or
[switch local sign-in off](#switching-local-sign-in-off) (`hd sign-in local off`) so that
everyone signs in through the provider, where the group decides.

The group, not deactivation, is what keeps someone out of the provider's sign-in for good. A new
agent takes the address the provider sends, verified or not (with Entra ID always unverified,
since it sends no `email_verified`; guest users included). A deactivated agent is found by their
link, or, if they never signed in through the provider, by their address; if neither matches any
more (they were never linked and their address changed at the provider), someone in the group
comes back as a new agent. When someone leaves the help desk, remove them from the group at the
provider as well as deactivating their agent.

With Keycloak, add a "Group Membership" mapper to the client with the token claim name
`groups`, "Full group path" off and "Add to ID token" on; `authorizedGroup` is then the group's
name.

When people in the group are refused as not in it (`not_in_authorized_group`), the core's log
line "the ID token does not put the person in the authorized group" says what the claim held:
`nothing: the ID token has no such claim` when the token lacks it, or its value, such as the
group's path when "Full group path" is on.

#### Microsoft Entra ID

The recommended setup sends an app role in the `roles` claim rather than the group in `groups`:
`groups` carries the groups' object IDs rather than their names, needs a groups claim configured
on the app, and is left out of the token for users in many groups, so the authorized group could
go missing for exactly those users. An app role is in the ID token whenever it is assigned.

1. In App registrations, register the help desk (accounts in this organizational directory only)
   with a Web redirect URI `<public URL>/api/session/identity-provider/callback`, and create a
   client secret under Certificates & secrets for the `hd-oidc` Secret.
2. Under App roles, create a role for users and groups, such as "Help desk agent" with the value
   `Helpdesk.Agent`.
3. In Enterprise applications, open the help desk and assign the role to the group of agents
   under Users and groups (assigning groups needs Entra ID P1 or P2; otherwise assign users).
   Only the group's direct members get the role: nested groups do not count. Setting
   "Assignment required" under Properties also keeps everyone else from signing in at Entra ID.
4. Set the values:

   ```yaml
   core:
     publicUrl: https://helpdesk.example.com   # empty: https:// and ingress.host
     oidc:
       issuer: https://login.microsoftonline.com/<tenant id>/v2.0
       clientId: <application (client) id>
       existingSecret: hd-oidc
       label: Microsoft
       authorizedGroup: Helpdesk.Agent
       groupClaim: roles
   ```

Entra ID sends the `email` claim for the `email` scope the core asks for, for users with an
address. Its ID tokens carry no `email_verified` claim, though, so no existing agent is linked by
e-mail: people in the group become new agents at their first sign-in, and one whose address an
existing agent already has is refused (`email_not_verified`) until that agent's address changes.
That includes the first Administrator: before
[switching local sign-in off](#switching-local-sign-in-off), give the Administrator role to an
agent made by a first sign-in (`hd agent set-role <e-mail> Administrator`).

#### Switching local sign-in off

Once agents sign in through the provider, local passwords can be switched off for the whole
installation, so that the provider decides who comes in. Whether local sign-in is on is kept in
the database, not in the deployment, and changed with `hd`. Switching it off is refused while no
identity provider is configured: `hd` reads the provider's settings from its environment, so run
it in the core's container, as below, where the chart sets them.

1. Make sure an agent with the Administrator role can sign in through the provider;
   [`hd sign-in check`](#checking-the-identity-provider) first tells whether the provider answers
   and accepts the client.
2. Switch it off; the same command says whether it is on, and switches it back on:

   ```sh
   kubectl -n helpdesk exec deploy/hd-core -- hd sign-in local off   # agents sign in through the provider only
   kubectl -n helpdesk exec deploy/hd-core -- hd sign-in local       # says whether it is on or off
   kubectl -n helpdesk exec deploy/hd-core -- hd sign-in local on    # local passwords work again
   ```

Switching it off ends every session opened with a local password, at once; sessions opened
through the provider go on. From then on the sign-in page shows only the "Sign in with …" button,
and the API refuses every local password, right or wrong, with 403 before checking it (nothing is
counted as a failed sign-in). Agents keep their local passwords, unused while it is off.

The command line can always switch local sign-in back on: it needs nothing but the database. If
the provider cannot be reached, or its settings were removed, while local sign-in is off:

1. Switch local sign-in back on, and give an agent a new password:

   ```sh
   kubectl -n helpdesk exec deploy/hd-core -- hd sign-in local on
   kubectl -n helpdesk exec deploy/hd-core -- hd agent set-password agent@example.com   # generated and printed
   ```

2. That agent signs in with the password.

The core starts even with local sign-in off and no identity provider configured, so that `hd` can
be run in its container; it then logs an error, and the sign-in page says that nobody can sign in
until local sign-in is switched back on. A provider configured in part, or a client secret file
that cannot be read, still stops the core: fix or remove those settings first, then switch local
sign-in on. When the core starts with local sign-in off, it also ends any session opened with a
local password that is still there.

### Importing customers, sites, requesters and assets

Customers, their sites, their requesters and their assets can be imported from CSV files, in the
UI or with `hd import`, as [Importing customers, sites, requesters and assets](importing.md) says.

## The Assistant

The Assistant needs credentials that only exist once it is registered on the core, so it comes
after the install (with `assistant.enabled=false`), in this order. With Compose,
[The Assistant](compose.md#the-assistant) gives these steps.

1. Register it on the core:

   ```sh
   kubectl -n helpdesk exec deploy/hd-core -- hd addon add assistant \
     --url http://hd-assistant:8090 \
     --event message.received --event ticket.opened \
     --scope directory:read --scope tickets:read --scope proposals:write
   ```

   The URL is the add-on's Service, `hd-assistant` for the release `hd`; the chart's notes print
   the command with another release's names. The command prints a token and an event secret once,
   and no command shows them again; the name, the events and the scopes cannot be changed, and
   running the command again is refused (`there is already an add-on called assistant`).
   `hd addon set-url` changes the URL and `hd addon new-token` issues a new token and event
   secret; [Registering](../sdk/README.md#registering) says how, and how the rest is put right.

2. Put the token and event secret in a Secret right away, with the model service's key when it
   needs one:

   ```sh
   kubectl -n helpdesk create secret generic hd-assistant \
     --from-literal=token='…' --from-literal=event-secret='…' --from-literal=api-key='…'
   ```

3. Set the values and upgrade:

   ```yaml
   assistant:
     enabled: true
     secret:
       existingSecret: hd-assistant
     model:
       provider: anthropic          # or openai, mistral, gemini, azure-openai, ollama, openai-compatible
       name: claude-opus-5-5        # the provider's model id
   ```

There is no default provider or model. The Assistant logs a warning at startup when customers'
mail goes to a model service outside its pod's host; with a self-hosted model use
`openai-compatible` (or `ollama`) and `model.url`. Self-hosted servers get one model call at a
time by default (`model.concurrency`). Its README (`addons/assistant/README.md`) describes every
setting.

## The Zabbix add-on

The Zabbix add-on brings Zabbix's hosts into the catalog and opens tickets from its alerts by
rules; its README (`addons/zabbix/README.md`) describes its settings, its user in Zabbix and
how Zabbix is set up to send it the alerts. As for the Assistant, it comes after the install
(with `zabbix.enabled=false`), in this order. With Compose,
[The Zabbix add-on](compose.md#the-zabbix-add-on) gives these steps.

1. Register it on the core:

   ```sh
   kubectl -n helpdesk exec deploy/hd-core -- hd addon add zabbix \
     --url http://hd-zabbix:8091 \
     --scope directory:read --scope catalog:write --scope names:write --scope conflicts:write \
     --scope tickets:read --scope tickets:write --event ticket.state_changed
   ```

   The URL is the add-on's Service, `hd-zabbix` for the release `hd`; the chart's notes print the
   command with another release's names. The command prints a token and an event secret once, and
   no command shows them again; the name, the events and the scopes cannot be changed, and running
   the command again is refused (`there is already an add-on called zabbix`). `hd addon set-url`
   changes the URL and `hd addon new-token` issues a new token and event secret;
   [Registering](../sdk/README.md#registering) says how, and how the rest is put right.

2. Put the token and event secret in a Secret right away, with the API token of the add-on's
   user in Zabbix and a webhook secret of your own, of 16 characters or more, which Zabbix's
   media type sends:

   ```sh
   kubectl -n helpdesk create secret generic hd-zabbix \
     --from-literal=token='…' --from-literal=event-secret='…' --from-literal=api-token='…' \
     --from-literal=webhook-secret="$(openssl rand -hex 32)"
   ```

3. Set the values and upgrade. `zabbix.config` is the add-on's configuration file without the
   sections `[core]`, `[addon]` and `[webhook]`, which the chart writes from the other values:

   ```yaml
   # The core's Ingress at the help desk's host, which the webhook's Ingress below needs.
   ingress:
     enabled: true
     host: helpdesk.example.com
   zabbix:
     enabled: true
     secret:
       existingSecret: hd-zabbix
     config: |
       [zabbix]
       url = "https://zabbix.example.com"

       [assets]
       # A kind on the help desk's list (First steps).
       default_kind = "Server"
     # The webhook at https://<ingress.host>/webhook, for a Zabbix outside the cluster.
     ingress:
       enabled: true
   ```

Zabbix's media type then sends to `https://helpdesk.example.com/webhook`, through the ingress
controller, which passes that path alone on to the add-on; a Zabbix server in the cluster uses
`http://hd-zabbix.helpdesk.svc:8091/webhook`. The add-on starts without a Zabbix that answers, and
tries again at each round.
[Checking an alert against the rules](../addons/zabbix/README.md#checking-an-alert-against-the-rules)
gives its `check` command in its pod. With `networkPolicy.enabled`, the add-on's NetworkPolicy lets
in the core and `networkPolicy.zabbix.webhookFrom` (and `networkPolicy.coreFrom` with the Ingress),
and lets it reach the name service, the core and Zabbix's API (`networkPolicy.zabbix.apiTo` on
`apiPorts`, any address on 443 and 80 by default, so a Zabbix on another port needs it in
`apiPorts`). It reaches the core at the core's pods only: `zabbix.coreUrl` must then be the core's
Service, as it is when left empty, and the chart refuses another address, such as the Ingress's.

`zabbix.ingress` needs the core's Ingress (`ingress.enabled`), whose host, class, TLS and
annotations it takes, but for cert-manager's (`cert-manager.io/…`): the core's Ingress has the
host's certificate issued into `ingress.tls.secretName`, which the webhook's Ingress then uses as
it is, without a second certificate claiming the same Secret.

Unlike the Assistant, which takes its secrets as variables, the Zabbix add-on reads them from
the Secret mounted as files (the `_FILE` variables): its webhook's secret is read only from a
file (`webhook.secret_file`), so the Secret is mounted anyway, and the other three come from the
same mount.

## The MeshCentral add-on

The MeshCentral add-on brings the devices of MeshCentral's device groups into the catalog, with
their live details and the links that open their remote desktop, terminal and files in
MeshCentral; its README (`addons/meshcentral/README.md`) describes its settings and the account
it signs in to MeshCentral with, by a login token of that account and never MeshCentral's server
login key. As for the other add-ons, it comes after the install (with
`meshcentral.enabled=false`), in this order. With Compose,
[The MeshCentral add-on](compose.md#the-meshcentral-add-on) gives these steps.

1. Register it on the core:

   ```sh
   kubectl -n helpdesk exec deploy/hd-core -- hd addon add meshcentral \
     --url http://hd-meshcentral:8092 \
     --scope directory:read --scope catalog:write --scope names:write --scope conflicts:write
   ```

   The URL is the add-on's Service, `hd-meshcentral` for the release `hd`; the chart's notes
   print the command with another release's names. The command prints a token and an event secret
   once, and no command shows them again; the name and the scopes cannot be changed, and running
   the command again is refused (`there is already an add-on called meshcentral`).
   `hd addon set-url` changes the URL and `hd addon new-token` issues a new token and event
   secret; [Registering](../sdk/README.md#registering) says how, and how the rest is put right.

2. Put the token and event secret in a Secret right away, with the user and password of the
   login token of the add-on's MeshCentral account:

   ```sh
   kubectl -n helpdesk create secret generic hd-meshcentral \
     --from-literal=token='…' --from-literal=event-secret='…' \
     --from-literal=login-token-user='~t:…' --from-literal=login-token-password='…'
   ```

3. When MeshCentral's HTTPS certificate is its own, as it is unless given another, put its root
   certificate (`meshcentral-data/root-cert-public.crt` on its server) in a Secret of its own:

   ```sh
   kubectl -n helpdesk create secret generic hd-meshcentral-ca --from-file=ca.crt=root-cert-public.crt
   ```

4. Set the values and upgrade. `meshcentral.config` is the add-on's configuration file without
   the sections `[core]` and `[addon]`, which the chart writes from the other values. The chart
   mounts the certificate of `meshcentral.ca.existingSecret` at `/etc/hd/meshcentral-ca/ca.crt`
   and names it in `HD_MESHCENTRAL_CA_FILE`, as it names the core's in `HD_DATABASE_CA_FILE` and
   `HD_MAIL_CA_FILE`: the configuration has no `ca_file` then, which the chart refuses beside the
   Secret:

   ```yaml
   meshcentral:
     enabled: true
     secret:
       existingSecret: hd-meshcentral
     ca:
       existingSecret: hd-meshcentral-ca
     config: |
       [meshcentral]
       url = "https://meshcentral.example.com/"
       public_url = "https://meshcentral.example.com/"

       [assets]
       # A kind on the help desk's list (First steps).
       default_kind = "Desktop"
   ```

The core reaches the add-on at its Service, `http://hd-meshcentral:8092`, the URL it is
registered with; nothing else does, and the chart exposes it no other way. The add-on starts
without a MeshCentral that answers, and tries again with a backoff;
[Checking the connection](../addons/meshcentral/README.md#checking-the-connection) gives its
`check` command in its pod. With `networkPolicy.enabled`, the add-on's NetworkPolicy lets in the
core alone, and lets the add-on reach the name service, the core and MeshCentral
(`networkPolicy.meshcentral.serverTo` on `serverPorts`, any address on 443 by default, so a
MeshCentral on another port needs it in `serverPorts`; for a MeshCentral inside the cluster, that
is the port of its pods, which a NetworkPolicy sees, not its Service's). It reaches the core at
the core's pods only: `meshcentral.coreUrl` must then be the core's Service, as it is when left
empty, and the chart refuses another address. Like the Zabbix add-on, it reads its secrets from
the Secret mounted as files (the `_FILE` variables).

## Publishing from a fork

The release workflow publishes to `ghcr.io/manustars`, whose images and chart are public. A fork
that publishes its own, with the addresses of `.github/workflows/release.yml` changed to its
registry, finds each package private at first, an image or the chart, as GitHub's container
registry makes every package it receives for the first time. Make it public in the package's
settings once (it cannot be made private again), or install with credentials: sign in with
`helm registry login ghcr.io` for the chart, and for the images create a registry Secret and list
it in `imagePullSecrets`. The same holds here for an image that a release publishes for the first
time, such as a new add-on's: its package is made public once that release has published it.
