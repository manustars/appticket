-- How each ticket came to be (docs/domain-rules.md, "Tickets"): from mail, from the portal, from
-- an add-on, or opened by an agent by hand. The core writes it as it opens the ticket and never
-- changes it. There is no default, so that no way of opening a ticket can leave it out.
ALTER TABLE tickets ADD COLUMN origin text;

-- The tickets there are take it from what opened them, never from a message that joined them
-- later. A ticket that received mail or the portal opened was written in one transaction with its
-- message, so both have the same time. One an agent opened from a message in the inbox is newer
-- than that message, and took its title from the message's subject; no title ever changes.
--
-- What cannot be known, and what a ticket takes instead: a ticket an agent opened by hand, and to
-- which an agent then attached from the inbox a message received before the ticket was opened, is
-- told from one opened from that message only by its title. Where the agent had typed the very
-- subject of the message, it counts as from mail.
UPDATE tickets t
SET origin = CASE
        WHEN t.opened_by_addon_id IS NOT NULL THEN 'addon'
        WHEN EXISTS (
            SELECT 1 FROM messages m
            WHERE m.ticket_id = t.id AND m.created_at = t.created_at AND m.written_in_portal
        ) THEN 'portal'
        WHEN EXISTS (
            SELECT 1 FROM messages m
            WHERE m.ticket_id = t.id AND m.direction = 'inbound' AND NOT m.written_in_portal
              AND (m.created_at = t.created_at
                   OR (m.created_at < t.created_at
                       AND t.title = coalesce(nullif(btrim(m.subject), ''), '(no subject)')))
        ) THEN 'mail'
        ELSE 'agent'
    END;

ALTER TABLE tickets
    ALTER COLUMN origin SET NOT NULL,
    ADD CONSTRAINT tickets_origin_check CHECK (origin IN ('mail', 'portal', 'addon', 'agent')),
    ADD CONSTRAINT tickets_from_an_addon_name_it
        CHECK ((origin = 'addon') = (opened_by_addon_id IS NOT NULL));

-- What opened a ticket stays what opened it: nothing changes its origin afterwards.
CREATE FUNCTION tickets_keep_their_origin() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.origin IS DISTINCT FROM OLD.origin THEN
        RAISE EXCEPTION 'a ticket keeps the origin it was opened with'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END;
$$;

CREATE TRIGGER tickets_keep_their_origin
    AFTER UPDATE OF origin ON tickets
    FOR EACH ROW EXECUTE FUNCTION tickets_keep_their_origin();
