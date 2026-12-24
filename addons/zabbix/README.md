# Zabbix add-on

The Zabbix add-on brings the hosts a Zabbix monitors into the help desk's catalog: the hosts of
the host groups a customer has as [external references](../../GLOSSARY.md#organizations-and-people)
become that customer's assets, with the add-on as their source
([ADR 0002](../../docs/adr/0002-core-owns-the-asset-catalog.md)), and agents see the live details
of those hosts beside their assets and their [asset states](#asset-states) in the asset list. It
talks to Zabbix 7.0 LTS or later through
`api_jsonrpc.php`, with an API token sent in `Authorization: Bearer`.

Zabbix sends its alerts to the add-on's [webhook](#alerts), through the media type shipped here,
and the [rules for alerts](#alert-rules) decide which open a ticket
([ADR 0010](../../docs/adr/0010-monitoring-add-ons-open-tickets-by-explicit-rules.md)); the
[`check` command](#checking-an-alert-against-the-rules) tells which rule an alert meets. What
agents do to the tickets of problems goes [back to Zabbix](#back-to-zabbix). The
[reconciliation](#reconciliation) catches up with what the webhook missed, and the
[safety limit](#safety-limit) stops a flood of tickets.

## What it does

At startup and every few minutes (`sync.interval_minutes`) the add-on:

1. sends Zabbix's host groups to the core as the
   [**name list**](../../GLOSSARY.md#organizations-and-people) of its system (`zabbix.system`,
   `Zabbix` by default), nested as Zabbix nests them by name: `Brightfield/Offices` is nested in
   `Brightfield`. A group whose parent does not exist, such as `Brightfield/Docks/Crane` without
   `Brightfield/Docks`, is nested in the nearest one that does. Two groups whose names differ only
   in case are listed once, as the first in name order. Agents who manage customers then pick a
   customer's external references from that list, on the customer's page;
2. reads the hosts of the groups that customers cover. A group a customer has covers the groups
   nested in it, unless one of them is another customer's, which then covers it and the groups
   nested in it ([domain rules](../../docs/domain-rules.md#add-ons)). Each host covered by one
   customer becomes an asset of that customer:
   - name: the host's visible name;
   - kind, its [asset kind](../../GLOSSARY.md#what-tickets-refer-to): from the first mapping of
     `assets.kinds` that matches one of the host's tags, one of the templates linked to the host
     itself (`selectParentTemplates`; a template that one of those templates links does not
     count) or the [operating system it reports](#asset-kind-by-operating-system), else
     `assets.default_kind`;
   - serial number: the inventory's `serialno_a`, when the inventory is on and has one;
   - hardware UUID: the latest value of the first of the host's items of
     `assets.hardware_uuid_items` that has one, by default the WMI query that Zabbix's agent on
     Windows answers ([Hardware UUID](#hardware-uuid));
   - no site, and no holder: agents give it one;
3. retires the assets of hosts that left Zabbix or that no group of their customer covers any
   more, and reports the hosts whose groups are covered by two customers, as
   [conflicts](../../GLOSSARY.md#organizations-and-people) with a sentence in English and
   Italian. A customer with a host group the add-on no longer sees keeps all its assets
   meanwhile (see below).

Every host of those groups counts, disabled ones included, and so do hosts that discovery
created: they come and go with discovery, and so do their assets. Renamed, given another serial
number, hardware UUID, tag, template or operating system, a host updates its asset at the next
round.

The asset's reference combines the host's id and the customer's (`10084@<customer id>`), since a
reference names one asset of one customer for good: a host that moves to another customer's
groups retires its asset at the old customer and becomes a new asset of the new one.

- A host no external reference covers is not imported, and is no conflict: its groups show among
  the names no customer covers, in the add-on's state.
- A host in a group an offboarded customer has, or in one nested in it, is imported for nobody,
  even inside an active customer's group; one also in an active customer's group is a conflict.
- A host in conflict is neither imported nor updated: an asset it already has stays as it is,
  holder included, and is updated again once the host is in the groups of one customer.
- When the customer already has an asset with the host's hardware UUID, else its serial number,
  else its name, entered by hand or supplied by another add-on, the core records a link proposal
  instead of a second asset, and the add-on carries on; an asset whose hardware UUID differs from
  the host's is another machine, and is never proposed
  ([link proposals](../../sdk/README.md#link-proposals)). Once agents accept it, or link by hand
  the host's own asset into the one it is, for a pair no key matched
  ([linked add-ons](../../sdk/README.md#linked-add-ons)), the add-on leaves that asset as it is,
  whatever its name, and unlinks itself when the host leaves Zabbix or its customer, or
  when the asset's source (an agent, for one entered by hand) retires it; the host then becomes
  an asset of the add-on's own at the next round.
- A host group that a customer has as an external reference itself and that the add-on's Zabbix
  user no longer reads, because it was deleted or the user lost its *Read* permission on it, is
  reported as a conflict, in English and Italian: the group is no longer visible, and if it was
  deleted its external reference should be removed. Zabbix answers the same in both cases, so
  the add-on cannot tell them apart, and since it does not know which group each asset came
  from, it retires none of that customer's assets meanwhile, holders and all, while it still
  supplies and updates the hosts it sees. A host deleted meanwhile from another group of the same
  customer is retired only then. Once the permission is back the group is seen again; once agents
  remove the external reference, the next round retires what left Zabbix as usual
  ([ADR 0011](../../docs/adr/0011-an-add-on-leaves-alone-what-it-no-longer-sees.md)).
- Renaming a host group a customer has works the same way: the old name is no longer seen and is
  reported, and the new one shows among the names no customer covers. Once an agent picks the new
  name for the customer, the add-on supplies the same assets, holders included, and once the old
  external reference is removed the conflict goes.
- Nothing is retired in a round where Zabbix or the core did not answer every read; the next
  round tries again.

## Hardware UUID

A computer's hardware UUID is the system UUID its firmware reports (SMBIOS), which stays the same
when it is renamed or reinstalled, and which MeshCentral's agent reports too: with it, the core
proposes the host Zabbix monitors as `PC-FRONTDESK` and the device MeshCentral reaches as
`WIN-3K2F8QJ1` as one asset. Zabbix keeps none of its own, so the add-on reads it from items of the
host: those whose keys `assets.hardware_uuid_items` lists, tried in order, by default

```text
wmi.get[root\cimv2,"select UUID from Win32_ComputerSystemProduct"]
```

Each round reads the latest value of those items for all the hosts it supplies, in one call to
`item.get`, which [its user's role](#its-user-in-zabbix) already allows, and supplies the first
value it finds as Zabbix has it, trimmed: the core keeps a hardware UUID in one form whatever its
case or braces, and stores a placeholder or a value that is no UUID as none, so the add-on filters
nothing. A host without any of the items is supplied without a hardware UUID, and is matched by
serial number and name as before. A host whose items have no value, none yet or none within
Zabbix's *Max history display period* (see below), keeps the hardware UUID the add-on supplied
before, if any. A round where Zabbix does not answer that call stops before supplying anything,
as when it does not answer `host.get`, since an asset supplied without its hardware UUID loses
it. `hardware_uuid_items = []` reads none, and makes no call.

**On Windows**, add the item to a template linked to your Windows hosts (*Data collection →
Templates*, the template, *Items*, *Create item*):

- *Type*: *Zabbix agent*, or *Zabbix agent (active)* for hosts that send their values themselves;
- *Key*: the default above, as it is;
- *Type of information*: *Text*;
- *Update interval*: long, the UUID changing only with the motherboard, but well within Zabbix's
  *Max history display period* (*Administration → General → GUI*, 24 hours by default), such as
  `1h`: Zabbix's API answers an item's latest value only while it is within that period, so with
  an interval of one day the value drops out before the next one comes, and the rounds read it
  only part of the time. Meanwhile, as while a computer is switched off for longer than the
  period, the asset keeps the hardware UUID supplied before. The period can be raised to a week;
- *History storage period*: anything but *Do not store*, such as `7d`: an item that keeps no
  history has no latest value either.

Before relying on it, compare on one Windows machine the item's value (*Monitoring → Latest data*)
with the UUID MeshCentral shows for the same device: they must be equal, whatever their case.

**On Linux**, the agent reads the UUID only from `/sys/class/dmi/id/product_uuid`, which only
root may read, while Zabbix's agent runs as its own user: an item such as
`vfs.file.contents[/sys/class/dmi/id/product_uuid]` gets no value unless the agent is allowed to
read that file. Most Linux hosts therefore have no hardware UUID, and are matched by serial number
and name. Where the agent can read it, list its key after the Windows one.

After upgrading, the hosts supplied before get their hardware UUID at the first round once their
item has a value. Only the source of an asset gives it a hardware UUID: the add-on supplies nothing
for an asset it is linked to.

## Asset kind by operating system

A mapping of `assets.kinds` with `os_contains` matches a host whose operating system contains its
text, ignoring case. Mappings keep their order, so `os_contains = "Server"` before a mapping by
the template `Windows by Zabbix agent` makes Windows servers servers and the other Windows hosts
desktops, with no tag in Zabbix. The operating system a host reports is

1. the latest value of its enabled item `system.sw.os`, which Zabbix's agent answers on Windows,
   such as `Windows Server 2025 Standard 24H2 build 26100.4061` or
   `Windows 11 Pro 23H2 build 22631.5335`, and on Linux;
2. else its inventory's OS, when the host's inventory is automatic and an enabled item fills the
   OS (the item's *Populates host inventory field*). An OS typed by hand, or with the inventory
   manual, never counts.

A host with neither matches no mapping by operating system. A host with either that holds no value
now, none yet or the item's latest value older than Zabbix's *Max history display period* (see
[Hardware UUID](#hardware-uuid)), as for a computer switched off over a weekend, keeps the kind the
add-on supplied before, unless a mapping before the one by operating system matches it, rather than
taking the next mapping's kind meanwhile; a host the add-on supplied nothing for yet takes the next
mapping's kind until it reports one.

Only when a mapping has `os_contains` does each round read the operating systems, in two calls to
`item.get` for all the hosts, which [its user's role](#its-user-in-zabbix) must then allow; a round
where Zabbix does not answer them stops before supplying anything, as for the hardware UUID. Which
mapping gave a host its kind is not logged: `hd-zabbix check` tells which rule an alert meets, not
which mapping a host matches.

## Live details

When agents look at the asset of a host, one it supplied or one it is linked to, the core asks the
add-on for the asset's live details (`GET /assets/{reference}`, on `addon.listen`), and the add-on
asks Zabbix then. They are the host's open problems, its measures (CPU, memory, file systems) and
when it started, which the core formats in each agent's language, and text fields. Labels,
problems' severities and the host's availability are in English and Italian, which agents read in
their language; problems' names and the other text values are as Zabbix has them.

**Problems.** The host's open problems, leaving out suppressed ones and symptoms, as Zabbix's
problem view does by default, the worst first and, of one severity, the latest first: each by its
name (the event's name, as Zabbix's problem view shows it), with its severity by Zabbix's default
names in English and Italian, as Zabbix's frontend words them in each (`Not classified`,
`Information`, `Warning`, `Average`, `High`, `Disaster`; *Non classificato*, *Informazioni*,
*Bassa*, *Media*, *Alta*, *Disastro*), which agents read in their language, since when, and a link
to the event in Zabbix (`tr_events.php`). Names a help desk gave its severities in Zabbix are not
read, and a problem whose severity is none of the six has none. A High or Disaster problem is
shown as a problem, any other as a warning. Up to 20 are listed, with how many are open when there
are more; a name longer than 300 characters is cut.

**Measures and times.** Recognised by the keys of the items of Zabbix's official templates, for the
agent and for SNMP, with no tag to add in Zabbix:

| Shown as | Items | Standard measure |
|---|---|---|
| CPU (*CPU*), a percentage | `system.cpu.util`, else the average of the CPUs' `system.cpu.util[snmp,<cpu>]` | `cpu` |
| Memory (*Memoria*), a percentage, else a bar of the bytes used out of the total | `vm.memory.util` (Linux's template of Zabbix 6.0 names it `vm.memory.utilization`, which an upgrade keeps until the template is imported again), else `vm.memory.util[snmp]`; else, as FreeBSD's template gives no percentage, `vm.memory.size[total]` less `vm.memory.size[available]`, or `vm.memory.size[used]`, out of `vm.memory.size[total]` | `memory` |
| Volume `<file system>` (*Volume*), one per file system | `vfs.fs.dependent.size[<fs>,pused]` or `vfs.fs.size[<fs>,pused]` (the agent's), and `vfs.fs.pused[<index>]` (SNMP's), named by the item's `filesystem` tag; with the size, from the item with `total` in place of `pused` or `vfs.fs.total[…]` of the same file system, as a bar of the bytes used out of the size, else as a percentage | `volume:<fs>` |
| Started (*Avviato*), how long ago | `system.boottime` when above 0, else the time of the latest value of `system.uptime` less the uptime, else of `system.hw.uptime[…]`, then `system.net.uptime[…]` (SNMP's) | `boot` |

An item's `component` tag confirms its key: one tagged as another component (`cpu`, `memory`,
`storage` are those of these measures) is not taken for it, while one without the tag is taken by
its key. The bar of a volume is filled as Zabbix's percentage used, which its triggers judge, so the
bytes used it shows are that share of the size. Windows over SNMP names a volume with its label and
serial number, as `C:\ Label:System  Serial Number 6a3d2f1c`, and Zabbix writes that name into the
names of its problems too: the labels and serial numbers of volumes never leave the add-on, the
volume being `C:` and its problem's name reading `FS [C:\]: Space is low`. A drive's root is the
volume `C:`, while a folder a volume is mounted in, as `C:\mnt\data\`, is a volume of its own. A
measure is a **problem** when the trigger of an open High or Disaster problem uses one of its items,
a **warning** when the trigger of another open problem does, and has no state of its own otherwise;
its time is that of its item's latest value, or a later one for an item whose values Zabbix keeps
only when they change (below), of the oldest for the average of the CPUs and for a volume with its
size, which agents see once it is older than 15 minutes. Disabled items, items Zabbix does not
support, and items without a value or whose value is no number are left out. Up to
30 measures are sent, CPU, memory, the volumes by name, then those of the
[table of items](#items-of-other-templates); when they do not all fit, those of open problems are
kept first, a problem's before a warning's; of the others, the table's that are no standard measure
are left out first, from the last, then the volumes, from the last by name. Up to 10 times are
sent, the boot first.

Other templates, such as a NAS's with keys of its own, give none of these, unless the
[table of items](#items-of-other-templates) says what their items are; FreeBSD's, for one, gives the
share of each CPU mode but no utilization, so it shows no CPU, and Windows over SNMP the use of
each memory pool rather than one, so it shows no memory.

The contract's limits count characters, while the whole answer must stay within 64 KiB: texts at
their longest, written in characters of several bytes, may not fit together. Then the least useful
are left out until they do: the table's text fields and the inventory's first, from the last, then
the measures other than CPU and memory, as when they are more than 30, then the problems, from the
least bad, with how many are open.

**Text fields.**

| Field | Value |
|---|---|
| Availability (*Disponibilità*) | `Available`, `Partly available`, `Not available`, `Unknown`, or `Disabled` for a host Zabbix does not monitor (*Disponibile*, *Parzialmente disponibile*, *Non disponibile*, *Sconosciuto*, *Disabilitato*, the Italian as Zabbix's frontend words it, which has no words of its own for partly available); see below. |
| Main interface (*Interfaccia principale*) | The IP or DNS name Zabbix connects through, of the default interface of the agent, else SNMP, JMX or IPMI, as Zabbix's host list picks it; none without interfaces. |
| The table's text fields | Each item a [row](#items-of-other-templates) with `as = "text"` matches, in the rows' order, the one giving `os` first, before the inventory's fields. |
| Inventory fields | Each field of the host's inventory that an enabled item fills (the item's *Populates host inventory field*), when the inventory is automatic, by the name Zabbix's frontend gives the field in English and in Italian and in Zabbix's order, such as OS, Hardware, Software or Vendor (*Fornitore*); see below. The OS is the standard measure `os`, and is left out when a row of the table gives `os`. |

Only what came from the device is shown of the inventory: a field typed by hand, or copied from
another host, may say anything, so no field that no item fills is shown, nor any field of an
inventory that is manual or off. Nor are the serial numbers, which go to the catalog
([What it does](#what-it-does)), the MAC addresses, and the contact person and points of contact,
which are a person's details rather than the device's, even when an item fills them. A field typed
by hand before an item first reported keeps the typed value until the item's first value
overwrites it. A value longer than 500 characters is cut, and the table's and the inventory's
fields stop where 20 fields are reached: the contract allows 40, but a core older than problems and
measures reads at most 20.

CPU, memory, volumes, boot and OS are standard measures
([ADR 0018](../../docs/adr/0018-live-details-carry-typed-values-and-one-add-on-speaks-for-each-standard-measure.md)):
when another add-on of the asset gives one of them too, such as MeshCentral, agents see the value
of the add-on that comes first in the order of add-ons for live details (*Administration →
Add-ons*), and the other's only when the first does not answer or does not give it, or when the
first's was read more than 15 minutes ago and the other's within the last 15 minutes.

**Values kept only when they change.** Zabbix dates an item's value by when it last kept one. An
item whose preprocessing discards a value unchanged since the last one kept, until a heartbeat has
passed (*Discard unchanged with heartbeat*), as templates do for a host's boot time, its operating
system or a volume's size, keeps a value that does not change only once per heartbeat: it would
look older than 15 minutes while it is still true, and give way to another add-on's value of the
same standard measure. The add-on reads each item's preprocessing and update interval with its
value, and gives such a value as of the latest instant it can vouch for it: when the host's items
last received a value, but never more than the heartbeat and the item's update interval after the
value was kept, since Zabbix keeps an unchanged value again at the item's first poll after the
heartbeat has passed, which comes within one interval. An interval given by a user macro, one with
flexible or scheduling intervals, and an item that does not poll on its own, such as a dependent
item, leave the cap at the heartbeat alone. When the host's values stop coming, such a value ages
from when the last one came. What tells when they last came is the newest value of the items the
live details read, of any type but those whose values Zabbix's server makes itself, calculated and
internal items, which may keep coming when the host's do not. A heartbeat given by a user macro,
which Zabbix's API does not resolve, leaves the value as of when it was kept, as does *Discard
unchanged* without a heartbeat, after which an unchanged value is never kept again.

**Upgrading from 0.11.0 or earlier**, the availability comes in English and Italian, which a core
of 0.11.0 or earlier does not read: it shows the host's live details as unavailable. Upgrade the
core and the add-on together, as the chart and Compose do. Values kept only when they change, such
as when the host started, no longer give way to another add-on's while Zabbix still vouches for
them.

**Upgrading from 0.10.0 or earlier**, the OS field was the inventory's OS whatever filled it, and no
other field of the inventory was shown: a host whose inventory is manual, or whose OS no item
fills, no longer shows its OS. To show it, set the host's inventory to *Automatic*
(*Data collection → Hosts*, the host, *Inventory*) and have an item populate the field. The fields
*Open problems* (*Problemi aperti*) and *Highest severity* (*Gravità massima*) are gone: the
problems are listed by name instead, and the asset list's summary still counts them. A core older
than this add-on leaves the problems and measures out and shows neither: upgrade the core and the
add-on together, as the chart and Compose do. Problems' severities now come in English and
Italian, which agents read in their language, and the summary's Italian words are Zabbix's own
(*gravità Bassa*, no longer *gravità Avviso*).

The state is **problem** when the host is not available or has an open High or Disaster problem,
**warning** when it has other open problems or its availability is anything but available, and
**ok** otherwise.

Zabbix 7.0 keeps availability per interface, and for the agent's active checks; its host list
shows a colour per interface type, counting the interfaces that an enabled item uses (all of them
when no item uses any), with the active checks counted with the agent's when the host has an
enabled one. The add-on applies the same rule to all of them together: available when all are
available, not available when all are not available, partly available when some are not available
and the others are available or unknown, and unknown otherwise or when there are none.

The links open the host's page in Zabbix (*Inventory → Hosts*, `hostinventories.php`, with links
to its latest data, graphs and configuration) and its open problems (*Monitoring → Problems* for
the host), on `zabbix.frontend_url`. Agents open them as their own Zabbix user, whose role must
allow those pages and who must be able to read the host; the configuration page also needs write
access, which is why the host link is not it.

The core waits 2 seconds: the add-on asks Zabbix its five questions at once (`host.get`,
`problem.get`, and `item.get` for the items that count for availability, for those that fill the
inventory, and for those of the measures and of the table's rows, looked for by the beginnings of
their keys with their types, preprocessing, tags and the triggers that use them, and with their
names when the table has rows) and gives up after 1.5 seconds, answering with an error, so
that the agents see the details as unavailable in time; so it does when Zabbix refuses any of them.
Each read is answered on its own, beside the rounds of the catalog: one waiting for Zabbix holds up
nothing else. A host Zabbix does not have, or that the add-on's user cannot read, has no live
details. The methods are those [its user in Zabbix](#its-user-in-zabbix) already needs.

The contract advises answering from what an add-on already knows; this add-on asks Zabbix on each
read instead, so that agents see a host as it is now rather than as it was at the last round, as
issue #117 asks, with a deadline short enough for the core. Each asset an agent's page shows costs
five calls to Zabbix, and the core reads 8 assets of an add-on at a time within its 2 seconds: on
a page with many assets, or with a slow Zabbix, the last ones may show their details as
unavailable.

## Items of other templates

Templates other than Zabbix's official ones, such as a NAS's community template, have keys of
their own, which the add-on does not know. The table `[[live_details.items]]` of the configuration
says what their items are: each row an item key and how its value is shown, as a measure, a time or
a text field. For a NAS with the QNAP community template, whose items give the CPU usage, the free
share of each volume, temperatures, fan speeds, the disks' health and the uptime:

```toml
[[live_details.items]]
key = "SystemCPU-UsageEX"
as = "measure"
unit = "percent"
measure = "cpu"
label = { en = "CPU", it = "CPU" }

[[live_details.items]]
key = "SysVolumePFreeSizeEX[*]"
as = "measure"
unit = "percent"
complement = true
label = { en = "Volume $1 used", it = "Volume $1 usato" }

[[live_details.items]]
key = "HdTemperatureEX[*]"
as = "measure"
unit = "celsius"
label = { en = "Disk $1 temperature", it = "Temperatura disco $1" }

[[live_details.items]]
key = "HdSmartInfoEX[*]"
as = "text"
label = { en = "Disk $1 health", it = "Salute disco $1" }

[[live_details.items]]
key = "sysUptime"
as = "time"
unit = "uptime"
measure = "boot"
label = { en = "Started", it = "Avviato" }
```

The host then shows its CPU usage as its CPU, each volume's free share as the share used, *Volume 1
used 57 %*, each disk's temperature, each disk's health as text, and when it started.
[`zabbix.example.toml`](zabbix.example.toml) has these rows and a few more.

| Setting | Meaning |
|---|---|
| `key` | The item's key as Zabbix has it, case included, with `*` for any value of a whole parameter: `HdTemperatureEX[*]` matches `HdTemperatureEX[1]` and `HdTemperatureEX[2]`, not `HdTemperatureEX[1,2]`. Required, one row per key. |
| `as` | `measure`, a number; `time`, when the host started; or `text`, the value as it is. Required. |
| `unit` | For a measure, required: `percent`, `bytes` (shown in base 1024, as Zabbix does), `bits_per_second`, `celsius`, `rpm`, which the help desk formats in each agent's language, or a text of 20 characters at most shown after the value, such as `IOPS`. For a time, required: `uptime`, the seconds since the host started (an SNMP uptime in hundredths of a second needs Zabbix's preprocessing to make it seconds), or `unixtime`, when it started as a Unix time. A text has none. |
| `complement` | For a measure in `percent`, or with a `max_key`: shows 100, or the maximum, less the value, so that a free share or free bytes read as used. `false` by default. |
| `max_key` | For a measure not in `percent`: the item that gives its maximum, such as a volume's size, which makes the measure a bar; each `*` stands for the value the key's `*` at its place matched, so `SysVolumeTotalSizeEX[*]` is the size of the volume of `SysVolumeFreeSizeEX[*]`. |
| `label` | A text, the same in English and Italian, or `{ en = "…", it = "…" }`, 100 characters at most; `$1` to `$9` stand for the item key's parameters, and with a `*` in the key the label must name it, so that the items are told apart. Without one, the item's name in Zabbix, its user macros resolved. |
| `measure` | The [standard measure](#live-details) the value is: `cpu` (in `percent`), `memory` or `volume:<name>` (in `percent` or `bytes`) for a measure, `boot` for a time, `os` for a text; with a `*` in the key, only `volume:` naming the parameter, as `volume:$1`. It takes the place of the one Zabbix's own keys give the host, and only another add-on speaks for it instead: one that comes first in the order of add-ons, or a later one whose value is current while this one was read more than 15 minutes ago. |

The rows come before Zabbix's own keys: an item a row matches is shown as the row says and as
nothing else, and a standard measure a row gives takes the place of the one the keys would give,
when the row's item has a value; without one, the keys' is shown. The rows are read in their order,
and the items of a row with `*` by their parameters, numbers by their value: of two rows giving one
standard measure, the first's value is shown. A measure's or a time's item whose value is no finite
number, such as `GOOD`, and an item without a value are left out; a text longer than 500 characters
is cut. A value is as of when Zabbix received it, or later for an item whose values Zabbix keeps
only when they change ([Live details](#live-details)), a bar as of the older of its two items, and
is a problem or a warning when an open problem's trigger uses its item, or its maximum's, as the
standard measures are. A row's items are asked of Zabbix with the others, by the beginnings of their
keys, and so are the items of `max_key`. An item that fills one of the inventory's fields the
live details leave out, a serial number, a MAC address or a person's details (its *Populates host
inventory field*), is never shown by a row, as those fields are not. Labels and parameters are
shown without the labels and serial numbers Windows over SNMP names its volumes with; any other
text's value is shown as Zabbix has it, so a row should not show an item whose value is a serial
number or other data that should stay in Zabbix and that fills no such field.

A row that does not fit, such as an unknown setting, a missing unit or a `complement` on a
temperature, stops the add-on at start with a sentence naming the row by its number and its key.

## Asset states

The asset list shows each asset's [asset state](../../GLOSSARY.md#what-tickets-refer-to), which
the core reads from every add-on at once (`GET <url>/assets`, see the
[add-on contract](../../sdk/README.md#asset-states-core-to-add-on)). The add-on answers with an
entry for each host whose asset the latest round supplied, or linked to an asset the customer had:

| What | Says |
|---|---|
| State | As in the host's [live details](#live-details), from the same reads and by the same rule. |
| Summary | *not available* (*non disponibile*) for a host that is not available; else, with problems open, how many and the highest severity, such as *2 problems, severity High* (*2 problemi, gravità Alta*), the severity in Italian as Zabbix's frontend words it, and as the problems give it: *Non classificato*, *Informazioni*, *Bassa*, *Media*, *Alta* or *Disastro*; else *no problems* (*nessun problema*) for an available host, and its availability for one that is not wholly available, which is why its state is a warning: *partly available*, *availability unknown* or *disabled* (*parzialmente disponibile*, *disponibilità sconosciuta*, *disabilitato*). |
| Remote access | None: the add-on offers no remote access. |

The add-on asks Zabbix for all those hosts at once, never one by one: `host.get`, `item.get` and
`problem.get` together, each with the ids of every host, then `event.get` for the hosts of the
problems' triggers, so that a problem of a trigger on several hosts counts for each of them, as in
their live details. That is four calls however many hosts there are, three without problems, and
it gives up after 4.5 seconds, within the core's 5. The core keeps the answer 30 seconds, so while
agents look at the list each replica of the core asks at most once in that time. The methods are
those [its user in Zabbix](#its-user-in-zabbix) already needs.

Until a round has read Zabbix's hosts, the add-on answers no entries, which agents see as *no
answer* from Zabbix: what it does not know is not shown as fine. The same goes when Zabbix does
not answer within the 4.5 seconds, refuses a call or answers what the add-on cannot read: no
entries at all, never some, and the add-on's log says why and, for a refusal, which methods the
role of its user must allow. Shown as no answer too, being left out: a host Zabbix no longer has
since the round, the asset of a host in conflict, whose customer the add-on cannot tell, and the
assets of a customer with a host group the add-on no longer sees, whose hosts the rounds do not
read. Their live details are shown as before.

As for live details, the add-on asks Zabbix rather than answer from what the last round read, so
that the list shows hosts as they are now. `item.get` answers the enabled items of every host that
count for availability: on a Zabbix with many hosts with many items each, the read may take longer
than 4.5 seconds, and their assets then list as no answer. Above the 10,000 assets an answer may
hold, the read fails as a whole, so that none of the add-on's assets gets a state from Zabbix in
the list.

## Installing it

The add-on is the image `ghcr.io/manustars/hd-zabbix`, which each release publishes beside the
core's (`deploy/Dockerfile`, `--target zabbix`); it runs as the user 10001 and reads its
configuration file at `/etc/hd/zabbix.toml` (`HD_ZABBIX_CONFIG`). As for every add-on, it is
[registered on the core](#registering-it-on-the-core) first, which prints its credentials, and
started once they and [its user in Zabbix](#its-user-in-zabbix) are there; Zabbix is then
[set up](#setting-it-up-in-zabbix) to send it the alerts.

Of the add-on's port, Zabbix's server needs only `/webhook`; `/events` and `/assets/…` are for
the core, which reaches them inside the install. The webhook takes no alert without its secret,
which Zabbix sends in a header: expose it over HTTPS, through the reverse proxy in front of the
help desk, at `/webhook` of the help desk's own address, such as
`https://helpdesk.example.com/webhook`, as each install below does.

Without a Zabbix that answers, the add-on starts all the same, saying so in its log, and tries
again at each round; it stops at startup only for a configuration file or a secret that does not
fit.

### On Kubernetes

The chart's values `zabbix.*` ([docs/deploy.md](../../docs/deploy.md#the-zabbix-add-on)). Its
configuration file is `zabbix.config`, without the sections `[core]`, `[addon]` and `[webhook]`,
which the chart writes; its secrets come from an existing Secret; the core reaches it at the
Service `hd-zabbix`, port 8091.

`zabbix.ingress.enabled` adds an Ingress with the path `/webhook` alone of `ingress.host` to the
add-on. A Zabbix server inside the cluster reaches it at
`http://hd-zabbix.<namespace>.svc:8091/webhook` instead, and `zabbix.service.type` can make the
Service a load balancer or a node port for one outside, in plain HTTP. With the NetworkPolicies
on, Zabbix's server is among `networkPolicy.zabbix.webhookFrom`, and Zabbix's API is reached at
`networkPolicy.zabbix.apiTo` on `apiPorts` (any address on 443 and 80 by default).

For instance, a Zabbix at `https://zabbix.example.com` whose server and frontend are on
`198.51.100.20`, outside the cluster, with the help desk at `helpdesk.example.com` behind the
chart's Ingress and the NetworkPolicies on:

```yaml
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
    default_kind = "Server"
  ingress:
    enabled: true
networkPolicy:
  enabled: true
  # The ingress controller, which passes /webhook on to the add-on as it passes the rest to the
  # core.
  coreFrom:
    - namespaceSelector:
        matchLabels:
          kubernetes.io/metadata.name: ingress-nginx
  zabbix:
    # Zabbix's API, on its frontend.
    apiTo:
      - ipBlock:
          cidr: 198.51.100.20/32
    apiPorts: [443]
```

### With Compose

The profile `zabbix`, added after the first start
([docs/compose.md](../../docs/compose.md#the-add-ons),
[secrets/README.md](../../deploy/compose/secrets/README.md#the-zabbix-add-ons-secrets-and-configuration)).
Its configuration file is `zabbix.toml` beside `compose.yaml`, made from
[`zabbix.example.toml`](../../deploy/compose/zabbix.example.toml); its secrets are files of
`secrets/`; the core reaches it at `http://zabbix:8091`.

The add-on's port is published on the host's loopback address (`HD_ZABBIX_ADDRESS`,
`HD_ZABBIX_PORT`, 8091), and the proxy passes `/webhook` on to it: Caddy of the profile `https`
does it by itself, and the examples of [reverse-proxy.md](../../deploy/compose/reverse-proxy.md)
have the lines for nginx, Traefik and Caddy.

## Registering it on the core

```sh
hd addon add zabbix --url http://127.0.0.1:8091 \
  --scope directory:read --scope catalog:write --scope names:write --scope conflicts:write \
  --scope tickets:read --scope tickets:write --event ticket.state_changed
```

That is for an add-on run on its own, on the core's machine, at its default address. An install
reaches it at another URL, and runs `hd` in the core's container: register it as
[Deploying the help desk](../../docs/deploy.md#the-zabbix-add-on) gives it on Kubernetes
(`http://hd-zabbix:8091`, the chart's Service, for the release `hd`), and as
[Installing with Compose](../../docs/compose.md#the-zabbix-add-on) gives it with Compose
(`http://zabbix:8091`).

The core prints the token and event secret once, and no command shows them again, so store them
right away; the name, the event and the scopes cannot be changed, and a second
`hd addon add zabbix` is refused (`there is already an add-on called zabbix`).
`hd addon set-url zabbix <url>` changes the URL and `hd addon new-token zabbix` issues a new token
and event secret, as [Registering](../../sdk/README.md#registering) says; below is what
registering the add-on again under another name costs it.

Whatever name it is registered under, agents read it as "Zabbix": the add-on gives the core that
name at every round, which needs no scope ([Display name](../../sdk/README.md#display-name)). Only
one add-on of a core has it: beside another registered as `zabbix` or shown as "Zabbix", switched
off or not, agents read this one by the name it is registered under, and its log warns at every
round.

The scopes are those of the calls the add-on makes ([`sdk/README.md`](../../sdk/README.md)):
`directory:read` reads the customers, their external references and their assets and services;
`names:write` sends the host groups as the name list, `catalog:write` supplies, retires and
unlinks the assets of hosts, `conflicts:write` reports the hosts in conflict, `tickets:read`
finds the tickets of problems by their ticket reference and lists those still open, and
`tickets:write` opens them, adds their notes and resolves them.

`--url` is where the core reaches the add-on's `addon.listen`, for live details, asset states and
the event `ticket.state_changed` (`POST /events`), which tells the add-on that an agent resolved
or closed the ticket of a problem, so that it goes [back to Zabbix](#back-to-zabbix). The core has
no command that adds an event to an add-on registered before: without it, nothing goes back to
Zabbix until the add-on is registered with it. Asset states need no other scope nor event, so an
add-on registered before gives them as it is. `tickets:write` opens, notes and resolves the
tickets of alerts, and
`tickets:read` finds them by their problem and reads, before resolving one, whether an agent has
worked on it. The core has no command that changes the scopes of an add-on registered before
alerts came in: without the two, each alert fails with the core's sentence on the missing scope,
in the add-on's log and in Zabbix's (*Reports → Action log*), until the add-on is registered with
them. The core prints a token and an event secret once: put the token in
`HD_ZABBIX_TOKEN`, or in a file named by `HD_ZABBIX_TOKEN_FILE`, and the event secret, with which
the core signs its reads and its events, in `HD_ZABBIX_EVENT_SECRET` or a file named by
`HD_ZABBIX_EVENT_SECRET_FILE`.

Upgrading from a version without live details, the add-on stops at startup until
`HD_ZABBIX_EVENT_SECRET` is set (`check` does not need it): use the event secret `hd addon add`
printed with the token or, when it was not kept, issue the add-on a new token and event secret
with `hd addon new-token zabbix`, in the order
[Changing the URL or the secrets](../../sdk/README.md#changing-the-url-or-the-secrets) gives: the
add-on keeps its name and its assets.

Registering the add-on again under another name, the way to give it an event or scopes it lacks,
gives the new one none of the old add-on's assets: the old one keeps them as their source, and
each host the new one sends matches its old asset by hardware UUID, serial number or name, so
agents get a link proposal per host to accept. The old one keeps the name "Zabbix" as well, so
choose a name agents recognise, such as `zabbix-alerts`. Disable the old add-on afterwards
(`hd addon disable zabbix`).

## Its user in Zabbix

The add-on reads Zabbix and writes to it as a user of its own, with an API token. Zabbix grants
access to hosts to user groups, on host groups: put the user in a user group (*Users → User
groups*, the tab *Host permissions*) with

- *Read* on the host groups customers have as external references, and the groups nested in
  them: the add-on sees only the groups and hosts its user can read, and acknowledging a problem
  or commenting on it needs no more. Taking *Read* away from a group a customer has as an external
  reference does not retire its hosts' assets: the group is reported as no longer visible, and
  none of the customer's assets is retired until it is visible again or its external reference is
  removed ([What it does](#what-it-does)). Taking it away from a group only nested in one, which
  is no external reference itself, looks to the add-on as if its hosts had left Zabbix, since it
  keeps no record of the groups it saw before: their assets are retired, and lose their holders;
- *Read-write* on the host groups of the problems a rule closes (`close_in_zabbix = true`), since
  Zabbix closes an event only for a user with read-write rights on its trigger;
- *Read* on the template groups (the tab *Template permissions*: the group *Templates*, with
  *Include subgroups*, or the groups of the templates `assets.kinds` names), when a mapping of
  `assets.kinds` names a template: Zabbix shows a host's templates only to a user who may read
  them, and answers as if the host had none otherwise, so the mappings by template match nothing
  and every host takes the next mapping's kind. A round that finds templates in such mappings but
  none on any host logs a warning saying so.

The user's role (*Users → User roles*) must allow, under *Access to actions*, *Acknowledge
problems* and *Add problem comments*, and *Close problems* when a rule closes them; and under
*Access to API*, the API, with these methods when it lists those allowed: `hostgroup.get`,
`host.get`, `item.get`, `problem.get`, `event.get`, `event.acknowledge`, `alert.get`,
`mediatype.get` and `user.get`; `item.get` reads the live details, the asset states, the
[hardware UUID](#hardware-uuid) and the [operating system](#asset-kind-by-operating-system), and
without it the rounds stop unless `assets.hardware_uuid_items` is `[]` and no mapping of
`assets.kinds` has `os_contains`. The add-on also calls `apiinfo.version` and
`user.checkAuthentication`, which every user may call and a role does not list. A role of the
type *User* is enough from Zabbix 7.0.6, which opened `mediatype.get` to it (the acceptance test
runs the add-on with such a role, and *Read* on its host group alone); on an earlier 7.0,
Zabbix refuses that method to such a user, and the add-on then takes every recovery as missed
(see the [reconciliation](#reconciliation)). A Super admin reads every host whatever its groups,
and every alert (see step 4 below).

Make its API token in *Users → API tokens*, *Create API token*, for that user, with no expiry
date or one you renew in time. Zabbix shows the token once, as *Auth token*: put it in
`HD_ZABBIX_API_TOKEN` or in a file named by `HD_ZABBIX_API_TOKEN_FILE` (the key `api-token` of
the chart's Secret, `secrets/zabbix_api_token` with Compose).

## Setting it up in Zabbix

Zabbix sends the alerts to the [webhook](#alerts) through the media type shipped here, an
action and a user with the media:

1. Import the media type: *Alerts → Media types → Import*, the file
   [`zabbix-media-type.yaml`](zabbix-media-type.yaml) of this folder, as it is at the release of
   the add-on you run. Neither the Compose archive nor the chart holds it; download it from that
   release's tag, with the add-on's version in place of `1.2.3`, without the `v` of its tag:

   ```sh
   version=1.2.3
   curl -fLO "https://raw.githubusercontent.com/manustars/appticket/v$version/addons/zabbix/zabbix-media-type.yaml"
   ```

   Zabbix 7.0 or later. It adds the entry *Help desk ticket* to the menu of each event the add-on
   gave a ticket's page to (`{EVENT.TAGS.hd_ticket_url}`); Zabbix shows it only for those. A media
   type imported from an earlier version of the file has no entry: import the file again with
   *Update existing*, then set its parameters again as below.
2. In the media type **Help desk**, set the parameter `url` to the add-on's webhook as the Zabbix
   server reaches it ([installing it](#installing-it)): through the reverse proxy,
   `https://helpdesk.example.com/webhook`; inside a Kubernetes cluster,
   `http://hd-zabbix.helpdesk.svc:8091/webhook`. Run by hand, `addon.listen` must then be an
   address the server reaches (`0.0.0.0:8091` behind a proxy with HTTPS, for one). Set
   `http_proxy` if the server goes through one.
3. Give the webhook's secret to the media type: create the global macro `{$HD_WEBHOOK_SECRET}`
   (*Administration → Macros*) of type *Secret text*, with the content of `webhook.secret_file`.
   The parameter `secret` sends it; a secret written in the parameter itself would work too, but
   it would show to those who can read media types.
4. Give a user the media type as a media (*Users → Users*, the user's tab *Media*), with any
   *Send to*, such as `helpdesk`. That user must be able to read the hosts whose problems it
   receives. Make it the add-on's own user (the one of `HD_ZABBIX_API_TOKEN`), unless that user
   is a Super admin: since Zabbix 7.0.9 any other user reads only the alerts sent to itself, and
   the [reconciliation](#reconciliation) reads the media type's alerts to tell which recoveries the
   webhook received.
5. Create a trigger action (*Alerts → Actions → Trigger actions*) with the conditions that select
   the problems for the help desk, such as their host groups, and:
   - an operation that sends a message to that user through **Help desk** (*Send message*);
   - a recovery operation *Notify all involved*, which sends the recovery to every user the
     problem was sent to;
   - an update operation *Notify all involved*, which sends the updates: acknowledgements,
     comments, changes of severity and closes by hand. Zabbix sends a user none of the updates
     that user made.

   The rules still decide which problems open a ticket; the action only decides which reach the
   add-on.

## Configuration

A TOML file, named by `HD_ZABBIX_CONFIG` (`zabbix.toml` in the working directory by default);
[`zabbix.example.toml`](zabbix.example.toml) has every setting. The asset kinds it names,
`assets.default_kind` and those of `assets.kinds`, are names of the help desk's list, compared
ignoring case: a new help desk starts with Desktop, Laptop, Network device, Printer and Server,
and one whose database was already there keeps its list, to which agents add any other kind under
Administration, Asset kinds. A host of a kind not on the list is refused.

| Setting | Default | Meaning |
|---|---|---|
| `core.url` | required | The core's base URL, such as `https://helpdesk.example.com`. |
| `core.ui_url` | `core.url` | The base URL of the help desk's UI as agents' browsers reach it, for the address of a ticket's page that Zabbix's event menu opens, when the add-on reaches the core at another one; 200 characters at most, so that the address fits in a tag of Zabbix (255). |
| `zabbix.url` | required | The base URL of Zabbix's frontend, such as `https://zabbix.example.com`. |
| `zabbix.system` | `Zabbix` | The system's name as customers' external references name it. |
| `zabbix.timeout_seconds` | 30 | How long a call to Zabbix may take. |
| `sync.interval_minutes` | 5 | Minutes between two reads of the hosts. |
| `assets.default_kind` | required | The asset kind of a host no mapping matches, from the help desk's list. |
| `assets.kinds` | none | Mappings, in order: each a `template` (its visible name), a `tag` (with an optional `value`) or `os_contains` (text the [operating system the host reports](#asset-kind-by-operating-system) contains), and the `kind` it gives; names, values and text compared ignoring case. Mappings by template need [*Read* on the template groups](#its-user-in-zabbix). |
| `assets.hardware_uuid_items` | `wmi.get[root\cimv2,"select UUID from Win32_ComputerSystemProduct"]` | The keys of the items whose latest value is a host's [hardware UUID](#hardware-uuid), tried in order, each as Zabbix has it; `[]` reads none. Written in TOML in single quotes, a literal string, the backslash and the double quotes stay as they are. |
| `alerts.rules` | the default list | The [rules for alerts](#alert-rules), in order. |
| `alerts.safety_limit_tickets` | 20 | The most tickets the alerts open in `alerts.safety_limit_minutes`, before the [safety limit](#safety-limit) stops them. |
| `alerts.safety_limit_minutes` | 5 | The minutes of the safety limit's window. |
| `live_details.items` | none | The [rows that say what the items of other templates are](#items-of-other-templates), in order. |
| `zabbix.frontend_url` | `zabbix.url` | The base URL of Zabbix's frontend as agents' browsers reach it, for the links of the live details, when the add-on reaches Zabbix at another one. |
| `addon.listen` | `127.0.0.1:8091` | Where the add-on answers the core's reads of live details and asset states, receives its events (`/events`) and receives Zabbix's alerts on its [webhook](#alerts) (`/webhook`). |
| `webhook.secret_file` | none | The file holding the webhook's secret, of 16 characters or more, which Zabbix's media type sends; without a `[webhook]` section, the add-on receives no alerts and says so at startup. |
| `webhook.media_type` | `Help desk` | The name of the media type that sends Zabbix's events to the webhook, whose alerts the [reconciliation](#reconciliation) reads. |

A file that does not fit, such as an unknown setting, a mapping with more than one of a template,
a tag and `os_contains`, a blank item key, an invalid rule or an invalid row of
`live_details.items`, stops the add-on with a sentence
naming it. A kind the help
desk does not have is refused by the core for each host it would be given to, and logged.

The secrets come from the environment, also read from a `.env` file in the working directory or a
parent:

| Variable | Meaning |
|---|---|
| `HD_ZABBIX_TOKEN` | The token printed by `hd addon add`. |
| `HD_ZABBIX_TOKEN_FILE` | A file holding `HD_ZABBIX_TOKEN`, such as a mounted secret. |
| `HD_ZABBIX_API_TOKEN` | The Zabbix user's API token. |
| `HD_ZABBIX_API_TOKEN_FILE` | A file holding `HD_ZABBIX_API_TOKEN`. |
| `HD_ZABBIX_EVENT_SECRET` | The event secret printed by `hd addon add`. |
| `HD_ZABBIX_EVENT_SECRET_FILE` | A file holding `HD_ZABBIX_EVENT_SECRET`. |
| `HD_ZABBIX_CONFIG` | The configuration file. |
| `HD_ZABBIX_LOG` | A `tracing` filter (default `info`). |

A secret's file is used with the surrounding whitespace (such as a final newline) removed.
Setting a variable and its `_FILE` together, or naming a missing or empty file, stops the add-on
with a message saying which. The webhook's secret is read the same way from the file
`webhook.secret_file` names (a relative path from the working directory); a missing or empty file,
or a secret shorter than 16 characters, stops the add-on. Make one with, for example,
`openssl rand -hex 32 > webhook-secret`.

## Alerts

Zabbix sends the problems of triggers, their recoveries and their updates to the add-on's webhook
(`POST /webhook` on `addon.listen`), through the webhook media type
[`zabbix-media-type.yaml`](zabbix-media-type.yaml). The add-on acts on each within the request and
answers in less than 20 seconds, within the media type's timeout of 30, which the file sets
(Zabbix allows 1 to 60): a request without the webhook's
secret is refused (401), and one it could not act on, because Zabbix or the core did not answer or
the core refused, is answered 502 with the reason, which Zabbix shows in its action log
(*Reports → Action log*), trying three times in all, 10 seconds apart.

**A problem.** The add-on reads the problem's event from Zabbix (severity, name, tags, operational
data, start, hosts) and the host's groups, finds the customer whose asset the host is, as a round
does, and asks the [rules](#alert-rules). When they say `open`, it opens one ticket, with the
problem's event id as its ticket reference, and answers its number and the address of its page in
the help desk's UI (`core.ui_url`), which Zabbix adds to the problem as the tags `hd_ticket` and
`hd_ticket_url`; the media type's entry in the event's menu, *Help desk ticket 42*, opens that
page:

- for the customer of the host's asset, without a requester, so replies go to the customer's key
  requesters, and linked to that asset;
- with the rule's priority, and its service when the customer uses it; otherwise without, and the
  description says so;
- titled with the host's visible name and the event's name, the one the rules' `trigger_contains`
  is matched against: `SRV-01: Mail queue of SRV-01 is too long`;
- described, in its first note, with the problem's id, the rule that opened it, the severity, the
  start time (UTC), the tags and the operational data.

The same event sent again, by Zabbix trying again or by an escalation step, gets the same ticket.
A host that is not imported (no customer covers its groups, two do, or an offboarded customer does)
opens no ticket, nor does a problem the rules ignore: the add-on logs why. A host the catalog does
not have as an asset yet, such as one added to Zabbix since the last round, gets its ticket
without the asset, and the description says so. A trigger on the items of several hosts opens
the ticket of the first of them, in Zabbix's order, that is an asset of a customer and whose alert
a rule opens.

**A recovery.** The add-on reads the problem from Zabbix again and finds the host and the rule
that open its alert, as for the problem. It adds a note with the time the problem recovered, then
reads the ticket and resolves it as that rule says (`on_recovery`): by default only when no agent
has worked on it, always with `resolve`, never with `note`; and only an open or waiting ticket.
When no rule opens the alert any more, such as after the rules changed, the default decides. When
Zabbix does not answer, the add-on adds nothing and answers 502, so that Zabbix tries again,
rather than guess what the rule would say. The recovery of a problem the add-on itself closed,
[back in Zabbix](#back-to-zabbix) once an agent resolved or closed its ticket, adds no note and
resolves nothing: the agent's change is the ticket's, and a ticket they reopened since stays open.
Telling it apart takes the recovery's event, with its time and who closed the problem: when
Zabbix does not give it, the add-on adds nothing and answers 502 too.

`resolve` is the help desk's explicit choice, rule by rule, to override the default of
[ADR 0010](../../docs/adr/0010-monitoring-add-ons-open-tickets-by-explicit-rules.md), by which the
add-on resolves a ticket by itself only when no agent has worked on it: with `resolve`, the
recovery resolves the ticket even when an agent has.

A problem that reaches the add-on after it has already recovered in Zabbix, such as one Zabbix
sends again after a failure while the problem recovered meanwhile, opens its ticket and is handled
at once as its recovery would be: Zabbix's recovery message came when the add-on had no ticket for
it, and nothing else would note or resolve it. So that a problem recovering while its ticket opens
is not missed either, the add-on reads the problem again once the core has opened the ticket.

**An update.** An update with a message, such as an acknowledgement with a comment, adds a note
with the Zabbix user, what they did and the message:
`Olga Operator (olga) updated the problem in Zabbix (acknowledged and commented): Looking at it`.
Updates without a message, and those of the add-on's own Zabbix user (the one of
`HD_ZABBIX_API_TOKEN`, which the add-on asks Zabbix for once, at the first update with a message),
add none.

A problem without a ticket, because none was opened for it, gets no note on recovery or update.

### Reconciliation

At startup and after each round of `sync.interval_minutes`, when it receives alerts (a `[webhook]`
section), the add-on catches up with what the webhook did not bring it, such as while it was down
or after Zabbix stopped trying:

- It reads the problems of triggers open now on the hosts it imports (`problem.get` on the host
  groups customers cover), leaving out suppressed problems (in a maintenance, or suppressed by
  hand) and symptoms of another problem, for which a trigger action pauses its operations by
  default. Each one that has no ticket and that the rules open gets its ticket, as from the
  webhook, with the problem's event id as its ticket reference, so doing it again opens no second
  one; a problem whose ticket was closed gets none. Zabbix gets no `hd_ticket` tag for those
  tickets: it takes tags only from the webhook's answer.
- It reads from Zabbix the problems of the open or waiting tickets it opened whose problem is not
  open now, and, for those that recovered, the media type's alerts of the recovery
  (`alert.get`): a recovery whose alert Zabbix sent reached the webhook, which handled it, and
  one Zabbix is still sending waits for the next reconciliation. Any other, whose alert failed or
  that has none, is handled now: a note with the time, then resolving as the rule says, as
  Zabbix's recovery message would, whatever changed on the ticket since. Within one run the
  add-on remembers the recoveries it handled, and a recovery the webhook and the reconciliation
  meet at once is handled by one of them, the webhook answering 502 to the other so that Zabbix
  tries again. A resolved ticket is left as it is, and so is one whose problem Zabbix no longer
  has, such as after its host was deleted.

  The add-on does not tell a recovery it handled itself, after a restart, from one nobody
  handled: Zabbix has no sent alert for either. After a restart, a ticket still open or waiting
  whose recovery the webhook never received gets the recovery's note again, and is resolved again
  if its rule says `resolve`. That happens only when Zabbix could not deliver the recovery, such
  as while the add-on was down, or when no action sends recoveries to the webhook. When the
  add-on's Zabbix user cannot read the media type (`webhook.media_type`) or its alerts (step 4
  of [setting it up in Zabbix](#setting-it-up-in-zabbix)), or Zabbix refuses `mediatype.get`,
  `alert.get` or `user.checkAuthentication` to it,
  as a role can, it logs so and handles every recovery it finds in this way; the openings go on.

  A user that is not a Super admin reads only the alerts sent to itself. Having the media is not
  enough: when the action sends its messages to another user, the add-on reads none of them, and
  takes every recovery as missed. The add-on cannot tell that case from one where no recovery was
  sent yet; when it reads not one alert of the media type at all, it says so in its log at each
  reconciliation, the first at startup.

A reconciliation in which Zabbix or the core does not answer its first reads does nothing; a
problem or ticket it cannot act on is logged and tried again at the next one.

### Safety limit

When the add-on would open more than `alerts.safety_limit_tickets` tickets (20 by default) in
`alerts.safety_limit_minutes` minutes (5), counting those of the webhook and of the reconciliation
together, it opens no more
([ADR 0010](../../docs/adr/0010-monitoring-add-ons-open-tickets-by-explicit-rules.md)):

- It opens one urgent ticket for the help desk's own organization (the customer made with
  `hd customer add --help-desk`), the safety ticket, saying how many problems it held back and
  since when. Its ticket reference is the time it stopped, such as
  `safety-limit:2026-11-27T09:00:00Z`, so that it is opened once; a note tells it how many were
  held back whenever a reconciliation finds more.
- Until an agent resolves or closes the safety ticket, the problems the rules open get no ticket:
  the webhook answers them without one, and the reconciliation counts them. A problem that
  already has a ticket still gets its number, and recoveries and updates still add their notes
  and resolve as the rules say.
- The add-on reads the safety ticket by its reference once per reconciliation and once per
  problem of the webhook it would open, and at startup finds the latest one among the tickets it
  opened: restarting it does not end the wait.
- Once the safety ticket is resolved or closed, the add-on counts afresh, and the reconciliation
  opens the tickets of the problems still open that the rules open, under the same limit, at once
  when a problem of the webhook found the wait over. Reaching the limit again opens another
  safety ticket.

At startup the window counts the add-on's tickets of problems, not closed, that changed within
it, as their last change is never before they opened: a restarting add-on opens no more than the
limit, though a ticket opened earlier that an agent changed meanwhile counts too. When the core
has no help desk's own organization, the safety ticket cannot open: the add-on logs it, holds
back the problems all the same, and tries again at each problem and reconciliation.

## Back to Zabbix

When an agent resolves or closes the ticket of a problem, the core tells the add-on
(`ticket.state_changed`, with the ticket's reference, the problem's event id), and the add-on
acknowledges the problem's event in Zabbix with a message naming the ticket and the agent, and
ending with the change's key, the id of the core's event that told it:

```text
Ticket 42 was resolved in the help desk by Marco Bellini; the problem stays open in Zabbix, since its rule does not close it. [help desk change 6f1c2c1e-8d2a-4c4f-9a43-0d5b8f6e2a10]
```

It also closes the problem when two things hold: the rule the problem's alert meets now says so
(`close_in_zabbix = true`), and the problem's trigger allows closing it by hand (*Allow manual
close*, `manual_close`). The message then says the problem is closed, and otherwise why it stays
open: its rule, no rule opening the alert any more (the default does not close), or its trigger.
When Zabbix refuses to close it all the same, such as for a user whose role does not allow
closing problems or who may only read its hosts, the add-on acknowledges it without closing, and
the message gives Zabbix's reason. A problem that has already recovered is acknowledged with the
ticket and the agent only.

Nothing goes back to Zabbix for the add-on's own resolutions, on recovery, for a ticket moving to
another state (open or waiting), nor for a ticket whose reference is no problem's event id, such
as one the add-on opens about itself. A problem Zabbix no longer has, such as one its housekeeper
removed, is left alone. Zabbix sends the acknowledgement back to the webhook as an update of the
add-on's own user, and the close as a recovery the add-on made: neither adds to the ticket.

The add-on acts on the event within the core's request, taking 8 seconds at most, less than the
10 the core waits. This departs from the contract's advice ([`sdk/README.md`](../../sdk/README.md))
to answer at once and do the work in the background, on purpose: an event the add-on could not
act on, because Zabbix or the core did not answer, is answered with a failure, and the core
delivers it again, from 30 seconds to an hour apart, twelve times in all, so the add-on keeps no
queue of its own and loses nothing when it restarts. The core delivers one event at a time, so a
slow Zabbix holds the next event up to those 8 seconds. A change is acknowledged once: before
acknowledging, the add-on looks for the change's key among its own user's acknowledgements of the
problem, so an event the core delivers again after the add-on acted on it, such as after an
answer that came too late, adds none, whatever the problem became since.

Problems opened before the add-on answered `hd_ticket_url` (before this version) do not have the
tag, so their events show no menu entry; Zabbix takes tags only from the webhook's answer.

## Alert rules

What an alert does is decided by the rules of `[[alerts.rules]]`
([ADR 0010](../../docs/adr/0010-monitoring-add-ons-open-tickets-by-explicit-rules.md)): an ordered
list where the **first rule that matches decides**. A rule matches when all its conditions hold; a
condition left out matches anything, so a rule without conditions matches every alert.

| Condition | Holds when |
|---|---|
| `min_severity` | The alert's severity is this one or higher: `not classified`, `information`, `warning`, `average`, `high` or `disaster`. |
| `customer` | The host is an asset of this customer, by name. A host no customer covers, or two do, has no customer. |
| `host_group` | One of the host's groups is this one or nested in it by name: `Brightfield` holds for `Brightfield/Offices/Floor 2`, not for `Brightfield East`. |
| `tags` | Each of these tags is among the alert's: `{ tag = "service", value = "mail" }`, or `{ tag = "scope" }` for any value. |
| `trigger_contains` | The trigger's name, with its macros resolved as Zabbix shows the problem, contains this text. It is the name of Zabbix's event: for a trigger with an event name of its own (*Event name* in the trigger's form), that one. |

A rule names a customer or a host group, not both. Names, values and texts are compared ignoring
case. The outcome of a rule is `outcome = "ignore"`, or `outcome = "open"` with:

| Setting | Default | Meaning |
|---|---|---|
| `priority` | required | The ticket's priority: `low`, `normal`, `high` or `urgent`. |
| `service` | none | A service, by name, which the ticket links when the customer uses it. |
| `on_recovery` | `resolve_if_not_worked_on` | When the alert's problem recovers in Zabbix: a note, and resolving the ticket only when no agent has worked on it; `resolve`, a note and resolving it in any case; or `note`, a note and never resolving it. |
| `close_in_zabbix` | `false` | Whether the add-on closes the problem in Zabbix when an agent resolves or closes the ticket, if the trigger allows closing it by hand ([back to Zabbix](#back-to-zabbix)). |

A rule may have a `name`, which the sentences about it and `check` show beside its position.

```toml
[[alerts.rules]]
name = "Backups"
trigger_contains = "backup"
outcome = "ignore"

[[alerts.rules]]
name = "Mail at Brightfield"
customer = "Brightfield"
min_severity = "average"
tags = [{ tag = "service", value = "mail" }]
outcome = "open"
priority = "high"
service = "Hosted mail"
```

An alert no rule matches is ignored. Without rules (or with `rules = []`), the **default list**
decides: rule 1, `Disaster`, opens a ticket with priority urgent for a disaster; rule 2, `High`,
one with priority high for a high; the rest is ignored. To ignore every alert, write a single rule
with `outcome = "ignore"` and no conditions.

A rule that does not fit stops the add-on at startup with a sentence naming it by its position and
name, such as `alerts.rules: rule 2 ("Mail at Brightfield"): priority is "soon": give low, normal,
high or urgent`. Among them: an unknown setting or severity, `open` without a priority, `ignore`
with a setting of `open`, a customer with a host group, a blank text and two rules of one name.
Customers, host groups and services are not looked up at startup: a name that does not exist
matches nothing, which `check` shows.

## Checking an alert against the rules

`check` tells which rule an alert meets and with what outcome, or that none does, with the
configuration file and the secrets the add-on runs with. It writes nothing, neither to Zabbix nor
to the core.

```sh
hd-zabbix check --event 4213
hd-zabbix check --host srv-01 --severity high --tag service=mail --tag scope \
  --trigger "Mail queue is too long"
```

In an install it runs with the add-on's configuration and secrets as the install gives them:

- **On Kubernetes**, in the add-on's pod, which must be running: a configuration the add-on
  refuses at startup shows in its log (`kubectl -n helpdesk logs deploy/hd-zabbix`) instead.
- **With Compose**, in a container of its own that `run` creates with the service's files and
  removes afterwards, even while the add-on is stopped.

```sh
kubectl -n helpdesk exec deploy/hd-zabbix -- hd-zabbix check --event 4213   # Kubernetes
docker compose run --rm zabbix check --event 4213                           # Compose
```

- `--event` gives the alert by Zabbix's event id, that of a trigger's problem: its current
  severity, its tags (the trigger's, the items' and the host's) and its name come from Zabbix, and
  so do the hosts of its trigger, each checked in turn when there are several; the event of a
  recovery is refused.
- Otherwise `--host` (its technical or its visible name) and `--severity` are required, and
  `--tag` (`NAME` or `NAME=VALUE`, once for each tag) and `--trigger` are optional.

The host's groups come from Zabbix, and its customer from the customers' external references, read
from the core with the add-on's token as a round does. `check` prints the host with its groups and
whether it is an asset of a customer (a host that is not opens no ticket, whatever the rules say),
the alert as the rules see it, and the rule that decides with its outcome. For a host that is
not imported, it says which rule would match once the host is an asset of a customer:

```text
Host "SRV-01", in the host group "Brightfield/Offices": an asset of Brightfield.
Alert: Zabbix's event 4213, severity high, trigger "Mail queue of SRV-01 is too long", the tags "service=mail" and "site=north".
Rule 2 ("Mail at Brightfield") matches: a ticket opened with priority high, linking the service "Hosted mail" when the customer uses it; on recovery, a note, and the ticket resolved only when no agent has worked on it; once an agent resolves or closes the ticket, the problem left open in Zabbix.
```

## Development

```sh
# Zabbix on http://127.0.0.1:25180, Admin / zabbix
podman compose --profile zabbix up -d zabbix-db zabbix-server zabbix-web
cargo run -p hd-zabbix                   # with a configuration file and the secrets above
cargo test -p hd-zabbix                  # what needs no Zabbix
cargo build -p hd-core && cargo test -p hd-zabbix -- --ignored
```

The ignored tests run the add-on against that Zabbix and the real core: they start the `hd`
binary of the workspace (`cargo build -p hd-core` first, or name one in `HD_TEST_CORE_BIN`) on a
database of their own on the server of `DATABASE_URL`, which they drop afterwards. They sign in
to Zabbix as the default `Admin` of a fresh container, make an API token of their own, create
host groups and hosts under a prefix of their own and remove them at the end. A Zabbix elsewhere
is named by `HD_TEST_ZABBIX_URL` (default `http://127.0.0.1:25180`). CI runs them in the job
`zabbix`. The test of `check` raises a real alert: it pushes a value to a trapper item with
`history.push` until the server, once it has read the new item, opens the problem of its trigger.
The test of the [hardware UUID](#hardware-uuid) gives a host a trapper item under the default key,
which a Windows agent's item has, pushes the value the same way and waits until `item.get` answers
it as the item's latest value before the round that reads it.

The tests of live details register the add-on at a port of their own, where they serve its reads,
and raise problems the same way; one gives its host an automatic inventory and a trapper item that
populates the OS, pushes its value and waits until the server fills the inventory, and a trapper
item under the key `system.cpu.util` with a High trigger, whose problem makes the CPU a problem. The
test of the [asset kind by operating system](#asset-kind-by-operating-system) pushes `system.sw.os`
the same way. What items fill of the inventory of a Windows server, a Windows PC, a NAS and a host
typed by hand, and the problems and measures of the Windows PC, a Windows PC and a Linux server read
over SNMP and a FreeBSD firewall, are tested without Zabbix too, against answers about them in
`tests/fixtures`, in the shape Zabbix 7.0 answers real hosts with, their names, addresses and values
invented. One waits for Zabbix to mark an interface nobody answers at as not available, which takes
a minute or two. The tests of asset states read the asset list through the real core, for a host the
add-on supplies and one linked to an asset the customer had, with a problem of a trigger on both,
and compare it with their live details; that each bulk read asks Zabbix four times at most, however
many hosts there are, is tested without Zabbix, as are the summaries.

The tests of alerts raise problems the same way and serve the add-on's webhook on a port of their
own, bound on `HD_TEST_ZABBIX_WEBHOOK_LISTEN` (default `0.0.0.0:0`, every address, so that Zabbix's
server reaches it from its container). Most post the media type's events to it themselves; one
imports `zabbix-media-type.yaml` under a name of its own, with a user and an action of its own,
gives the global macro `{$HD_WEBHOOK_SECRET}` a secret it generates (removing the macro at the
end, so two runs at once on one Zabbix would clash), and lets Zabbix send them. The server reaches the test at the host named by
`HD_TEST_ZABBIX_WEBHOOK_HOST`, by default `host.docker.internal`, which `compose.yaml` maps to the
host for the server. With Podman on Windows or macOS that name reaches the machine's virtual
machine, not the host where the test runs: give the host's address as the virtual machine sees
it, such as the address after `default via` in `podman machine ssh ip route` with WSL, and
allow the test's binary through the host's firewall if it asks.

The tests of what goes back to Zabbix register the add-on with `ticket.state_changed` at the
webhook's port, where they serve its events too, resolve and close tickets as the core's
administrator and read the acknowledgements and the problems in Zabbix; one imports the media
type, as the tests of alerts do, to read the event menu's entry and to let Zabbix send the
add-on's acknowledgement and close back to it. With `HD_TEST_ZABBIX_WEBHOOK_LISTEN` on a fixed
port, run them one at a time (`-- --ignored --test-threads=1`).

The acceptance test (`tests/acceptance.rs`) runs the add-on's own binary, as an install runs
it, with a configuration file and its secrets, and lets Zabbix send it everything: a problem
raised opens one ticket, its recovery adds a note to the ticket an agent worked on, and the
agent resolving the ticket acknowledges the event. The add-on runs as a user of its own set up
as [its user in Zabbix](#its-user-in-zabbix) says: a role of the type *User* with the methods
listed there, *Read* on the customer's host group alone, and the media type as its media; its
first round reads the host's hardware UUID, and it logs no warning. The test imports the media
type as the test of alerts does, and binds the add-on's port as that test binds the webhook's.

The tests of the reconciliation and the safety limit raise problems the same way and run the
reconciliation themselves, with a limit of 2 tickets in 5 minutes so that nothing waits for the
window. The one of the safety limit adds the help desk's own organization with
`hd customer add --help-desk` and resolves and closes the safety tickets as an agent does. One
imports the media type as the test of alerts does, and stops serving the webhook so that Zabbix
gives up sending a recovery. With `HD_TEST_ZABBIX_WEBHOOK_LISTEN` on a fixed port, run them one
at a time as well.
