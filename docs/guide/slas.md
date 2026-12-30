# SLAs

An [SLA](../../GLOSSARY.md#slas-and-statistics) says, for each priority, within how long a ticket gets
its first reply and within how long it is resolved, and in which hours that time counts.

No help desk starts with one, and until the first is made no ticket has a deadline. The first one
made becomes the default.

## Making and changing SLAs

**Administration**, **SLA** is read by every agent with access to all customers, and changed by those
who also have the permission **Manage SLAs**. While there is no SLA the page proposes one with example
values, Monday to Friday from 08:30 to 18:00, and saves nothing until you do.

An SLA has:

- its coverage, the days and hours in which its times count, with different hours on some days if
  needed;
- its closed days: the national holidays of the installation's country, and others you add;
- its times by priority, in minutes, hours or working days. An empty one gives no deadline of that
  kind. A priority can count at all hours, by the clock.

An edit holds for the tickets opened from then on. Those already open keep their deadlines until
their priority changes or they move to another customer. An edit of the default holds at once for the
[inbox time limit](inbox.md#the-time-limit) too.

**The last 90 days**, beside the form, compares how the deadlines this SLA gave went with how they
would have gone with the values you are typing. It is worked out for two agents at a time: another
waits up to 10 seconds, and one that takes over 20 seconds is given up. The SLA can be saved all the
same.

An SLA is retired, not deleted. It stays with the customers and the tickets that have it, and cannot
be brought back. The default is retired only after another is made default.

### The installation's values

| | At the start |
|---|---|
| Country of the national holidays | Italy |
| Time zone, by which the hours of every SLA are read | `Europe/Rome` |
| Share of deadlines to respect | 90% |
| At risk, when less than this share of the time is left | 25% |

Changing them counts no deadline again. A new threshold for at risk holds at once, also for the
tickets already open. The product carries its own time-zone database, so the time zone of the machine
it runs on changes nothing.

## A customer's SLA

Every customer starts on the default SLA, whichever it is at the time. In the tab **SLA** of a
customer's page, agents who manage customers choose another one, or none, and give the customer its own
share of deadlines to respect and its own threshold for at risk. Another SLA holds for the tickets opened
for the customer, or moved to it, from then on. The two values hold at once: the threshold for the tickets
already open too, and the share in the statistics of the past too.

## A ticket's deadlines

A ticket takes its customer's SLA, as it reads at that moment, when it is opened.

| Opened | First response | Solution |
|---|---|---|
| from mail or in the portal | yes | yes |
| by an agent, by hand | no | yes |
| by an add-on | no | no |

- The first response ends with the first reply an agent writes, also the one that resolves the
  ticket. Its time never stops.
- The solution ends when the ticket is resolved. Its time stops while the ticket waits, and goes
  on after with what was left. Reopening a resolved ticket lets it run on, without the time spent
  resolved.
- A solution written as a note, with nobody to reply to or no mail to reply by, ends a first response
  still owed: as missed if it was past, otherwise as neither met nor missed. So does closing.

The bench shows a ticket's nearest deadline on its row: by when, how much is left once it is at risk,
or by how much it was missed. The open ticket says it in a sentence, with the SLA's name and the time
it gives, or why the time is stopped. How late a deadline is reads by the clock on the bench, and in
the SLA's hours in the statistics. **Tickets at risk**, above the queue, counts those of your
customers that are at risk or have missed a deadline that has not ended.

Requesters and add-ons see neither the SLA nor the deadlines.

### When the times start again

- **The priority changes:** both times start from then, as the SLA then gives them to the new
  priority.
- **The ticket moves to another customer:** they start under that customer's SLA, or the ticket has
  none.

The first response's starts again only while no agent has replied, and not on a ticket resolved with a
note. The solution's is stopped while the ticket waits. On a resolved ticket it starts, whole, only
once the ticket is open or waiting again: until then the ticket stays judged as it was resolved. A
closed ticket that moves with its requester takes the SLA and starts no time.

A deadline missed before stays missed, beside the new one.

### Tickets without an SLA

Tickets opened by add-ons have none, and neither have those opened before their customer had one:
giving the customer an SLA changes nothing on them until they move to another customer.

### When a time cannot be counted

If the core does not know the country or the time zone set, or an SLA gives a time that cannot be
counted under them, the ticket is opened, changes priority, moves or is reopened all the same, without
that deadline. The core's log has a warning with the ticket's number and the deadline. Set the two
values again, or edit the SLA: the ticket gets that deadline only if its priority changes or it moves
once more.

A ticket that starts to wait, or is open again, meanwhile changes state all the same. Where its time is
in the hours of a coverage, its solution deadline then stays as it was, with a warning in the log, and a
wait that did not stop it is not given back later; one that counts at all hours stops and runs on by the
clock. While the time left cannot be counted, a deadline reads as running until it is due, never as at
risk.
