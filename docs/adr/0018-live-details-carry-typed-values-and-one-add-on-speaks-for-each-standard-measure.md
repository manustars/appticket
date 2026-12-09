# Live details carry typed values, and one add-on speaks for each standard measure

Agents want to see on an asset's page how a computer, a NAS or a switch is doing: its open
problems by name, its CPU, memory and disks as bars, since when it is up. Live details carried only
labelled text in one language, so an add-on could say "91% full" but not draw it, date it in the
agent's language or tell which problem is open. So an add-on may also answer, beside its text
fields, a list of **problems** (name, state, its tool's severity, since when, a link), of
**measures** (a value with a unit from a fixed list, a maximum that makes it a bar, a state that
colours it) and of **times** (an instant the core shows as "16 days ago"), each optionally with
when it was read, which the core shows once it is older than 15 minutes. Values carry no language:
the core formats numbers, units, bytes (base 1024, as monitoring tools show them) and times for
each agent. All of it is optional and added beside what was there, so add-ons and cores of
different versions still understand each other; the read of every asset's state at once
(ADR 0015) is unchanged.

The same computer is often known to more than one add-on, such as a monitoring tool and a remote
access tool, which both report its CPU, its disks or when it started, read at different times. A
measure, time or text field may therefore name a **standard measure** from a fixed list (CPU,
memory, a volume by its name, boot, operating system); when two add-ons of the same asset name the
same one, agents see only the value of the add-on that comes first in one order of add-ons the
help desk sets for the whole installation, and the next one's only when the first does not answer
or does not give that measure.
Values without a standard measure, such as an antivirus's state or a temperature, are always shown.

A preferred add-on's value may be old, though: a remote access tool keeps the disks of a computer
as it last saw them, months before, while the monitoring tool next in the order reads them every
minute, and the old value would hide a disk filling up now. So a value of a standard measure read
more than 15 minutes ago, the age at which agents are told when it was read, yields to the first
later add-on in the order whose value of it is current: read within 15 minutes, or without saying
when, which is now. When no later add-on gives a current one, the preferred add-on's value shows
however old it is, as it would alone. An add-on with one old value of a standard measure yields
that measure as a whole, so that one measure is never told by two add-ons.

Monitoring tools decide on their own when a value is bad, through their triggers and thresholds:
the add-on gives a measure its state, and the core computes none. A field's state colours that
field alone; the asset state is still the worst state the add-ons give the asset.

## Considered options

- **Typed values inside the text fields**, a field gaining a type. Fewer lists in the contract, but
  every reader of fields would have to tell the types apart, and older cores would show a bar's
  numbers as broken text.
- **Every add-on in a panel of its own, with nothing hidden.** No order to set, but a computer in
  both tools would show its CPU and disks twice, with different values read at different times,
  and agents would not know which to trust.
- **A preferred add-on per asset or per customer.** More precise, but one more setting for every
  asset, while help desks trust one tool more than another for all of them.
- **Thresholds in the core.** One place to set them, but they would duplicate, and disagree with,
  the triggers the monitoring tool already has.

## Consequences

- A value hidden because a preferred add-on gives the same measure is not mentioned to agents; the
  panel it appears in says which add-on gave it.
- An add-on that names no standard measure keeps all its values on show; only those that do can be
  replaced by another add-on's.
- Add-ons map their own tools' data to the standard measures and units; the core never reads a
  tool's item keys or field names.
- When a value was read is, for the core, the latest instant the add-on can vouch for it: a tool
  that keeps an unchanged value only once in a while, as Zabbix discarding it until a heartbeat,
  would otherwise make a value still true look old, and yield to another add-on's.
