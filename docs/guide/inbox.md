# The inbox

Most messages never come here: an answer joins its ticket, and a message from a customer's
requester, or from an address at one of a customer's mail domains, opens a ticket. **Inbox** holds
those that need an agent to decide:

- from a sender nobody knows;
- automatic ones, such as an out-of-office reply, that answer no ticket or a closed one;
- from a requester who has departed, or from an offboarded customer, answers included.

The oldest comes first. **Show the whole message** opens the text.

## Sorting a message

Sorting needs the permission **Sort the inbox**. For each message, one of:

- **Open a ticket**, for the customer you choose. The sender becomes the ticket's requester, and is
  registered with that customer if new. A sender who is already a requester of another customer is
  refused.
- **Attach to a ticket**, by its number. A waiting or resolved ticket goes back to Open. A closed
  ticket takes no more messages.
- **Discard**: the message becomes part of no ticket.

When a message answers a closed ticket, the inbox says which: a ticket opened from it will follow
that one, and each of the two shows the other.

With the Assistant, a message can carry a proposal: a ticket for a customer, a ticket to attach it
to, or to discard it. Nothing happens until an agent presses **Accept**.

## The time limit

The help desk can set within how long each message should be sorted: the
[inbox time limit](../../GLOSSARY.md#work). Each message then says how much time is left, or by how
much it is past the limit, and the counts in the bar and on the bench say when a message is near
the limit or past it. Nothing else happens to the message.

No limit is set until an agent who manages SLAs, with access to all customers, sets it in
**Administration**, **Mail and sign-in**: in minutes or hours, 720 hours at most.

- It counts from when the message arrived, in the hours of the default SLA, and by the clock while
  there is no SLA.
- It cannot be set while the default SLA has no hours on any day, and one set before is then not
  counted.
- The statistics count the messages sorted in time by the limit each had when it was sorted: a limit
  set or changed later says nothing of them. The messages that still wait go by the limit there is
  now, so a new limit, or another default SLA, changes at once which are past it.

## With access to some customers only

An agent with a list of customers sees in the inbox only the messages of their customers' departed
requesters, and those from an address or a domain of their customers once offboarded. They sort
them towards their own customers and tickets, and nothing about the sender leads to another
customer. The other messages wait for an agent with access to all customers.

When nobody knows the sender, and the agent may register that address with none of the customers they
open tickets for, the inbox offers neither to open a ticket nor to accept a proposal that opens one,
and says that only an agent with access to all customers can. The message can still be attached or
discarded. Of the Assistant's proposals they see only those that open a ticket for one of their
customers, attach the message to one of their tickets, or discard it.
