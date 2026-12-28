# Waiting needs a reason, and the core keeps each ticket's history

Waiting meant one thing: the help desk awaits the requester. With SLAs (ADR 0019) the solution
time stops while a ticket waits, so waiting has to say what for, or any slow ticket could be left
there. A ticket is now put in Waiting only with a waiting reason, one of a fixed list the product
defines: waiting for the customer, waiting for a supplier or another third party, or an
intervention agreed for a date. Each of them says why the help desk cannot go on with the ticket
for now, and each stops the solution time.

An intervention agreed for a date needs the date. The ticket stays waiting on that day and after
it, its solution time stopped, until an agent changes it or a requester's message reopens it: no
ticket changes state by itself. So that it is not forgotten there, the bench says when the date
is today and, from the day after it, that it has passed, and lists those tickets first among the
waiting ones. A reply that leaves the ticket waiting, as replies do unless the agent says
otherwise, means waiting for the customer, which is what it has always meant. A requester's
message reopens a waiting ticket as before, whatever the reason. Requesters see in the portal
that their ticket is waiting and why; they never see notes, as before. The reasons are no states
of their own: a ticket still has four states, and custom states stay out of scope.

Times that stop, run on and start again cannot be judged from what a ticket is now, nor counted
again later for statistics: they need to know when the ticket changed state and priority, and
when it moved to another customer, as a move starts the times again (ADR 0019). The core
therefore keeps a history of each ticket: every change of its state and of its priority and
every move to another customer, with its time and who or what made it (an agent, a received
message or an add-on), and with the waiting reason when the ticket starts to
wait. It is the core's own record and lasts as long as the ticket, apart from the events stored
for add-ons, which exist to be delivered. At the upgrade it is filled from the changes of state
those events already recorded; changes of priority and moves were never recorded, so those made
before the upgrade stay unknown.

The history also keeps every change of the ticket's assignee, from whom to whom, nobody included. No
time or figure needs it: agents do, to read who had a ticket and since when, and what is not recorded
cannot be recovered later. A ticket can lose its assignee because of a change made elsewhere: an agent
is deactivated or loses the customer from their access, or the ticket moves to a customer they have no
access to. The history then says why, and names whoever made that change if an agent did. It
is the one change that can have no maker, as agents are deactivated from the command line too.

The core also records on each ticket its origin: mail, the portal, an add-on, or an agent who
opened it by hand. A ticket an agent opens from a message in the inbox comes from mail. An SLA
needs the origin to say which deadlines a ticket has, and statistics count by it; until now it
could only be guessed from the ticket's first message.

## Considered options

- **Reading the events stored for add-ons as the history.** They already hold every change of
  state. But they are a queue for delivery whose shape is the add-ons' contract (ADR 0005): they
  carry no change of priority and no reason, and counting deadlines from them would tie the
  product's own figures to a format that must stay free to change with the add-ons.
- **Free-text reasons.** An agent could say exactly what the ticket waits for, but a sentence
  cannot be counted, translated for the requester or trusted to stop a timer. The fixed reason
  says whose turn it is; a note says the rest.
- **Letting any waiting stop the timer**, with no reason, as the state worked until now. Waiting
  would then be the way to keep a deadline from being missed, and nobody could tell afterwards
  whether a ticket waited for the customer or for the help desk itself.
- **More states**, one for each thing a ticket waits for. Every list, filter and rule that reads
  the state would have to know them; a reason on the one state leaves them as they are.
- **Returning the ticket to Open by itself on the agreed date**, as the day's work starts. It was
  decided so at first, built, and taken back before any release: nobody has acted on the ticket when
  the date comes, and whether the help desk owes the next step then is for an agent to say. It would
  also be the only change of state that nobody makes, with a maker of its own in the history and in
  what add-ons are told.

## Consequences

- A ticket whose agreed date passes goes on with its solution time stopped, however long: that it is
  seen depends on the bench, which puts it first among the waiting ones.
- A ticket that is waiting when an installation upgrades is waiting for the customer, which is
  what Waiting meant until then.
- For the time before the upgrade, the history knows a ticket's states but neither its
  priorities nor its moves nor its assignees.
- The history says which agent had each ticket and when, so it can tell of the work of single people
  as statistics per agent do (ADR 0021). It is read ticket by ticket, by the agents who can read the
  ticket, and no figure is made of it.
