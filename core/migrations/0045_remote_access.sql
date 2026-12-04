-- Remote access (docs/domain-rules.md, "Add-ons"; ADR 0014): opening it needs a permission of the
-- role, controlling assets remotely, and every remote session and refused attempt is recorded.

-- No role is changed: the roles there before the upgrade, the default one included, do not get the
-- new permission, while the Administrator, which stores none, allows it as it allows every other.
ALTER TABLE roles
    DROP CONSTRAINT roles_permissions_check,
    ADD CONSTRAINT roles_permissions_check CHECK (permissions <@ ARRAY[
        'tickets.work', 'tickets.reply', 'tickets.open', 'tickets.assign', 'tickets.move',
        'inbox.triage', 'customers.manage', 'catalog.manage', 'agents.manage', 'roles.manage',
        'addons.manage', 'mail.view', 'assets.remote_control'
    ]::text[]);

-- The record of remote sessions: one row per attempt to open remote access, written before the
-- add-on is asked for a link and completed once, with the link's end and the add-on's identifier
-- for it, or with why it was refused; a session is then ended once, by the add-on's call. A
-- session whose end never comes ended at the link's end, which reading it says. A row with the
-- link's end is a remote session; one without is an attempt, refused or still being opened.
CREATE TABLE remote_sessions (
    id                uuid PRIMARY KEY,
    agent_id          uuid NOT NULL REFERENCES agents (id),
    asset_id          uuid NOT NULL REFERENCES assets (id),
    -- The asset's customer when the attempt was made.
    customer_id       uuid NOT NULL REFERENCES customers (id),
    view              text NOT NULL CHECK (view IN ('desktop', 'terminal', 'files')),
    -- The add-on asked; none when the attempt was refused before the add-on named was found to
    -- reach the asset.
    addon             text REFERENCES addons (name),
    -- The ticket it was opened from, if any.
    ticket_id         uuid REFERENCES tickets (id),
    started_at        timestamptz NOT NULL DEFAULT now(),
    refused           text CHECK (refused IN (
        'no_permission', 'no_customer_access', 'asset_retired', 'customer_offboarded',
        'addon_switched_off', 'addon_unavailable', 'not_offered', 'not_on_ticket',
        'device_offline', 'addon_no_rights', 'addon_error')),
    -- The add-on's identifier for the session, such as the tool's share, with the link's end. An
    -- attempt refused as the add-on's failure keeps it without the link's end when the add-on made
    -- a link the core did not hand over, so that the share in the tool is matched to the attempt.
    addon_session_id  text CHECK (addon_session_id ~ '^\S(.*\S)?$'
                                  AND char_length(addon_session_id) <= 255),
    link_ends_at      timestamptz,
    -- Set by the add-on's call that the session ended, before the link's end.
    ended_at          timestamptz,
    CHECK (addon_session_id IS NULL OR addon IS NOT NULL),
    CHECK (link_ends_at IS NULL OR (addon_session_id IS NOT NULL AND refused IS NULL)),
    CHECK (addon_session_id IS NULL OR link_ends_at IS NOT NULL
           OR refused IS NOT DISTINCT FROM 'addon_error'),
    CHECK (ended_at IS NULL OR link_ends_at IS NOT NULL)
);

-- The add-on ends a session by its identifier, which names one session or attempt of that
-- add-on.
CREATE UNIQUE INDEX remote_sessions_addon_session ON remote_sessions (addon, addon_session_id)
    WHERE addon_session_id IS NOT NULL;
CREATE INDEX remote_sessions_started ON remote_sessions (started_at DESC);
CREATE INDEX remote_sessions_ticket ON remote_sessions (ticket_id) WHERE ticket_id IS NOT NULL;

-- Nobody changes or deletes the record: what is written stays, and what is still missing (the
-- outcome, then the end) is written once. The outcome is the refusal, the add-on's identifier and
-- the link's end together.
CREATE FUNCTION remote_sessions_append_only() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP <> 'UPDATE' THEN
        RAISE EXCEPTION 'the record of remote sessions is never changed nor deleted'
            USING ERRCODE = 'integrity_constraint_violation';
    END IF;
    IF (NEW.id, NEW.agent_id, NEW.asset_id, NEW.customer_id, NEW.view, NEW.addon, NEW.ticket_id,
        NEW.started_at)
       IS DISTINCT FROM (OLD.id, OLD.agent_id, OLD.asset_id, OLD.customer_id, OLD.view, OLD.addon,
                         OLD.ticket_id, OLD.started_at)
       OR ((OLD.refused IS NOT NULL OR OLD.addon_session_id IS NOT NULL)
           AND (NEW.refused, NEW.addon_session_id, NEW.link_ends_at)
               IS DISTINCT FROM (OLD.refused, OLD.addon_session_id, OLD.link_ends_at))
       OR (OLD.ended_at IS NOT NULL AND NEW.ended_at IS DISTINCT FROM OLD.ended_at) THEN
        RAISE EXCEPTION 'the record of remote sessions is never changed nor deleted'
            USING ERRCODE = 'integrity_constraint_violation';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER remote_sessions_append_only BEFORE UPDATE OR DELETE ON remote_sessions
    FOR EACH ROW EXECUTE FUNCTION remote_sessions_append_only();
CREATE TRIGGER remote_sessions_not_truncated BEFORE TRUNCATE ON remote_sessions
    FOR EACH STATEMENT EXECUTE FUNCTION remote_sessions_append_only();
