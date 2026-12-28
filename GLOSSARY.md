# appticket

A product for IT assistance: it turns the messages a help desk receives into tickets, with an
optional AI add-on that reads each message and proposes what to do with it.

## Product

**Core**:
The part of the product that is always present and owns the help desk's own data.

**Add-on**:
A separate program that extends the core and that the core can switch on and off; it may keep data
of its own, and switching it off never makes the core's own data unusable. It is registered under a
name, an identifier for commands, configuration and the API (`meshcentral`), and gives the core its
display name, the name of its system as it is written (`MeshCentral`), which agents read wherever
the add-on is named and which no other add-on is given; one without a display name is read by its
registered name.
_Avoid_: Plugin, extension, module

## Organizations and people

**Help desk**:
The organization that gives IT assistance; its staff are the agents.
_Avoid_: Provider, MSP, vendor

**Customer**:
An organization the help desk gives assistance to; the help desk's own organization is one of them.
_Avoid_: Client, account, tenant

**Offboarded**:
Said of a customer the help desk no longer serves; its history stays, but it gets no new tickets.
An offboarded customer can come back.
_Avoid_: Dismissed, deleted, archived, inactive

**Site**:
A place where a customer works, such as an office or a data centre; a customer has any number of
them, and its requesters and assets can each be at one.
_Avoid_: Location, branch, office

**External reference**:
A name another system uses for a customer, such as a group in a monitoring tool; a customer can
have several in the same system, and each one names exactly one customer.
_Avoid_: External ID, external code, mapping

**Name list**:
The names of its system that an add-on lists, such as a monitoring tool's host groups, with how
they nest; agents pick a customer's external references in that system from the latest one.
_Avoid_: Group list, catalog of names, mapping table

**Conflict**:
Something of an add-on's system that the add-on does not import because no external reference
covers it or two do, such as a host in groups of two customers, or, for an add-on that says so,
because its name cannot tell it apart, such as a device in one of two MeshCentral device groups
with the same name, or that it leaves as it is because it no longer sees it, such as a customer's
group it lost access to; the add-on reports it with a
sentence those who manage add-ons can act on, and the add-on's state shows the latest list.
_Avoid_: Import error, clash, mapping error

**Requester**:
A person, belonging to exactly one customer, who asks the help desk for assistance.
_Avoid_: User, contact, end user

**Key requester**:
A requester who speaks for their customer: they receive the announcements about failures that
affect it and the replies on its tickets that have no requester; a customer has any number of them.
_Avoid_: Contact, point of contact, referent

**Departed**:
Said of a requester who no longer works for their customer; their history stays, but no new
ticket is opened for them and their messages wait in the inbox. A departed requester can come back.
_Avoid_: Deleted, offboarded, deactivated, inactive

**Portal**:
Where requesters sign in to open tickets of their own and follow them; a key requester also
follows every ticket of their customer.
_Avoid_: Self-service, frontend, customer area, panel

**Agent**:
A member of the help desk's staff who handles tickets.
_Avoid_: Operator, technician, user

**Identity provider**:
A system outside the product that confirms who an agent, or a requester in the portal, is when
they sign in, such as the organization's sign-in service or its directory; it never decides what
they may do.
_Avoid_: SSO, IdP, directory, authentication server

**Deactivated**:
Said of an agent who no longer works at the help desk; their history stays, but they cannot sign in
and no ticket can be assigned to them.
_Avoid_: Deleted, offboarded, disabled, suspended

**Role**:
A named set of permissions the help desk defines; every agent has exactly one.
_Avoid_: Group, profile, access level

**Permission**:
Something beyond reading that a role allows, such as replying to requesters or managing customers;
the product defines which permissions exist.
_Avoid_: Right, privilege, grant, scope

**Administrator**:
The role that allows everything the product can do, now and in later versions; it can be neither
changed nor removed.
_Avoid_: Superuser, root, owner, admin

