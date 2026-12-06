-- Retired topics (docs/domain-rules.md, "Topics"; ADR 0016): retiring a topic retires the topics
-- under it, and no topic that is not retired sits under a retired one, so that the list never
-- offers a topic under one it does not offer. Bringing a topic back brings back none of the
-- topics under it.

-- Retiring a topic retires the topics under it, at the same time; each of them retires those under
-- it in turn. Those already retired keep the time they were retired at.
CREATE FUNCTION topics_retire_children() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE topics SET retired_at = NEW.retired_at
    WHERE parent_id = NEW.id AND retired_at IS NULL;
    RETURN NULL;
END;
$$;

CREATE TRIGGER topics_retire_children AFTER UPDATE OF retired_at ON topics
    FOR EACH ROW WHEN (OLD.retired_at IS NULL AND NEW.retired_at IS NOT NULL)
    EXECUTE FUNCTION topics_retire_children();

-- A topic that is not retired goes only under one that is not, whether it is added, put under
-- another or brought back. The parent is locked while it is read, so that one being retired at the
-- same time is seen, or, retired after, finds this topic under it and retires it.
CREATE FUNCTION topics_not_under_retired() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.retired_at IS NULL AND NEW.parent_id IS NOT NULL
       AND (SELECT retired_at IS NOT NULL FROM topics WHERE id = NEW.parent_id FOR SHARE) THEN
        RAISE EXCEPTION 'a topic that is not retired goes under no retired topic'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'topics_not_under_retired';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER topics_not_under_retired BEFORE INSERT OR UPDATE OF parent_id, retired_at ON topics
    FOR EACH ROW EXECUTE FUNCTION topics_not_under_retired();
