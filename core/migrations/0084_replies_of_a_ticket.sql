-- The replies agents sent on each ticket in the order they were sent, so that the statistics find how
-- long the first took without reading every message (docs/domain-rules.md, "Statistics"). What agents
-- send on a ticket is a reply, but for announcements.
CREATE INDEX messages_replies ON messages (ticket_id, created_at)
    WHERE direction = 'outbound' AND announcement_id IS NULL;
