-- The portal lists a requester's tickets on every visit, and the agents' list filters by requester
-- and counts each requester's tickets: they look up the tickets of a requester.
CREATE INDEX tickets_requester ON tickets (requester_id) WHERE requester_id IS NOT NULL;
