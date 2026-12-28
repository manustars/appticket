# A customer has an SLA, and its timer starts again when the priority changes

SLAs come into the product. ADR 0016 and the domain rules had them out of scope, but a help desk
that serves customers under agreements has to see which tickets it answers and solves within the
time it agreed. The help desk makes named SLAs, one of them the default. Every customer has one of
them, the default or none, chosen by hand by whoever manages customers: "by contract" means that
someone reads the contract and picks the SLA. The product holds no contract, and contracts and
billing stay out of scope.

An SLA gives each priority a first response time and a solution time; a priority may have only
one of them, or none. Times go by priority and nothing else. A topic still drives nothing
(ADR 0016): the kind of problem counts through the priority an agent gives the ticket. Each SLA
has its own coverage, the days and hours in which its times count, and can count a priority at
all hours of every day, for a customer whose agreement includes on-call cover for, say, urgent
tickets. The product computes the national holidays of the installation's country, a setting with
only Italy to start with; each SLA says whether they are closed days, and lists any other closed
day, such as a local holiday, by hand. The installation has one time zone.

A ticket takes its customer's SLA when it is opened, and what it has depends on how it came to
be. One that a requester's message opened, by e-mail or in the portal, has both deadlines; one an
agent opens by hand has only the solution's, as nobody is waiting for a first reply; one an add-on
opens has none, whatever its customer's SLA, as an alert is no request the help desk promised a
time for.

Both times count from when the ticket is opened, not from when its first message arrived. A
message that waited in the inbox had no customer and no priority, and so no SLA, until an agent
sorted it; what that wait would hide has a limit of its own, the inbox time limit, set where the
mail is administered. The solution time stops only while the ticket is waiting, which now needs a
stated reason (ADR 0020), and ends when the ticket is resolved. When a resolved ticket is
reopened the time runs on, without the time spent resolved, and the ticket is judged at its last
solution. A ticket is resolved only with its solution written, and closed only once resolved. The
tickets closed without being resolved are those closed before that rule: closing stopped their time,
so that a deadline missed by then counts as missed, and otherwise the ticket counts neither as met
nor as missed.

When the priority changes, the solution time starts again from the change, with the time the
ticket's SLA gives the new priority as the SLA reads at that moment; the first response time
starts again too, unless the first reply was already written. The same happens when the ticket moves
to another customer, with that customer's SLA. Service desk tools commonly count from the opening
instead. Here the time an SLA gives a priority is promised from when the ticket has that priority:
a ticket that became urgent on Wednesday was not urgent on Monday, and counting from Monday would
make it late the moment someone looks at it properly. The cost is that a change of priority could
hide lateness. It is met in two ways: a deadline already missed stays missed, whatever happens
afterwards, and every change of priority is kept in the ticket's history (ADR 0020), so that
statistics count the tickets whose priority changed.

Apart from that, a ticket keeps the SLA it was opened with. Editing an SLA, or giving a customer
another one, applies to the tickets opened afterwards, so that a deadline agents were working to
does not move under them. SLAs are retired, never deleted. The share of deadlines the help desk
means to respect, and the threshold under which a ticket shows as at risk, have standard values
for the installation and can be changed on a single customer, whose agreement may ask for more.

A missed deadline is shown and counted, and changes nothing by itself: no priority, no assignee.
For now nothing is sent either, neither a notification to agents nor an event to add-ons, and
requesters never see deadlines. After an upgrade no SLA exists, and the tickets open then stay
without one. Managing SLAs is a permission of its own and needs access to all customers, as SLAs
belong to the whole help desk; choosing a customer's SLA belongs to whoever manages customers.

## Considered options

- **Counting from the opening when the priority changes**, as service desk tools commonly do. A
  deadline can then never be pushed back by raising or lowering the priority, which is its merit.
  The maintainer rejected it for the reason above: the ticket would answer for hours in which it
  did not have that priority. Keeping missed deadlines missed, and recording and counting every
  change, guards against the abuse without it.
- **Starting the timer when the message arrived.** Closer to what the requester lives, but a
  message in the inbox belongs to no customer yet, and for a sender nobody knows the time would
  run under an SLA picked afterwards. The inbox time limit measures that wait where it happens.
- **One calendar for the whole help desk.** Simpler, but customers buy different hours, and some
  an on-call cover for their urgent tickets only.
- **Times per topic.** The kind of problem does matter to how fast it must be solved; it already
  reaches the SLA through the priority, and a second axis would make the topic drive something
  (ADR 0016) and every SLA a table of topics by priorities.
- **A rule engine that matches SLAs to tickets by conditions**, such as customer, topic and
  origin. It covers every case and explains none: which SLA a ticket has would be read from rules
  nobody remembers. One SLA per customer, chosen by hand, is read on the customer's page.
- **Internal targets without the word SLA**, which would promise nothing to customers. The help
  desk does promise these times in its agreements, and calls them SLAs; a ticketing product
  without the word would send it looking for them elsewhere.

## Consequences

- A deadline cannot be worked out from when the ticket was opened: it depends on when the ticket
  waited, was reopened, changed priority and moved, which is why the core keeps each ticket's
  history (ADR 0020).
- A message can wait in the inbox for longer than any SLA would allow without any ticket being
  late. The inbox time limit, and the share of messages sorted within it, is what shows it: a message
  past the limit counts as not sorted in time while it still waits.
- A ticket of an add-on never has an SLA, so a monitoring add-on that opens many tickets misses no
  customer's deadlines.
- The sentence of ADR 0016 that calls SLAs out of scope no longer holds; the rest of it does.