**Customer access**:
The customers an agent may see and act on, apart from their role: all customers, or a list of
them. For an agent, a customer outside their access does not exist.
_Avoid_: Scope, visibility, assigned customers, tenant

## Work

**Ticket**:
A unit of assistance the help desk gives to a customer, usually because a requester asked for it;
it is open, waiting, resolved or closed.
_Avoid_: Request, case, issue

**Open** / **Waiting** / **Resolved** / **Closed**:
The states of a ticket: someone at the help desk has to act on it; the help desk cannot go on
with it for now, for a stated waiting reason; an agent considers the work done and has written the
solution, or the add-on that opened the ticket resolved it, though a reply from the requester reopens
it; finished for good, once resolved.
_Avoid_: On hold, pending, paused, suspended (for Waiting)

**Solution**:
What an agent writes to resolve a ticket: the reply sent to its requester as it is resolved or,
without anybody to reply to or where the help desk sends no mail, an internal note. An add-on resolves
the tickets it opened without one.
_Avoid_: Resolution, resolution code, closing note

**Waiting reason**:
Why a ticket is waiting, from a list the product defines: for the customer, for a supplier or
another third party, or for an intervention agreed for a date. The ticket stays waiting after that
date too, which has passed from the day after it.
_Avoid_: Sub-state, custom state, hold reason, pause

**Turn**:
Whose step is next on a ticket, as its state says, and since when: on an open ticket the help
desk owes the next step since the last of its opening, its return to Open and the last message
received on it; a waiting, resolved or closed ticket counts from when it became so.
_Avoid_: Ball, SLA timer, age

**Bench**:
Where agents work on tickets: the tickets, in groups by whose turn it is (open, then waiting,
then resolved), each by how long, the waiting ones whose agreed date has passed before the others,
with the ticket being worked on beside it. The ticket list
gives the order of its groups as `bench`, with the closed tickets after them.
_Avoid_: Workspace, dashboard, board

**Queue**:
The bench's tickets, the agent's, the unassigned ones or everyone's, in their groups: those
waiting for the help desk first, then the waiting ones, then those resolved lately, and under
them, when asked for, the closed ones and those resolved earlier. Only the bench has one: the
inbox and the outbox are not queues. Not the ticket list, which the core gives in pages and the
queue is read from.
_Avoid_: Worklist, backlog

**Parent ticket** / **Child ticket**:
A ticket of the help desk's own organization that tracks one failure affecting several customers,
and each customer's ticket attached to it.
_Avoid_: Major incident, problem, master ticket

**Follows**:
What a ticket opened by a message on a closed ticket does to that closed ticket, also when an agent
opens it from such a message waiting in the inbox, which says so beforehand: agents see which ticket
the new one follows, and on the closed ticket, which stays as it was otherwise, which tickets
follow it ("Followed by").
_Avoid_: Reopens, continues, related ticket

**Ticket origin**:
How a ticket came to be: from mail, from the portal, from an add-on, or opened by an agent by
hand; one an agent opens from a message in the inbox is from mail. Not the Source of an asset.
_Avoid_: Channel, source, entry point

**Ticket history**:
The record the core keeps of every change of a ticket's state, of its waiting reason or the date
of one, of its priority and of its assignee, and of every move to another customer, each with its
time and who or what made it.
_Avoid_: Audit log, activity, timeline, event log

