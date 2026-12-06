-- Topics (docs/domain-rules.md, "Topics"; ADR 0016): one list the help desk keeps for every
-- customer, a tree of at most three levels, each topic named in every language of the product.
-- The list starts empty: a new help desk gets its first topics when it is set up
-- (core/src/migrations.rs), so that a database already there gets none.

-- Managing topics is a permission of its own. No role is changed: the roles there before the
-- upgrade, the default one included, do not get it, while the Administrator, which stores none,
-- allows it as it allows every other.
ALTER TABLE roles
    DROP CONSTRAINT roles_permissions_check,
    ADD CONSTRAINT roles_permissions_check CHECK (permissions <@ ARRAY[
        'tickets.work', 'tickets.reply', 'tickets.open', 'tickets.assign', 'tickets.move',
        'inbox.triage', 'customers.manage', 'catalog.manage', 'topics.manage', 'agents.manage',
        'roles.manage', 'addons.manage', 'mail.view', 'assets.remote_control'
    ]::text[]);

-- Whether `name`, a value of a topic's names, is a name: a string, trimmed and not blank, on one
-- line (no control characters, line ends among them, nor the line and paragraph separators), and
-- at most 100 characters.
CREATE FUNCTION topic_name_is_clean(name jsonb) RETURNS boolean
    LANGUAGE sql IMMUTABLE AS $$
    SELECT coalesce(jsonb_typeof(name) = 'string'
                    AND (name #>> '{}') ~ '^\S(.*\S)?$'
                    AND (name #>> '{}') !~ '[[:cntrl:]\u2028\u2029]'
                    AND char_length(name #>> '{}') <= 100, false)
$$;

CREATE TABLE topics (
    id                  uuid PRIMARY KEY,
    -- None for a topic at the top of the list.
    parent_id           uuid REFERENCES topics (id),
    -- Its name in each language of the product, {"en": "...", "it": "..."}: English and Italian,
    -- both required, and no other language until the product speaks it.
    names               jsonb NOT NULL CHECK (
        CASE WHEN jsonb_typeof(names) = 'object'
             THEN names - 'en' - 'it' = '{}'::jsonb
                  AND topic_name_is_clean(names -> 'en')
                  AND topic_name_is_clean(names -> 'it')
             ELSE false
        END),
    -- Whether requesters may choose it in the portal.
    seen_by_requesters  boolean NOT NULL DEFAULT true,
    -- A retired topic stays on the tickets that have it and is given to no other.
    retired_at          timestamptz,
    created_at          timestamptz NOT NULL DEFAULT now(),
    CHECK (parent_id <> id)
);

-- Topics under the same parent, or at the top, have different names in each language, ignoring
-- case. An index per language, so that the core says in which language the name is taken; a
-- language the product adds later gets its own.
CREATE UNIQUE INDEX topics_name_en ON topics (parent_id, lower(names ->> 'en')) NULLS NOT DISTINCT;
CREATE UNIQUE INDEX topics_name_it ON topics (parent_id, lower(names ->> 'it')) NULLS NOT DISTINCT;

-- The list is at most three levels deep: the topics above a topic, the topic and the levels under
-- it make at most three, whether it is added or put under another parent. The topics above are
-- locked while they are counted, so that one moved meanwhile is counted where it ends up, and a
-- topic moved waits for those being added under it. Walking up stops past three, so that it ends
-- even on a parent under the topic itself, which such a count always refuses.
CREATE FUNCTION topics_three_levels() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    above   integer := 0;
    below   integer := 0;
    current uuid := NEW.parent_id;
BEGIN
    WHILE current IS NOT NULL AND above < 3 LOOP
        above := above + 1;
        SELECT parent_id INTO current FROM topics WHERE id = current FOR SHARE;
    END LOOP;
    IF TG_OP = 'UPDATE' THEN
        WITH RECURSIVE under (id, depth) AS (
            SELECT id, 1 FROM topics WHERE parent_id = NEW.id
            UNION ALL
            SELECT t.id, u.depth + 1 FROM topics t JOIN under u ON t.parent_id = u.id
            WHERE u.depth < 3
        )
        SELECT coalesce(max(depth), 0) INTO below FROM under;
    END IF;
    IF above + 1 + below > 3 THEN
        RAISE EXCEPTION 'topics go at most three levels deep'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'topics_three_levels';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER topics_three_levels BEFORE INSERT OR UPDATE OF parent_id ON topics
    FOR EACH ROW EXECUTE FUNCTION topics_three_levels();
