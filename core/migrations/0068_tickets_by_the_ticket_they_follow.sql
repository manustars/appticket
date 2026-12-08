-- Every agent's read of a ticket lists the tickets that follow it (docs/domain-rules.md,
-- "Tickets"): it looks up the few tickets that follow one, among all the others that follow none.
CREATE INDEX tickets_follows ON tickets (follows_id) WHERE follows_id IS NOT NULL;
