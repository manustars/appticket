# A ticket has one topic from one translated list, which drives nothing

Tickets are classified by topic, such as Account › Unlock or Software › Installation, so that the
help desk can see what it is asked for and requesters can say what they need in the portal
(ADR 0017). The help desk defines one list of topics for every customer, a tree of at most three
levels; a ticket has at most one topic, at any level, so an agent who only knows "Account" does
not have to guess the rest. The topic is optional on every ticket, since messages, tickets opened
by hand and tickets of add-ons arrive without one, and required only when a requester opens a
ticket in the portal; agents who work tickets set and change it until the ticket is closed.

Requesters choose from the same list, not from a layer of their own: each topic says whether
requesters see it, and hiding a topic hides the topics under it. Every topic is named in each
language of the product, so agents and requesters read it in their own; a name missing in a
language the product adds later falls back to English. Topics are retired, never deleted, with
the topics under them, and managing them needs a permission of its own and access to all
customers, as the list belongs to the whole help desk.

For now a topic describes the ticket and nothing else: it sets no priority and no assignee. The
product has no groups of agents to route to and no SLAs (out of scope), and priority and
assignment stay the agents' decision, helped by the Assistant; either can follow from the topic
later without changing the list.

## Considered options

- **Category, type and item in three fixed levels**, as many ticketing systems do. Every ticket
  would need all three even when the third says nothing; the tree keeps the three levels as a
  maximum. The three words are also taken in this product's language (asset kind, asset).
- **A separate list for requesters** that maps onto the agents' one, like request types or catalog
  forms. Friendlier wording, but two lists to keep in step; marking topics for requesters gives
  them a subset of the same list.
- **Topics per customer.** Some topics fit only the customers of a service, but nothing asked for
  so far needs it; a restriction can be added to the one list later.
- **One name per topic, in the help desk's language.** Simpler, but requesters and agents read the
  product in different languages, and a list named in one of them shows through in the other.
- **A topic that sets priority or assignee.** Common elsewhere, where groups and SLAs exist; here
  it would decide what agents decide now, for a gain nobody asked for yet.
- **A separate classification at closure**, as ITIL suggests to keep the requester's first choice.
  One topic that agents correct is enough until reports need both.
