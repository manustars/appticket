-- A ticket's topic (docs/domain-rules.md, "Tickets" and "Topics"; ADR 0016): at most one, at any
-- level of the list, and optional. Tickets there before the upgrade have none.

ALTER TABLE tickets ADD COLUMN topic_id uuid REFERENCES topics (id);

-- The tickets about a topic, for the ticket list's filter and for a topic's tickets.
CREATE INDEX tickets_topic ON tickets (topic_id) WHERE topic_id IS NOT NULL;

-- A retired topic stays on the tickets that have it but is given to no other, and a closed ticket's
-- topic changes no more; writing the topic a ticket already has changes nothing and is never
-- refused. The topic is locked while it is read, so that one being retired at the same time is
-- seen.
CREATE FUNCTION tickets_topic_rules() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND NEW.topic_id IS NOT DISTINCT FROM OLD.topic_id THEN
        RETURN NEW;
    END IF;
    IF TG_OP = 'UPDATE' AND OLD.state = 'closed' THEN
        RAISE EXCEPTION 'a closed ticket''s topic changes no more'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'tickets_topic_not_closed';
    END IF;
    IF NEW.topic_id IS NOT NULL
       AND (SELECT retired_at IS NOT NULL FROM topics WHERE id = NEW.topic_id FOR SHARE) THEN
        RAISE EXCEPTION 'a retired topic is given to no ticket'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'tickets_topic_not_retired';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER tickets_topic_rules BEFORE INSERT OR UPDATE OF topic_id ON tickets
    FOR EACH ROW EXECUTE FUNCTION tickets_topic_rules();