**Ticket reference**:
The add-on's own name for a ticket it opens, such as the id of the alert's problem in the
monitoring system; it names that ticket for good, so opening again with it opens no second ticket,
and only that add-on reads it. Not an External reference (a customer's name in another system),
nor the reference a source knows an asset by.
_Avoid_: External ID, problem ID, correlation key

**Priority**:
How soon a ticket needs attention: low, normal, high or urgent.
_Avoid_: Severity, urgency, importance

**Topic**:
What a ticket is about, from a list the help desk defines in up to three levels, such as
Account › Unlock or Software › Installation, named in each language of the product; a ticket has
at most one, and requesters see only the topics marked for them.
_Avoid_: Category, type, item, classification, request type, help topic

**Assignee**:
The one agent responsible for a ticket at a given time.
_Avoid_: Owner, handler

**Message**:
What a requester or an agent writes in a ticket's conversation, received or sent as an e-mail or
written in the portal; an e-mail no ticket has claimed yet waits in the inbox.
_Avoid_: Mail, e-mail, post

**Automatic message**:
A message a mail system wrote by itself, such as an out-of-office reply, as its headers say; it is
marked, joins the ticket it answers without changing it, and opens none.
_Avoid_: Auto-reply, system message

**Reply**:
A message an agent writes to the requester of a ticket, or to the key requesters of its customer
on a ticket without one or as the children of a parent are resolved; it is sent through the outbox.
_Avoid_: Answer, response

**Outbox**:
Where a reply an agent has written waits until it is sent to the requester, or to the key
requesters.
_Avoid_: Queue, spool

**Inbox**:
Where incoming messages that no ticket has claimed wait for an agent to decide what to do with them.
_Avoid_: Queue, triage

**Inbox time limit**:
The time within which a message waiting in the inbox should be sorted; one for the whole help
desk, and part of no SLA.
_Avoid_: Triage time, inbox SLA, queue time

**Note**:
An internal remark on a ticket, seen only by agents and never sent outside the help desk.
_Avoid_: Comment, internal message

## SLAs and statistics

**SLA**:
A named set of times the help desk commits to with its customers: for each priority, a first
response time and a solution time, counted in its coverage. A customer has one, the help desk's
default one or none, and a ticket takes its customer's.
_Avoid_: Service target, service level, OLA, contract, policy

**First response time** / **Solution time**:
The time an SLA gives a ticket of a priority until an agent's first reply, and until the ticket
is resolved.
_Avoid_: Reaction time, time to first answer, resolution time, time to fix

**Deadline**:
The moment a ticket's first reply or its solution is due under its SLA. It ends met, missed or, when
the ticket is closed first or a change of its priority or a move starts its times again, neither;
one that was missed stays missed. While a ticket waits, its solution deadline is stopped, with no
such moment, unless it was missed already.
_Avoid_: Due date, target, expiry, breach (say "missed deadline")

**Nearest deadline**:
Of a ticket's deadlines that have not ended and are not stopped, the one due first, also once it is
missed.
_Avoid_: Next deadline, most urgent deadline

**What-if**:
How the deadlines an SLA gave in the last 90 days would have gone with the values being typed in its
form, beside how they went.
_Avoid_: Simulation, forecast, preview

**Coverage**:
The days and hours in which an SLA's times count, such as Monday to Friday from 9 to 18, less its
closed days; an SLA can count a priority at all hours instead.
_Avoid_: Business hours, calendar, schedule, support hours

**Working time**:
The time an SLA counts: within the hours of its coverage on a day that is not closed, or by the
clock for a priority that counts at all hours.
_Avoid_: Business time, office time, net time

**Working day**:
A unit an SLA's times can be given in, worth the hours of the longest day of its coverage, and
24 hours for a priority that counts at all hours.
_Avoid_: Business day, man-day

**At risk**:
Said of a ticket with a deadline that is near and not yet missed: less of its working time is left
than the share of it set as the threshold. As a figure, the tickets at risk now are also those with
a deadline missed and not ended yet.
_Avoid_: Expiring, warning, due soon

**Wait for the first response** / **Time to the solution**:
How long a ticket took, from its opening, until an agent's first reply and until it was resolved,
as the statistics count them; the First response time and the Solution time are what an SLA gives.
_Avoid_: Reaction time, handling time, lead time

**Statistics**:
The figures the product draws from tickets, from the inbox, from the add-ons' proposals and from
remote sessions, such as volumes, times and deadlines met; each agent reads them for the customers
of their customer access.
_Avoid_: Analytics, metrics, dashboard, KPI

**Figures per agent**:
Statistics that single out an agent, such as the tickets assigned to each one; they are off
until the help desk turns them on. Filtered on an agent, the statistics tell no times and no deadlines.
_Avoid_: Agent performance, productivity, ranking, leaderboard

**Report for the customer**:
The Statistics of one customer, on paper or as a file, made to be sent to it: without agents' names, nor
what is the help desk's own, such as the inbox and the tickets at risk.
_Avoid_: Customer statistics, customer export, service report, SLA report

## What tickets refer to

**Asset**:
Something a customer owns that the help desk looks after, such as a computer, an application or a
licence.
_Avoid_: Configuration item, CI, device, item, target

**Source**:
The add-on an asset comes from; only its source changes what it supplied, while other add-ons
linked to the asset only show their live details. The source identifies the asset by a reference
of its own, which is not an External reference (a customer's name in another system). An asset
agents linked into another keeps its source, but its reference then identifies the other asset.
_Avoid_: Origin, owner, provider

**Hardware UUID**:
The system UUID a computer's firmware reports (SMBIOS), which identifies the machine across systems
and stays the same when it is renamed or reinstalled; it is not its serial number. An asset has at
most one, supplied by its source.
_Avoid_: Machine ID, device ID, product UUID

**Live details**:
What an add-on says of an asset now, asked when agents look at it and never stored in the
database: a state (ok, warning or problem), its open problems, measures such as CPU, memory and
disks, times such as when it started, labelled values and links into the add-on's system;
unavailable when the add-on does not answer in time. Where two add-ons give the same standard
measure of an asset, agents see the preferred add-on's: the first that gives it in the order
of add-ons for live details, one order the help desk sets for the whole installation, unless its
value was read more than 15 minutes ago and a later add-on's within the last 15 minutes.
_Avoid_: Status, telemetry, live data

**Asset state**:
The worst state an asset's add-ons give it now, problem before warning, no answer and ok; an asset
that no add-on supplies or is linked to has none.
_Avoid_: Health, status

**Remote access**:
An add-on's capability to open for an agent one view of an asset, such as its desktop, terminal or
files, through a link that ends after a while; who may use it is the help desk's to say.
_Avoid_: Remote control (the permission's name only), connection, share

**Remote session**:
One opening of remote access, recorded by the help desk with the agent, the asset, the view, its
start and its end; refused attempts are recorded too.
_Avoid_: Connection, remote control session, share

**Link proposal**:
A proposal, recorded by the core, that an asset an add-on would create is one its customer already
has, with the same hardware UUID, else serial number, else name; two assets whose hardware UUIDs
differ are never proposed as one. Agents who manage the catalog accept it, linking the add-on to
that asset, or discard it. For a pair no key matches, they link by hand instead: they link the
add-on's asset into the one it is, which links the add-on to that asset as accepting a proposal
would, passes to it the services that run on the add-on's asset, the other linked add-ons, the open
link proposals (discarding those that could not be accepted there) and, if it has none, the holder,
and retires the add-on's asset.
_Avoid_: Match, duplicate, merge request

**Alert**:
A problem that a monitoring add-on reports on an asset; it opens a ticket of the asset's customer
when that add-on's rules say so.
_Avoid_: Alarm, event, incident, notification

**Asset kind**:
A category of assets the help desk defines, such as laptop, desktop or printer; it says whether
its assets move with their holder or stay at their site.
_Avoid_: Type, category, class

**Holder**:
The requester an asset has been given to, such as the person who uses a laptop; an asset has at
most one, of its own customer.
_Avoid_: Assignee, owner, user

**Service**:
Something the help desk provides to one or more customers, such as hosted mail, backup or
monitoring.
_Avoid_: Subscription, product, offering

## AI

**Assistant**:
The AI add-on that reads incoming messages and produces proposals.
_Avoid_: AI agent, bot

**Proposal**:
A course of action the Assistant suggests on a message or a ticket, which takes effect only once an
agent accepts it: what to do with an inbox message, or a ticket's priority, assets, services, a draft
reply and, for a ticket without one, its topic.
_Avoid_: Suggestion, recommendation
