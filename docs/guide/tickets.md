# Tickets

## The bench

**Tickets** opens the bench: the queue on the left, the ticket you are working on beside it, and
what the ticket is about, its requester, assets, services and related tickets, beside that.

The queue shows **My tickets**, the **Unassigned** ones or **Everyone's**, in groups by whose turn
it is:

- **Waiting for you**: open tickets, on which the help desk owes the next step. The longest wait
  comes first.
- **Waiting**: tickets that cannot go on for now. Those whose agreed date has passed come first, the
  earliest date first.
- **Resolved in the last 7 days**.

**Filters** narrows the queue by state, deadline, assignee, customer, site, asset and topic, or by
words. Choosing **All** as the state shows the closed tickets too, and those resolved earlier. The
boxes above the queue count your open tickets, those with a deadline at risk or missed, and the
messages in the inbox; pressing one leads to them.

While you are not writing, **J** and **K** go to the next and the previous ticket, **R** writes a
reply and **N** a note. Ctrl Enter sends.

## Opening a ticket by hand

**New ticket** is for what no message started, such as a phone call. It needs the permission **Open
tickets by hand**. Choose the customer and write a title. The rest is optional: priority, topic, the
requester's address, the customer's assets it is about, and what was said, which is kept as an
internal note. Leave the requester empty for work nobody asked for, such as planned maintenance.

A new address is registered as a requester of the customer. If your customer access is a list, that
works only for an address at one of the customer's mail domains.

## Replies and notes

- **Reply** goes to the requester by e-mail, at the address they last wrote from on this ticket. Until
  they write by e-mail, it is the one they signed in to the portal with to open the ticket; where
  there is none and they have several, you choose it. On a ticket without a requester it goes to every
  [key requester](../../GLOSSARY.md#organizations-and-people) of the customer.
- **Internal note** is read by agents only, and is never sent.

A reply leaves the ticket waiting for the customer, unless you choose another state beside the send
button. It waits in the outbox until the mail server takes it: the conversation says when it was
sent, or why it was not. What you have not sent yet is kept as your draft, one per ticket.

The Assistant can prepare a draft reply. **Use the draft** puts it in the composer, for you to read,
change and send. Its other proposals on a ticket, a priority, a topic, assets and services, change
nothing until you accept them.

## Priority, topic and assignee

A ticket is Normal unless an agent says otherwise. Changing the priority starts its deadlines again
([SLAs](slas.md#when-the-times-start-again)). The topic says what the ticket is about, and serves
the filters and the statistics: it drives nothing.

A ticket has one assignee at most, and other agents can still write on it. Anyone who works tickets
takes one for themselves; giving it to someone else needs **Assign tickets to others**. Only an
agent with access to the ticket's customer can be its assignee. After a change of state or of
assignee, **Undo** is offered for a few seconds, but not for what cannot be put back, such as resolving,
closing or reopening a resolved ticket.

## Waiting

A ticket waits only for a [reason](../../GLOSSARY.md#work), which the bench asks for:

- **Waiting for the customer**, which a reply sets by itself;
- **Waiting for a supplier or another third party**;
- **Intervention agreed for a date**, today or later.

While the ticket waits its solution time is stopped, and the reason and the date can be changed
beside the state. A message from the requester opens it again, whatever the reason; an automatic one,
such as an out-of-office reply, does not.

A ticket whose agreed date comes goes on waiting, with its time stopped, until an agent changes it
or the requester writes. Its row and its page say that the date is today and, from the day after,
that it has passed. Which day it is goes by the help desk's time zone, set in **Administration**,
**SLA**. While the core does not know that time zone no date is said to have come, and those tickets
are listed by how long they have waited.

## Resolving

A ticket is resolved with its [solution](../../GLOSSARY.md#work) written. Choosing **Resolved** opens
the composer for it:

- a reply to the requester, which needs the permission **Reply to requesters** beside the one to work
  tickets;
- an internal note, when there is nobody to reply to. Where such a ticket has key requesters, the
  solution is a reply to them, kept as a note too;
- an internal note also where the help desk sends no mail. The bench then says that the requester
  will not receive the solution. If mail is set up later the note is still never sent.

A reply from the requester opens a resolved ticket again; resolving it once more takes a new
solution. Add-ons resolve the tickets they opened without a text, and an agent can then close those.

## Closing

Only a resolved ticket can be closed, and closing is final: no more replies or changes, only internal
notes. A new message from the requester opens a new ticket that follows the closed one, and each
shows the other.

## Moving a ticket to another customer

For a ticket opened for the wrong customer, with the permission **Move tickets to another customer**:
**Change**, beside the customer. Choose what happens to the requester:

- they were assigned to the wrong customer: they move too, with all their tickets, closed ones
  included;
- they stay, and are removed from this ticket.

Assets and services that do not fit the new customer are unlinked, and you see which before
confirming. The ticket takes the new customer's SLA, and loses an assignee who has no access to that
customer. A closed ticket moves only with its requester.

## One failure, several customers

A failure that affects several customers is tracked on a parent ticket, a ticket of the help
desk's own organization. On each customer's ticket, **Attach to a parent ticket** links it by number.
From the parent:

- **Send an announcement** writes to the key requesters of the child tickets' customers, and of the
  customers that use the services the parent links. It can be done as often as needed;
- **Resolve children** resolves every child that is open or waiting. The message is the solution of
  each, and goes to its requester and to its customer's key requesters, once to each person. Where
  the help desk sends no mail it stays on each child as an internal note, and nobody is written to.

A child shows, to every agent who can read it, the announcements its customer's key requesters received,
with those recipients only.

The parent is resolved on its own. Announcements, resolving the children and the parent's internal
notes need access to all customers.

An agent with a list of customers sees, on a child whose parent is outside their access, only the
parent's number and title. On a parent they can open, they see their own customers' children, the
announcements that reached those customers, with only their key requesters among the recipients, and
the messages received from those customers' requesters.

## The conversation and the history

Among the messages, the conversation says who changed the state, the priority, the customer and the
assignee, and when. A ticket that lost its assignee says why: the agent was deactivated, lost access
to the customer, or had none to the customer the ticket moved to. After a deactivation from the
command line it names nobody.

Nobody can change or delete this history. Every agent who can read the ticket reads which agent had
it and when, whether or not [figures per agent](administration.md#figures-per-agent) are on. Changes
older than the version that began to record them stay unknown ([Upgrading](../upgrading.md)).

## What the requester sees

In the portal, requesters read their tickets, with the state, the topic, the messages received and
the replies sent to them, once those have left. A key requester sees every ticket of their customer.
On a waiting ticket they read the waiting reason, and the date of an agreed intervention.

They never see internal notes, drafts, the Assistant's proposals, announcements, parent tickets or
deadlines. What they write in the portal counts as an e-mail: it opens a waiting or resolved ticket
again, and on a closed one it opens a new ticket.
