-- Sessions end with the browser, on inactivity and within the day (docs/domain-rules.md, "Signing
-- in"; ADR 0013).

-- Every session open now ends: their cookies were kept by the browser for days, and outlive it.
DELETE FROM agent_sessions;

-- How long a session lasts is no longer fixed when it opens: the core ends it a time after the
-- agent's last activity, or a maximum after it opened, by the installation's settings.
ALTER TABLE agent_sessions DROP COLUMN expires_at;
-- When the agent last did something in the session; the UI's own refreshes do not count.
ALTER TABLE agent_sessions ADD COLUMN last_active_at timestamptz NOT NULL;
-- The ID token of a sign-in through the OpenID Connect identity provider, kept only to end the
-- provider's session too when the agent signs out, and gone with the session.
ALTER TABLE agent_sessions ADD COLUMN id_token text
    CHECK (id_token IS NULL OR (opened_with = 'openid_connect' AND id_token <> ''));
