# Administration

**Administration** needs access to all customers and, for most of its tabs, a permission: you see the
tabs your role allows, and **SLA** and **Remote sessions** in any case. Agents and roles can also be
managed from the [command line](../deploy.md#agents-and-roles).

## Agents

Whoever manages agents adds them, changes their role, resets their password, deactivates and
reactivates them. The first password is shown once, to pass on. You act only on agents whose role
allows nothing beyond your own, and only an Administrator acts on Administrators.

A deactivated agent is signed out and cannot sign in. Their history stays, and their tickets that are
not closed lose their assignee.

### Customer access

An agent has access to all customers, or to a list of them. For an agent with a list the other
customers do not exist. A change applies at once, and takes them off the tickets of a customer they
lose: the UI says how many. The Administrator always has access to all customers, and giving an agent
that role gives it.

New agents, added here, from the command line or at their first sign-in through the identity provider,
get **Customer access of new agents**: all customers, unless it is switched to none, in which case they
see no customer until given some.

What belongs to the whole installation needs access to all customers, whatever the role allows. An
agent with a list:

- has no administration;
- does not add, import, offboard or bring back customers, and registers no mail domain;
- does not add, change or retire services;
- chooses no name from an add-on's name list, and sees there only those their customers have. They
  still type external references of systems that no add-on lists;
- sends no announcement, does not resolve the children of a parent, and neither reads nor writes a
  parent's internal notes.

What else is different for them is in the pages on [the inbox](inbox.md#with-access-to-some-customers-only),
[tickets](tickets.md#one-failure-several-customers) and
[customers](customers-and-assets.md#requesters).

## Roles

A role is a set of permissions, and every agent has one. Reading tickets, the inbox, customers and the
catalog needs none. A help desk starts with three, and makes others as it needs:

- **Administrator** allows everything, and can be neither changed nor removed. There is always one
  active agent with it.
- **Agent**, the default for new agents, works tickets and sorts the inbox.
- **Supervisor** has what **Agent** starts with, and the permission to see the figures of other agents.
  It is changed, renamed or removed as any other.

The default role, and one that some agent has, cannot be removed.

Where the help desk sends mail, resolving a ticket with a requester sends a reply: a role that resolves
tickets needs **Reply to requesters** beside **Work tickets**.

### Figures per agent

The statistics that single out an agent are off after installing and after upgrading. An agent who
manages roles and has access to all customers turns them on, and off again, in the tab **Roles**.

They let the work of single people be followed, and laws on monitoring workers may apply: in Italy,
article 4 of [law 300/1970](https://www.normattiva.it/uri-res/N2Ls?urn:nir:stato:legge:1970-05-20;300~art4)
can ask for an agreement with the workers' representatives or an authorization of the labour
inspectorate, and for workers to be informed. The UI says so before turning them on, and the product
cannot check it: the help desk answers for its own obligations, to look into with its own labour
consultant first.

Who turned them on or off, and when, is recorded each time. Nobody changes or deletes the record, and
only those who can turn them on read it. Every agent can read whether they are on, and since when.

- Only the Administrator and **Supervisor** have the permission to see the figures of other agents,
  until another role is given it. While figures per agent are off it shows nothing more.
- Each ticket still shows its assignee, its times and its deadlines to every agent who can read it, and
  its history says which agent had it and when, whether figures per agent are on or off.
- Who has the permission can still match the CSV file filtered on an agent, which has no times, with
  the one that has them, by the number of each ticket. Weigh it before giving the permission.

## SLA

The SLAs, the country, the time zone and the standard values: see [SLAs](slas.md).

## Asset kinds

Every asset has a kind from this list, which says whether its assets move with their holder or stay at
their site. A new help desk starts with Desktop, Laptop, which moves with its holder, Network device,
Printer and Server. The kinds an add-on's configuration names have to be on the list: an asset of
another kind is refused.

## Topics

What tickets are about, in one list for every customer, up to three levels deep and named in each
language. A new help desk starts with Account (Unlock, Password reset, New account), Software
(Installation, Problem), Hardware (Failure), Network (Connection), Mail and Printing.

A topic can be renamed, moved, hidden from requesters, retired and brought back. A requester who opens
a ticket in the portal has to choose one, so while none is visible to them they can open no ticket
there. A retired topic stays on its tickets, and is given to no other.

## Add-ons

Add-ons are registered on the server's command line ([Deploying the help desk](../deploy.md)). Here
they are switched on and off, and the page shows how delivering events to them goes, the names of their
system that no customer's external reference covers, and the conflicts they report. Until a conflict is
gone the add-on does not import what it is about.

When two add-ons give the same measure of an asset, such as its memory, agents see that of the first in
**Order for live details**.

## Mail and sign-in

Whether reading and sending mail work, the replies that wait or were given up, and how agents and
requesters sign in. The settings themselves are on the server. The [inbox time
limit](inbox.md#the-time-limit) is set here too.

## Remote sessions

Every remote session and every refused attempt, by agent, customer, asset and period. Nobody changes or
deletes this record.
