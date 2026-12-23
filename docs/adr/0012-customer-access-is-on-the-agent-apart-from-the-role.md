# Customer access is on the agent, apart from the role

An agent can be limited to some customers, so that someone who looks after a few customers
sees nothing of the others. Every agent has a customer access: all customers, or a list of
customers. It sits on the agent, apart from their role: the role says what the agent may do, the
customer access on which customers. The core enforces it as confidentiality, not as a view filter:
for an agent, a customer outside their access does not exist. Lists, counts, search and suggestions
leave it out; an address that names one of its tickets, requesters or assets answers "not found",
as for something that does not exist; and a refusal never names it ("already registered on another
customer").

The customer access is set in the product, by an agent with access to all customers who manages
agents, and never from the identity provider's groups, for the reason of ADR 0008: whoever manages
the directory's groups would decide who sees which customer's tickets, and agents who sign in with
a local password have no groups. Where the same people are limited in another system, such as
MeshCentral's device groups, the help desk keeps the two lists in step itself.

What belongs to the whole installation needs access to all customers, whatever the role allows:
managing agents and roles, add-ons and their conflicts, the state of the mail, CSV imports, asset
kinds, creating and changing services, creating and offboarding customers, mapping a name of an
add-on's system that no customer has yet, registering a customer's mail domain, giving a requester
an address nobody has outside the customer's mail domains, and what a parent ticket does to every
child at once (announcements, resolving the children). This keeps an agent from widening their own
access, or anyone else's, without a rule of its own. A mail domain and an address are in the list
because they say whose the messages of senders nobody knew are from then on: those senders are for
agents with access to all customers, so deciding to whom they belong is too. The Administrator
always has access to all customers.

Agents who exist when an installation upgrades keep access to all customers. New agents, whether
created by hand or at their first sign-in through an identity provider, get the installation's
default: all customers unless it says none.

Add-ons and the command line are not limited: they work for the whole help desk, and the Assistant
needs every customer to propose whose a message is.

This replaces the closing paragraph of ADR 0007, which left the limit for later as a list of
customers on the role.

## Considered options

- **A list of customers on the role**, as ADR 0007 sketched. Every combination of what and where
  becomes a role of its own ("Support for Brightfield", "Support for Oakmont"), and the roles
  multiply with the customers.
- **A role for each customer of an agent**, such as working on one customer and only reading
  another. More expressive, but what an agent may do is then spread over as many roles as
  customers; a single role with a customer access covers the cases asked for, and this can be added
  later without changing the customer access.
- **Teams that hold customers**, with agents in teams. Scales better with many agents, but is
  a concept more; it can be added on top of the customer access later.
- **Customers from the identity provider's groups**, such as one group per customer. Saves setting
  the access twice where a directory already says it, but see above.
- **A filter in the UI.** Easy, but anyone could remove it: it gives focus, not confidentiality.
- **An administrator of a customer**, who gives their customer to other agents. Needed only for a
  customer with a team of its own that it manages; the help desk's own staff do not need it.

## Consequences

- The inbox, whose messages have no customer until they are sorted, shows a limited agent only those
  whose sender leads to one of their customers for certain: a departed requester, or an address or
  domain of an offboarded customer. Messages from unidentified senders wait for agents with access
  to all customers; when one of them registers the customer's domain, its new messages become
  tickets of the customer instead.
- A limited agent registers a requester, or one more address, at a mail domain already registered on
  the customer, or passes to them the address of a requester who departed from another customer
  within the agent's access. This holds wherever an agent gives an address: on the customer's and
  the requester's pages, on a ticket opened by hand and on one opened from the inbox. Any other
  address is refused with one sentence, whichever customer its domain is registered on, if any.
- A ticket is assigned only to an agent with access to its customer. When the ticket moves to a
  customer its assignee has no access to, or the assignee loses access to the customer, the tickets
  of that customer that are not closed lose their assignee, as when an agent is deactivated.
- A service is the help desk's offering and stays visible to everyone, but a limited agent sees only
  the customers among those that use it, and only their assets among those it runs on.
- A parent ticket belongs to the help desk's own organization, which is a customer like any other
  here. A limited agent who sees a child but not the parent sees that the child has a parent, with
  its number and title, but cannot open the parent; on a parent, they see only the children and
  announcement recipients of their customers.
- A proposal of the Assistant is shown only to agents with access to the customer it names.
