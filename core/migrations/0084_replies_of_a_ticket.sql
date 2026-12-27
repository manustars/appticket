-- The replies agents sent on tickets (docs/domain-rules.md, "Statistics"), so that the statistics find
-- how long the first took without reading every message. What agents send on a ticket is a reply, but
-- for announcements. By when they were sent, for those of a period:
CREATE INDEX messages_replies ON messages (created_at) INCLUDE (ticket_id)
    WHERE direction = 'outbound' AND announcement_id IS NULL;
-- and of each ticket, for whether one came before and how many there are.
CREATE INDEX messages_replies_of_a_ticket ON messages (ticket_id, created_at)
    WHERE direction = 'outbound' AND announcement_id IS NULL;
