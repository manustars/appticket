-- A message a requester writes in the portal (docs/domain-rules.md, "Portal"; ADR 0017) is a
-- message received, without a Message-ID, from the address the requester signed in with, marked
-- as written in the portal. It is always on a ticket: it never waits in the inbox.
ALTER TABLE messages ADD COLUMN written_in_portal boolean NOT NULL DEFAULT false;

-- Checked on new messages only: every message there before the upgrade came by e-mail, so reading
-- them all again, with the table locked, would find nothing.
ALTER TABLE messages
    ADD CONSTRAINT messages_written_in_portal_are_received_on_a_ticket
        CHECK (NOT written_in_portal OR (direction = 'inbound' AND ticket_id IS NOT NULL))
        NOT VALID;
