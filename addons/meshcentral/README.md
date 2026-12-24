# MeshCentral add-on

The MeshCentral add-on connects the help desk to a [MeshCentral](https://meshcentral.com) server.
It reads MeshCentral's device groups and sends them to the core as the
[**name list**](../../GLOSSARY.md#organizations-and-people) of its system, so that agents who
manage customers pick a customer's
[external references](../../GLOSSARY.md#organizations-and-people) from MeshCentral's groups
rather than typing them, and it supplies the devices of the groups customers have to the catalog
as their **assets**, whose **live details** it serves to agents with links to reach each device
remotely, and whose **asset states** it gives the asset list all at once. It reads MeshCentral
through its control channel (`control.ashx`), signed in with a login token of an account of its
own, and never with the server login key. What MeshCentral offers and how it behaves is in
[docs/research/meshcentral.md](../../docs/research/meshcentral.md).

## What it does

At startup and every few minutes (`sync.interval_minutes`), or later after a failure (see *When
it fails* below), the add-on runs a round:

1. it reads from the core the customers, with their external references in its system
   (`meshcentral.system`, `MeshCentral` by default), and the names offboarded customers have;
2. it opens a session on MeshCentral's control channel with its login token, and reads the device
   groups its account sees, those it is linked to whatever its rights on them, and the devices of
   those an active customer covers;
3. it sends the groups' names to the core as the name list of its system. MeshCentral does not
   nest groups, so every name is at the top. Names are trimmed, and two groups whose names differ
   only in case are listed once, spelled as the first in name order. A group whose name the core
   cannot list (blank, with a control character or longer than 255 characters) is left out, with
   a warning in the log;
4. every device of a group whose name an active customer has as an external reference becomes an
   **asset** of that customer, whatever the device's type: with an agent, local (agentless), Intel
   AMT or IP-KVM. The asset's name is the device's name as MeshCentral shows it (`name`, not the
   computer's own name, `rname`), its kind is the one the rules below give, its serial number and
   hardware UUID those of its system info (see *Serial numbers and hardware UUIDs* below), and it
   has no site or holder; agents give it a holder. A Windows, Linux or macOS device with an agent
   whose system info has not come yet waits for it, for up to 30 minutes from its first connection.
   The add-on knows it by the reference `<node id>@<customer id>`, such as `node//…@0b4a…`, so a
   device that moves to a group of another customer becomes a new asset of that customer. Nothing
   of a group that no customer covers, or that an offboarded customer has, is imported;
5. it **retires** the asset of a device that is gone from the groups of its customer: removed
   from MeshCentral, or moved to a group of another customer or of none. Retiring an asset takes
   its holder away;
6. it reports as [**conflicts**](../../GLOSSARY.md#organizations-and-people), in the add-on's
   state:
   - a device group a customer has as an external reference that its account no longer sees,
     deleted or no longer linked to the account, which MeshCentral does not tell apart. While it
     is, none of that customer's assets is retired, though those the add-on sees are still
     supplied: once the group's external reference is removed, the next round retires the assets
     of the devices that left the account's view (ADR 0011). The sentence says so, such as *The
     device group Lab, which Brightfield has as an external reference, is no longer visible: it
     was deleted, or the add-on lost access to it. Meanwhile no asset of Brightfield is retired;
     if it was deleted, remove its external reference.* The asset of a device removed meanwhile
     from another group of the same customer is retired only once that reference is removed, and
     the assets the add-on keeps without seeing their devices have their live details
     unavailable. A group renamed in MeshCentral goes the same way: the old name is reported, and
     the new one is not covered until agents pick it. Agents pick the new name first, and the
     add-on supplies the same assets under it, with the same references and holders; then they
     remove the old reference, and the conflict goes with it. Removing the old reference first
     retires the assets, and supplying them again does not give their holders back;
   - the devices of groups that share their name with another group, ignoring case. The one name
     it lists cannot tell those groups apart, so none of their devices is imported or updated, and
     their assets are left as they are, until the groups have different names: *The device nas-01
     is in the device group Offices, and another device group has the same name, ignoring case. It
     is neither imported nor updated: give the groups different names in MeshCentral.*

   Each conflict has a sentence in English and Italian.

When MeshCentral or the core cannot be read, or MeshCentral refuses the login token, the round
stops before it supplies or retires anything: the assets and the conflicts the core holds stay as
they were, and so does the name list unless only the core's read of the assets failed. The error
is in the log. One failure the add-on cannot tell apart: MeshCentral 1.3.2 answers the devices of
a group with what its database gave, ignoring a database error, so a group whose read failed
there comes back with no devices
([meshuser.js#L796-L800](https://github.com/Ylianst/MeshCentral/blob/f606944569b0a49ac09978e0ddc31375608d9dc2/meshuser.js#L796-L800)).
It looks like an empty group, and the assets of its devices are retired. A call the core refuses, such as an
asset whose kind is not in the help desk's list, is logged with the core's sentence, and the
round goes on. The core keeps the latest name list also while the add-on is switched off.

## Live details and links

Whenever agents look at the asset of a device, on the customer's assets or on a ticket, the core
asks the add-on for its **live details** (`GET <url>/assets/{reference}`, see the
[add-on contract](../../sdk/README.md#live-details-core-to-add-on)). The add-on answers from what
it already knows, never by asking MeshCentral within the core's 2 seconds: besides its rounds, it
keeps a session of its own open on MeshCentral's control channel, which serves only a cache of
each device's live state. When the session opens, and after each round, it reads the state of
every device its account sees (`nodes`, and `lastconnects` for since when the offline ones are);
in between, MeshCentral's `nodeconnect` events tell it when a device goes online or offline, and
its `changenode` events, which carry the device's whole record, when its address, OS, agent, boot
time, signed-in users or security center change. A `ping` every 30 seconds tells a connection that
no longer answers.

The same session keeps each device's **system and network information**, as its agent sent it to
MeshCentral: it reads them (`getsysinfo`, `getnetworkinfo`) when the device's agent connects, when
MeshCentral says they changed (its `sysinfohash` and `ifchange` events), and, after each round, of
the devices with an agent it has none of; never when agents look at an asset. What MeshCentral
answers it has nothing of, as for a device whose agent has not sent it yet, or for any device when
the account lacks Device Details, is not read again at each round, only at the device's next
connection or change, or when the session opens again. At most 4 such reads are under way at
once; one MeshCentral does not answer within the session's timeout (`meshcentral.timeout_seconds`)
is made again after the next round, the live details keeping meanwhile what was read before, and
logged as a warning with the device's id alone, once until it is answered. The right **Device
Details** on the device's group, which the account already has, is enough: without it MeshCentral
answers that it has none ([research](../../docs/research/meshcentral.md#2-least-privilege)).

| What | Shows |
|---|---|
| State | *ok* when the device is online, *warning* when it is offline; never *problem*: MeshCentral is not monitoring. A local device, which MeshCentral never connects to, is always a warning. A security center that is not OK colours its own line, never the state. |
| Online since / Offline since | When its agent (or Intel AMT) connected, or since when it is offline, as `2026-11-27 17:45:16 UTC`. When MeshCentral gives no time, as for a local device, *Connection* (*Connessione*) says *Online* or *Offline* alone, in Italian too. |
| Started (*Avviato*) | When the device last started, as its agent says (`lastbootuptime`), which agents see as how long ago, while its agent is connected; the standard measure `boot`. |
| Address of the last connection | The address its agent last connected from, as MeshCentral saw it (`ip`), without the port. |
| OS | What its agent says of its OS (`osdesc`), such as *Debian GNU/Linux 12 (bookworm)*; the standard measure `os`. |
| Agent version | Its agent's version, when the agent gives one other than 0 (MeshCentral shows none then either). |
| Logged-in users (*Utenti collegati*) | Who is signed in to it, as its agent says (`users`), such as `OAK-PC-014\ada`, while its agent is connected. |
| Antivirus | What Windows Security Center says of its antivirus (`wsc.antiVirus`), after the products Windows lists for it (`av`) but those it says are disabled, as `Larchwood Antivirus (OK)`. |
| Firewall | What Windows Security Center (`wsc.firewall`) or, on Linux, the agent (`lsc.firewall`) says of its firewall. |
| Automatic updates (*Aggiornamenti automatici*) | What Windows Security Center says of its automatic updates (`wsc.autoUpdate`). |
| Processor (*Processore*) | The model of its CPU, as `Kestrel K5-1145 @ 2.60GHz`. |
| Installed memory (*Memoria installata*) | The memory installed, in the largest unit that holds it whole, as `16 GB` or `1536 MB`: on Windows the sum of its modules; on Linux of what DMI gives each slot, and on macOS of what `system_profiler` does, empty slots left out. |
| Local IPv4 addresses (*Indirizzi IPv4 locali*) | The IPv4 addresses of its network interfaces that are up, as `192.0.2.114, 192.0.2.129`, without loopback (`127.0.0.0/8`) and link-local (`169.254.0.0/16`) ones. |
| Pending reboot (*Riavvio in sospeso*) | Why Windows waits for a reboot, as `File Rename`, a *warning*; only when it does. |
| Volume `C:`, Volume `/srv` | Each local volume a bar of the bytes used out of its size, the standard measure `volume:<name>`: on Windows its drives of a local disk, by drive letter, not CD drives, removable or network drives; on Linux the file systems `df` lists, by mount point, but snap images (`squashfs`), container layers (`overlay`), memory (`tmpfs`, `devtmpfs`, `ramfs`), CDs and network shares (NFS, SMB, FUSE). None on macOS, whose agent gives sizes rounded for people. |

The security center's lines are in MeshCentral's words, `OK`, `WARNING`, `PROBLEM` or `UNKNOWN`
(Linux's firewall may say `BAD`): *ok* when `OK`, a *warning* otherwise. Each line, as each value,
is shown only when the device's agent reports it, so a device whose agent reports none of them, as
an older agent or a local device, shows what it showed before.

When it started, the users and the security center are current only while the device's agent is
connected to MeshCentral. Of a device that is offline, when it started and the users are left
out, so that another add-on's boot time, if any, is shown rather than one no longer current, and
the security center is what its agent said last, dated when the device went offline, as agents see
once that is more than 15 minutes ago; when MeshCentral does not say since when the device is
offline, the security center is left out too. A device online through Intel AMT alone, without
its agent, shows none of them. A value longer than 500 characters, as the users of a terminal
server may be, is cut, and a list of antivirus products before what the security center says of
them.

The local IPv4 addresses are current only while the agent is connected too, and are dated as the
security center is when the device is offline. The pending reboot and the volumes are dated when
the agent sent its system information (MeshCentral's `time`), online or not, and are left out when
MeshCentral does not say when; the processor and the memory installed, which do not change with
it, are not dated. Of a device whose information the add-on has not read yet, or that MeshCentral
has none of, as a device just added or a local device, these lines are left out. Nothing else of
the device is sent: no serial number, hardware identifier, MAC address or BitLocker data (the
last MeshCentral gives only to an account with Full Rights).

Boot, OS and each volume are standard measures
([ADR 0018](../../docs/adr/0018-live-details-carry-typed-values-and-one-add-on-speaks-for-each-standard-measure.md)):
when another add-on of the asset gives one of them too, such as Zabbix, agents see the value of the
add-on that comes first in the order of add-ons for live details (*Administration → Add-ons*), and
the other's only when the first does not answer or does not give it, or when the first's was read
more than 15 minutes ago and the other's within the last 15 minutes, as a device's volumes are once
its agent sent its system information that long ago.

Each label is in English and Italian, and so is each value the add-on words itself, which agents
read in their language: *Online* and *Offline*, and a time too far ahead to be a date, which it
gives as milliseconds after 1970. Every other field's value is a single text, the same in every
language: names, versions, addresses and the words of MeshCentral or the device are as they come,
and the dates and the memory installed are figures. When the device started and its volumes are
typed values, which the core formats in each agent's language.

**The core must be 0.12.0 or later.** A core of 0.11.0 or earlier does not read a value in English
and Italian: it shows as unavailable the live details of a device that MeshCentral gives no time
for, such as every local device, or a time too far ahead to be a date. Of the other devices, a core
older than typed live details (0.10.0 or earlier) shows neither when the device started nor its
volumes, and the other lines without their colour or date. Upgrade the core and the add-on
together, as the chart and Compose do.

The **links** open the device in MeshCentral at
`meshcentral.public_url`, the address of the domain as agents' browsers reach it, given apart from
`meshcentral.url`, which the add-on connects to and which may be an address only it reaches:

- a device with an agent (of a MeshAgent device group) has **Desktop**, **Terminal** and
  **Files**, `<public_url>?gotonode=<id>&viewmode=11`, `12` and `13`, also while it is offline,
  unless the add-on offers [remote access](#remote-access) on it instead;
- any other device, local, of Intel AMT only or an IP-KVM port, has **Open in MeshCentral**,
  `<public_url>?gotonode=<id>&viewmode=10`, its General tab.

`<id>` is the 96-character hex form of the device's id, which MeshCentral's page turns back into
the id: the base64 id would need percent-encoding, which the page does not undo. The links carry no
credential: they open with the agent's own MeshCentral session, or MeshCentral's sign-in page, and
what they show is up to that agent's rights in MeshCentral. A sign-in with a password keeps the
link's device and view; a sign-in through an identity provider by OpenID Connect does not, and the
agent lands on MeshCentral's device list (see
[After a sign-in through an identity provider](#after-a-sign-in-through-an-identity-provider)).

The details are **unavailable** (the add-on answers 503) while that session is down, until it is
open again and has read the states anew, rather than a state that may be stale; and before the
first round. A reference the add-on does not know, one the latest round did not supply, answers
404, which agents see as unavailable too. The asset of a device of a group that shares its name
with another, which the rounds leave as it is, keeps its live details.

When the session ends, the add-on opens it again after 1 second, then twice as long each time, up
to 5 minutes, when MeshCentral cannot be reached or closes the session, and after 5 minutes when
it answers what the add-on cannot read. The rounds and the session wait out a refusal together:
once MeshCentral refuses the login, wants a second factor, or the domain is one the add-on does
not work on, neither signs in again for 15 minutes, and the session opens again as soon as a
round is let in.

## Asset states

The asset list shows each asset's [asset state](../../GLOSSARY.md#what-tickets-refer-to), which
the core reads from every add-on at once (`GET <url>/assets`, see the
[add-on contract](../../sdk/README.md#asset-states-core-to-add-on)). The add-on answers it from
the same cache as the live details, never by asking MeshCentral, with an entry for each device
whose asset it supplied in the latest round, or is linked to:

| What | Says |
|---|---|
| State | As in its [live details](#live-details-and-links): *ok* when the device is online, *warning* when it is offline. A local device is always a warning. |
| Summary | *online for 3 days* or *offline for 2 hours* (*online da 3 giorni*, *offline da 2 ore*), from the same time as *Online since* or *Offline since*: in minutes under an hour, in hours under a day, else in days, each rounded down, and *less than a minute* (*meno di un minuto*) at first. *Online* or *Offline* alone when MeshCentral gives no time, as for a local device, or a time still to come, as when its clock is ahead of the add-on's. |
| Remote access | The views offered on the device, as in its live details, when [remote access](#remote-access) is on. |

Until the cache knows the devices' states, before the first round, before the session has read
them, or while it is down, the add-on answers no entries, which agents see as *no answer* from
MeshCentral: what it does not know is not shown as fine. A device whose state the session has not
read, as one added since, is left out the same way, and so are the assets the add-on keeps
without seeing their devices, under a device group the account no longer sees (see *What it
does*), and the device of a group that shares its name with another: the rounds leave its asset as
it is, to whichever customer it belongs, and the add-on cannot tell which; its live details are
shown as before.

An answer holds at most 10,000 assets (see the add-on contract). With more devices than that, the
bulk read fails as a whole: the add-on answers 500 and logs why, and none of its assets gets a state
from MeshCentral in the list, though their live details are shown as before.

## Remote access

The add-on can also offer [remote access](../../sdk/README.md#remote-access-core-to-add-on) to
devices, which is off unless `remote_access.enabled` turns it on. Turned on, its account needs
more rights (see [Setting up MeshCentral](#setting-up-meshcentral)), and **its login token is
then worth remote control of every device of the groups it has them on**, as the add-on's own
token and event secret on the core are worth the links it makes: keep them as such.

With it on, the live details of a device with an agent (of a MeshAgent device group) offer
**Desktop**, **Terminal** and **Files**, those its account's rights on the group open, and say
whether the device is online, from the same cache as the rest of the details. Agents see the
views of a device that is offline but cannot open them. Local devices, those of Intel AMT only and
IP-KVM ports have none, nor has any device while the cache's session is down. A device that has
them has no [links](#live-details-and-links) to MeshCentral's own Desktop, Terminal and Files,
which would open it around the help desk's permission and its record of remote sessions; a
device of a group where the account's rights open no view keeps them, as with remote access off.

When an agent opens a view, the core asks the add-on for a link, signed as its reads of live
details are, and the add-on, within 8 seconds of the core's 10:

1. checks that it offers that view on that device and that the device is online, from the cache,
   and refuses otherwise (`not_offered`, `offline`);
2. opens a session on MeshCentral's control channel and makes a **device share**
   (`createDeviceShareLink`) of that device for that one view, as its own account: Terminal is
   `p` 1, Desktop 2 and Files 4, with full control, not view-only. The share's guest name is the
   agent's name followed by ` (help desk)`, such as *Marco Bellini (help desk)*, which MeshCentral
   shows in its events and its log and passes to the device's agent with each connection;
3. answers the share's link, at `meshcentral.public_url` (`<public_url>sharing?c=…`), with the
   share's end and its public id as the session's id, which the help desk's record keeps. When
   MeshCentral answers that the account lacks the rights there (*Access denied*), it refuses with
   `no_rights`; when it no longer knows the device, with `not_offered`.

The share lasts `remote_access.lifetime_minutes` (60 by default, 5 to 480), unless the domain's
`guestDeviceSharing.maxSessionTime` is shorter, and so does the session: MeshCentral closes a
share's connections at its end, and refuses it afterwards. A share is a link that opens the device
without signing in for as long as it lasts, so the add-on keeps it only in the answer: it never
logs it, puts it in an error, or stores it. Every **consent** setting of the device group (and of
the domain) applies: the add-on asks for no consent of its own on the share (`consent` 0), and
MeshCentral adds the group's settings to it at each connection, as it does for its own users, so a
group that prompts the user before a desktop session prompts for the help desk's too.

MeshCentral does not say when a guest leaves a share: its events of a connection that ended do
not name the share, and the share's page connects and disconnects each view as the guest likes,
until the share's end. So the add-on does not tell the core that a session ended (it needs no
`remote_sessions:write`), and the help desk's record ends each session at its link's end. Within
30 seconds of a share's end, the add-on removes it from MeshCentral (`removeDeviceShare`), which
it remembers in memory alone: a share whose end comes while the add-on is stopped stays in
MeshCentral's list until the device's shares are next listed or changed, refused all the same. A
share MeshCentral did not answer for is tried again 30 seconds later, and holds back none of the
others.

When MeshCentral has not made the share within the 8 seconds, the core shows the attempt as the
add-on's failure; a share MeshCentral makes later, but within `meshcentral.timeout_seconds`, is
removed at the next sweep, as is one whose answer the add-on cannot read, since their links reach
nobody (one answered even later stays until its end, refused afterwards). When the domain sets
`guestDeviceSharing` to `false`, MeshCentral answers no share at all, which the add-on's log says
may be why, whether the 8 seconds or `meshcentral.timeout_seconds` end first.

### After a sign-in through an identity provider

When MeshCentral signs agents in through an identity provider, remote access still opens the view
at the first click: a share's link opens MeshCentral's viewer of that one device without any
sign-in to MeshCentral, whether the agent has a MeshCentral session or not. So for Desktop,
Terminal and Files to open straight away, turn remote access on (`remote_access.enabled`), give
the add-on's account the rights it needs on each device group (see
[Setting up MeshCentral](#setting-up-meshcentral)), and give agents' roles the permission to control
assets remotely, which only the Administrator has at first: where remote access is offered, the
links to MeshCentral's own Desktop, Terminal and Files are gone.

The [links](#live-details-and-links) to MeshCentral's own pages work otherwise: *Open in
MeshCentral*, and Desktop, Terminal and Files where remote access is off or the account's rights on
the group open no view. They open with the agent's own MeshCentral session. When that has ended,
MeshCentral shows its sign-in page, and after a sign-in through **OpenID Connect** it opens its
device list instead of the device: MeshCentral 1.3.2 keeps nothing of the link through the identity
provider's round trip, and no setting of its own changes that. `unknownUserRootRedirect` pointed at
`/auth-oidc` skips its sign-in page, but lands on the device list too. The agent opens the link
again from the help desk, which now finds the session. The add-on cannot carry the device through
the sign-in: only a login cookie made with MeshCentral's server key would, and that key signs in as
any of MeshCentral's accounts, administrators included, so the help desk never holds it
([ADR 0014](../../docs/adr/0014-remote-access-by-short-lived-links-an-add-on-makes-for-one-device.md)).
MeshCentral's [issue 2407](https://github.com/Ylianst/MeshCentral/issues/2407), which asked the
same of its Azure sign-in, was closed without it.

MeshCentral's **SAML** sign-in keeps the device and view: with `unknownUserRootRedirect` set to
`/auth-saml` on the domain, a link opened without a session goes to the identity provider and comes
back to the device. Moving MeshCentral's sign-in from OpenID Connect to SAML is MeshCentral's
administrator's choice, at a cost: an account signed in through SAML (`~saml:` and the name the
identity provider gives) is another account than the one signed in through OpenID Connect
(`~oidc:`), and needs its rights on the device groups again; and accounts with a password sign in
at `/login`, since the root page then goes straight to the identity provider.

How MeshCentral handles each sign-in, with the sources read and a run against Keycloak, is in the
[research](../../docs/research/meshcentral.md#97-after-an-oidc-login).

## Asset kinds

The kind of each device's asset, its [asset kind](../../GLOSSARY.md#what-tickets-refer-to), is
the one of the first rule in `[[assets.kinds]]` whose conditions all hold for it, else
`assets.default_kind`, which is required. Each kind is the name of one in the help desk's list,
compared ignoring case: a new help desk starts with Desktop, Laptop, Network device, Printer and
Server, and one whose database was already there keeps its list, to which agents add any other
kind under Administration, Asset kinds. A device of a kind not on the list is refused. A rule has
one condition or more:

| Condition | Holds when |
|---|---|
| `os` | The device's OS is this one: `windows`, `linux`, `macos` or `other`. |
| `os_description` | What MeshCentral says of the device's OS, such as *Microsoft Windows Server 2022 Standard*, contains this, ignoring case. Only a device with an agent has one, so no rule with this condition matches another. |
| `group` | The device's group has this name, ignoring case. |

The OS comes from the type of the device's agent (`agent.id`, an architecture number of
MeshCentral's `agenttypes.js`), not from its description: `windows` for the Windows agents (the
MeshCentral Assistant and MeshCmd included), `macos` for the macOS ones, `linux` for the Linux
ones, on whatever processor and including OpenWRT, and `other` for any other, such as FreeBSD,
OpenBSD, Android or ChromeOS, an agent type the add-on does not know, and a device without an
agent, of Intel AMT only or an IP-KVM port. A local device has the type of the OS it was added
with.

```toml
[assets]
default_kind = "Desktop"

[[assets.kinds]]
os = "windows"
os_description = "server"
kind = "Server"

[[assets.kinds]]
group = "Brightfield printers"
kind = "Printer"

[[assets.kinds]]
os = "linux"
kind = "Server"
```

Here a Windows device whose OS description says *Server* is a server, every device of the group
*Brightfield printers* a printer, whatever its OS, a Linux device elsewhere a server, and any
other device a desktop.

**When it fails.** MeshCentral blocks the whole address range a client comes from after 10 failed
logins in 10 minutes (`settings.maxInvalidLogin`; its `blocking` can make it the address alone,
or the user name), which would lock out every client at the add-on's address, so the add-on
waits before trying again:

- **MeshCentral refuses the login** (`noauth` for a wrong, revoked or expired login token or a
  locked account; `banned` while it blocks the address, `locked` while it blocks the user name;
  `notools` for an account with the server right *No Tools*; `expired` for an expired web
  session, which the add-on does not use; or *Two-factor authentication required*, see below):
  the error in the log says what to fix, and the add-on tries again after 15 minutes, never
  sooner, whether the round or the session of live details met the refusal.
- **MeshCentral cannot be reached** (no connection, a failed TLS handshake, no answer in time),
  or closes a session it had let in: it tries again after 1 second, then twice as long each time,
  up to 5 minutes.
- Anything else, such as an answer it cannot read: the next round comes after the interval.

Each wait, the interval included, counts from the end of a round. A stop signal (Ctrl-C, or a
container's SIGTERM) lets a round in progress finish, and ends any wait at once.

**Domains it does not work on.** The add-on refuses a MeshCentral domain that sets
`maxDeviceView`, whose paging hides devices and their events from a session, or `loginKey`,
which would put its shared key into every link to MeshCentral agents see. It says so in its log,
runs no round on it, and looks again every 15 minutes, so that it starts once the domain changes.

**Rights beyond what it needs.** At each round the add-on warns in its log when its account has
MeshCentral server rights (`siteadmin`), or rights beyond Device Details on a device group or a
device: a login token holds every right of its account. Bits that only restrict, such as *No New
Groups* among the server rights or *No Terminal* on a group, are no reason for a warning. Set up
as below, it warns about nothing. Rights the account has through a user group are not checked.

## Serial numbers and hardware UUIDs

The serial number of a device's asset comes from the system info its MeshAgent sends MeshCentral
(`getsysinfo`), in an order that depends on its OS, the one its agent's type tells (see *Asset
kinds*):

| OS | Serial number |
|---|---|
| Windows | `chassis_serial`, else `bios_serial` |
| Linux | `bios_serial` (DMI `product_serial`), else `hardware.linux.chassis_serial` (DMI `chassis_serial`) |
| macOS | `board_serial`, which on a Mac is the machine's serial |
| any other | none |

The board serial of Windows and Linux machines is not used. Values that are no serial number are
ignored, and the next field in the order is used instead, so that they produce no false link
proposals: *To be filled by O.E.M.*, *Default string*, *System Serial Number*, *Not Specified*,
*None*, *0*, *123456789* and *0123456789*, values made only of one repeated character, such as
zeros, and those listed in `assets.ignored_serials`, all compared ignoring case:

```toml
[assets]
ignored_serials = ["Chassis Serial Number"]
```

The **hardware UUID** of a device's asset, the system UUID its firmware reports (SMBIOS), comes
from the same system info, on every OS: `hardware.identifiers.product_uuid`, which the agent reads
on Windows, Linux and macOS. The add-on supplies it as read; the core keeps it in lower case and
stores a placeholder, such as all zeros, or a value that is no UUID as none. Devices without
system info have none: local devices, Intel AMT only and IP-KVM ports, and those of any other OS.
No setting turns it on, and the account needs no right beyond Device Details.

When a customer already has an asset with the same hardware UUID, else the same serial number, else
the same name, entered by hand or supplied by another add-on, the core records a **link proposal**
instead of a second asset, for agents to accept or discard; only the supply that would create the
asset can propose one. A hardware UUID is the same whichever system reads it, so it matches the
computer another add-on knows under another name, and two hardware UUIDs that differ are never
proposed as one machine. So a Windows, Linux or macOS device with an agent whose system info has
not come yet, as a new device's until its agent sends it, is left out of the rounds, its asset if
it has one left as it is, until its system info arrives, or for at most 30 minutes from its first
connection (`firstconnect`); after that it is supplied without a serial number or hardware UUID,
and gets them in a later round once the system info comes. Devices that never have system info
are supplied at once: local devices, Intel AMT only and IP-KVM ports, and so are those of any
other OS, which have no serial number or hardware UUID to wait for. A device supplied by an earlier
version of the add-on gets its hardware UUID at the next round; an asset the add-on was linked to
after a proposal keeps what its source gives it, as its serial number and name. For a pair no key
matched, agents link by hand the device's own asset into the one it is, which links the add-on to
that asset as accepting a proposal does ([linked add-ons](../../sdk/README.md#linked-add-ons)): the
add-on leaves it as it is, whatever its name, and unlinks itself when the device leaves MeshCentral
or its customer.

The add-on's account needs the right Device Details on the device's group: without it MeshCentral
answers `getsysinfo` as it does for a device without system info, and the add-on warns about such
groups in its log. MeshCentral removes a device's system info only with the device, so a device
whose system info it no longer gives keeps the serial number and hardware UUID the add-on supplied
before: an account that loses Device Details takes neither away, though a device first supplied
without the right gets none.

## Installing it

The add-on is the image `ghcr.io/manustars/hd-meshcentral`, which each release publishes beside
the core's (`deploy/Dockerfile`, `--target meshcentral`); it runs as the user 10001 and reads its
configuration file at `/etc/hd/meshcentral.toml` (`HD_MESHCENTRAL_CONFIG`). As for every add-on,
it is [registered on the core](#registering-it-on-the-core) first, which prints its credentials,
and started once they and the login token of [its account in MeshCentral](#setting-up-meshcentral)
are there.

Only the core reaches the add-on, for live details and asset states: it has no webhook, and
neither install makes its port reachable from outside the install. The add-on reaches the core,
and MeshCentral's control channel at `meshcentral.url`. Agents' browsers reach MeshCentral itself
at `meshcentral.public_url` through the links, not through the add-on.

Both installs name MeshCentral's root certificate, when it is needed, in
`HD_MESHCENTRAL_CA_FILE`, as the core's authorities are named in `HD_DATABASE_CA_FILE` and
`HD_MAIL_CA_FILE`, and the configuration then has no `meshcentral.ca_file`: the add-on refuses to
start with both.

Without a MeshCentral that answers, the add-on starts all the same, saying so in its log, and
tries again with a backoff; it stops at startup only for a configuration file, a secret or a CA
file that does not fit.

### On Kubernetes

The chart's values `meshcentral.*`
([docs/deploy.md](../../docs/deploy.md#the-meshcentral-add-on)). Its configuration file is
`meshcentral.config`, without the sections `[core]` and `[addon]`, which the chart writes; its
secrets come from an existing Secret, and MeshCentral's root certificate, when needed, from
another (`meshcentral.ca.existingSecret`), mounted at `/etc/hd/meshcentral-ca/ca.crt` and given
in `HD_MESHCENTRAL_CA_FILE`; the core reaches it at the Service `hd-meshcentral`, port 8092, and
the chart does not expose it outside the cluster.

With the chart's NetworkPolicies on, the add-on reaches MeshCentral at
`networkPolicy.meshcentral.serverTo` on `serverPorts` (any address on 443 by default: for a
MeshCentral inside the cluster, the port of its pods, not its Service's), and the core at its
Service alone.

For instance, a MeshCentral at `https://meshcentral.example.com/` on `198.51.100.30`, outside
the cluster, with its own certificate, and the NetworkPolicies on:

```yaml
meshcentral:
  enabled: true
  secret:
    existingSecret: hd-meshcentral
  # A Secret with MeshCentral's meshcentral-data/root-cert-public.crt under the key ca.crt.
  ca:
    existingSecret: hd-meshcentral-ca
  config: |
    [meshcentral]
    url = "https://meshcentral.example.com/"
    public_url = "https://meshcentral.example.com/"

    [assets]
    default_kind = "Desktop"
networkPolicy:
  enabled: true
  meshcentral:
    serverTo:
      - ipBlock:
          cidr: 198.51.100.30/32
```

### With Compose

The profile `meshcentral`, added after the first start
([docs/compose.md](../../docs/compose.md#the-add-ons),
[secrets/README.md](../../deploy/compose/secrets/README.md#the-meshcentral-add-ons-secrets-and-configuration)).
Its configuration file is `meshcentral.toml` beside `compose.yaml`, made from
[`meshcentral.example.toml`](../../deploy/compose/meshcentral.example.toml); its secrets are files
of `secrets/`, and MeshCentral's root certificate, when needed, the file `.env` names in
`HD_MESHCENTRAL_CA`, mounted at `/run/secrets/meshcentral_ca` and given in
`HD_MESHCENTRAL_CA_FILE`; the core reaches it at `http://meshcentral:8092`. The install publishes
no port of the add-on on the host.

## Setting up MeshCentral

The add-on needs MeshCentral **1.1.57** or later; it is tested against 1.3.2. Its account is used
for reading only, unless remote access is on, so give it no more rights than below. The commands use MeshCentral's `meshctrl`
(`node meshctrl.js` in MeshCentral's folder) as an administrator; the web UI does the same.

1. **A dedicated account with no server rights.** Do not make it an administrator, nor give it
   any server permission (`siteadmin`):

   ```sh
   node meshctrl.js --url wss://meshcentral.example.com --loginuser admin --loginpass … \
     AddUser --user hd-addon --pass …
   ```

   An account with *No Tools* (server right `0x80`) is refused on the control channel, and a full
   administrator sees every group, so leave both off.
2. **The right Device Details alone on each device group customers are known by.** Visibility needs
   no right: a link to the group lists it and its devices. Device Details (`0x100000`) is what
   reading a device's system info, and so its serial number and hardware UUID, needs.
   `meshctrl AddUserToDeviceGroup` cannot grant it without full rights, so give it with
   MeshCentral's `addmeshuser` command, which
   [`grant-device-details.js`](grant-device-details.js) (in this folder) sends for each group,
   signed in as an administrator of the groups. Neither the Compose archive nor the chart holds
   it: download it to MeshCentral's server from the tag of the add-on's release, with the
   add-on's version in place of `1.2.3`, without the `v` of its tag, and run it there:

   ```sh
   version=1.2.3
   curl -fLO "https://raw.githubusercontent.com/manustars/appticket/v$version/addons/meshcentral/grant-device-details.js"
   node meshctrl.js --url wss://meshcentral.example.com --loginuser admin --loginpass … \
     ListDeviceGroups --json          # each group's id, such as mesh//…
   MC_URL=wss://meshcentral.example.com/ MC_USER=admin MC_PASSWORD=… \
   NODE_PATH=<MeshCentral's folder>/node_modules \
     node grant-device-details.js user//hd-addon 'mesh//…' 'mesh//…'
   ```

   Add `MC_CA=<file>` when MeshCentral's certificate is its own (see below). In the web UI, the
   permissions of a user on a group have a *Device Details* checkbox that does the same: check it
   alone. Give no other group right: the add-on needs none, and Full Rights would also show it
   BitLocker recovery keys.

   **With [remote access](#remote-access) on**, the add-on needs on each group whose devices it
   offers it **Device Details, Remote Control and Guest Sharing** (`0x180008`), and no other;
   `MC_REMOTE_ACCESS=1` makes the script grant those, replacing the rights of an account already
   linked. In the web UI they are *Device Details*, *Remote Control & Relay* and *Guest Sharing*.
   They must be on the account's own link to the group, since the add-on does not read rights
   given through a user group, and without *Limited Input* or *Remote View Only*, which leave
   the group without remote access; *No Terminal*, *No Files* and *No Desktop* each leave that
   view out. On a group where its rights open no view, the add-on offers none and says so in its
   log at each round. Those rights let anyone with the account's login token control every
   device of those groups, and make links that do, as long as the token is valid.
3. **A login token of that account.** Sign in as the account (*My Account → Login Tokens*), or
   with `meshctrl` as the account itself, since MeshCentral makes a token only for the account
   signed in:

   ```sh
   node meshctrl.js --url wss://meshcentral.example.com --loginuser hd-addon --loginpass … \
     LoginTokens --add "help desk" --expire 0
   ```

   It prints the token's user (`~t:…`) and password once: they are the add-on's
   `HD_MESHCENTRAL_LOGIN_TOKEN_USER` and `HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD`. A token signs in
   with all the rights of its account, which is why the account has so few. `--expire` is in
   minutes, `0` for never; a token that expires stops the add-on at its next session.

**A domain with `force2factor`.** When the domain sets `passwordRequirements.force2factor`, an
account without a second factor gets in but is answered nothing (*Two-factor authentication
required*). Set up a second factor once on the add-on's account, such as an authenticator app,
signed in as the account in the web UI; its login token then signs in without it.

**Cutting the add-on off.** Revoking its login token, or the token expiring, does not end the
session the add-on already has open: MeshCentral checks a token only when a session opens, and the
add-on keeps one session open for the devices' live state. To cut its access at once, revoke the
token and restart the add-on, or lock the account in MeshCentral.

**TLS.** The add-on verifies MeshCentral's certificate against the public roots. When MeshCentral
uses its own certificate, as it does unless given another, also trust its root certificate
(`meshcentral-data/root-cert-public.crt` on the server) with `meshcentral.ca_file`, or with
`HD_MESHCENTRAL_CA_FILE`, as the chart and the Compose install do. There is no setting that turns
verification off.

## Registering it on the core

```sh
hd addon add meshcentral --url http://127.0.0.1:8092 \
  --scope directory:read --scope catalog:write --scope names:write --scope conflicts:write
```

That is for an add-on run on its own, on the core's machine, at its default address. An install
reaches it at another URL, and runs `hd` in the core's container: register it as
[Deploying the help desk](../../docs/deploy.md#the-meshcentral-add-on) gives it on Kubernetes
(`http://hd-meshcentral:8092`, the chart's Service, for the release `hd`), and as
[Installing with Compose](../../docs/compose.md#the-meshcentral-add-on) gives it with Compose
(`http://meshcentral:8092`).

The core prints the token and event secret once, and no command shows them again, so store them
right away; the name and the scopes cannot be changed, and a second `hd addon add meshcentral` is
refused (`there is already an add-on called meshcentral`). `hd addon set-url meshcentral <url>`
changes the URL and `hd addon new-token meshcentral` issues a new token and event secret, as
[Registering](../../sdk/README.md#registering) says. After a new token, the core's reads of live
details fail, and agents see the live details as unavailable, until the add-on has the new event
secret, with which the core signs them.

`directory:read` reads the customers, their external references and the assets the add-on
supplied; `catalog:write` supplies and retires assets; `names:write` and `conflicts:write` send
the two lists. [Remote access](#remote-access) needs no other scope, so an add-on registered
before can turn it on: it never tells the core that a session ended (`remote_sessions:write`). The
URL is where the core asks for live details, asset states and links, the add-on's
`addon.listen`. The command prints the add-on's token, its `HD_MESHCENTRAL_TOKEN`, and its event
secret, its `HD_MESHCENTRAL_EVENT_SECRET`, with which the core signs those reads.

Whatever name it is registered under, agents read it as "MeshCentral": the add-on gives the core
that name at every round, which needs no scope ([Display name](../../sdk/README.md#display-name)).
Only one add-on of a core has it: beside another registered as `meshcentral` or shown as
"MeshCentral", switched off or not, agents read this one by the name it is registered under, and
its log warns at every round.

## Configuration

A TOML file named by `HD_MESHCENTRAL_CONFIG` (`meshcentral.toml` in the working directory by
default); [`meshcentral.example.toml`](meshcentral.example.toml) shows every setting. A setting
the add-on does not know refuses the file, so a misspelt one is never ignored.

| Setting | Meaning |
|---|---|
| `core.url` | The core's base URL. |
| `meshcentral.url` | The address of MeshCentral's domain, `https://` only: `https://<server>/` for the default domain, or `https://<server>/<domain>/`. |
| `meshcentral.public_url` | The address of the same domain as agents' browsers reach it, `https://` only, for the links of the live details (required). |
| `meshcentral.system` | The system's name as external references name it (default `MeshCentral`). |
| `meshcentral.ca_file` | A file of PEM certificates trusted besides the public roots, such as MeshCentral's root certificate; or `HD_MESHCENTRAL_CA_FILE`, not both. |
| `meshcentral.timeout_seconds` | How long each step of a session with MeshCentral may take (default 30). |
| `sync.interval_minutes` | Minutes between two rounds, besides the one at startup (default 5). |
| `addon.listen` | Where the add-on answers the core's reads of live details and asset states (default `127.0.0.1:8092`). |
| `assets.default_kind` | The asset kind of a device no rule matches, one of the help desk's list (required). |
| `[[assets.kinds]]` | The rules that give a device's asset kind, in order: `os`, `os_description` and `group`, one or more, and `kind` (see *Asset kinds*). |
| `assets.ignored_serials` | Values that are no serial number, besides the fixed ones, compared ignoring case (see *Serial numbers and hardware UUIDs*; default none). |
| `remote_access.enabled` | Whether the add-on offers [remote access](#remote-access) to devices, which needs more rights of its account (default `false`). |
| `remote_access.lifetime_minutes` | How long a link to a device lasts, and with it the session through it, 5 to 480 (default 60); checked also while remote access is off. |

The secrets are not in the file. Each is given in its variable, or read from the file its
`_FILE` variant names (such as a mounted secret), not both; a `.env` file in the working
directory or a parent is read too.

| Variable | Holds |
|---|---|
| `HD_MESHCENTRAL_TOKEN` | The add-on's token on the core, printed by `hd addon add`. |
| `HD_MESHCENTRAL_LOGIN_TOKEN_USER` | The login token's user, `~t:…`. |
| `HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD` | The login token's password. |
| `HD_MESHCENTRAL_EVENT_SECRET` | The add-on's event secret, printed by `hd addon add`, which the core signs its reads of live details and asset states with. |

`HD_MESHCENTRAL_CA_FILE`, not a secret, names the CA file in place of `meshcentral.ca_file`, for an
install that mounts the certificate where it chooses; the add-on refuses to start with both.

`HD_MESHCENTRAL_LOG` sets what it logs (a `tracing` filter, default `info`).

## Checking the connection

`hd-meshcentral check` says whether the add-on gets into MeshCentral, which device groups its
account sees, and who covers each name, from the customers' external references; it writes
nothing. In an install it runs with the add-on's configuration and secrets as the install gives
them:

- **On Kubernetes**, in the add-on's pod, which must be running: a configuration the add-on
  refuses at startup shows in its log (`kubectl -n helpdesk logs deploy/hd-meshcentral`) instead.
- **With Compose**, in a container of its own that `run` creates with the service's files and
  removes afterwards, even while the add-on is stopped.

```sh
hd-meshcentral check                                                    # on its own
kubectl -n helpdesk exec deploy/hd-meshcentral -- hd-meshcentral check  # Kubernetes
docker compose run --rm meshcentral check                               # Compose
```

```text
The add-on gets into MeshCentral at https://meshcentral.example.com/ as hd-addon.
Its account sees 4 device groups, listed as 3 names of the system MeshCentral:
- "Brightfield offices": covered by Brightfield.
- "Lab": not covered: no customer has it.
- "Shared", the name of 2 device groups: covered by Harbor Lane; their devices are conflicts, neither imported nor updated, until the groups have different names.
```

When its account has more rights than it needs, it lists them after the first line: beyond Device
Details, or with remote access on beyond Device Details, Remote Control and Guest Sharing. When it does
not get in, it says why and what to fix, and exits with an error: MeshCentral unreachable, a
certificate it does not trust, the login token refused (`noauth` for a wrong, revoked or expired
one), or a domain it does not work on.

## Development

The add-on's ignored tests run against the test MeshCentral of the root `compose.yaml` (the
profile `meshcentral`) and the real core; [docs/development.md](../../docs/development.md) says
how to start it and copy its root certificate out:

```sh
cargo build -p hd-core
HD_TEST_MESHCENTRAL_CA_FILE=target/meshcentral-root.pem \
  cargo test -p hd-meshcentral -- --include-ignored
```

They reach MeshCentral at `HD_TEST_MESHCENTRAL_URL` (default `https://127.0.0.1:55443`) as its
administrator `admin` (`HD_TEST_MESHCENTRAL_ADMIN_PASSWORD`, default the one of `compose.yaml`), and
the database server at `DATABASE_URL`. Each test makes its own account, login token, device groups
and agentless devices, named after a prefix of its own, and removes them; the tests of serial
numbers and hardware UUIDs link their account to the device group of the seeded devices with an
agent (`dev/meshcentral/seed.jq`), which only `compose.yaml` adds, and leave it as it is. The
tests of a covered group the add-on no longer sees remove their account's link to a group of their
own, or delete it, never a seeded one. The wait for a device's system info is tested at chosen
times, the seeded device first connected on 1 January 2026.
The tests of the domains the add-on refuses use the domains `paged`, `keyed` and `twofactor` of the
test MeshCentral. Only one test tries a wrong login token: MeshCentral blocks an address after ten
failed logins in ten minutes. The waits after a refusal and the network backoff are tested without
MeshCentral, on the add-on's schedule alone. The tests of live details serve them on a port of their
own, where the core asks for them, and one cuts the add-on's connection to MeshCentral through a
forwarder of its own. Since no device of the test MeshCentral is ever online, the online state and
MeshCentral's `nodeconnect` and `changenode` events are tested without it, on answers shaped as
MeshCentral 1.3.2 gives them. The test of remote access makes a real share of a seeded device,
which MeshCentral makes whether or not the device is online, after a `nodeconnect` event shaped
as MeshCentral's marks it online in the add-on's cache; it opens the share's page, not a session,
and removes the share. The tests of asset states read the asset list through the real core: one
counts the connections through the forwarder, which no read adds to, and one marks a seeded device
online as the test of remote access does; the summary's durations are tested without MeshCentral,
at chosen times.
