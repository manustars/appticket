-- How requesters sign in to the portal (docs/domain-rules.md, "Portal"; ADR 0017): whether they
-- can with an e-mail link, kept by the product and changed with the command line as whether agents
-- can with a local password is; and how each of their sessions was opened, so that signing out of
-- one opened through the identity provider for requesters ends the provider's session too.

-- Whether requesters can sign in with a link sent by e-mail. The command line switches it off
-- only while an identity provider for requesters is configured, which voids the links not yet
-- followed and ends the sessions opened with one. Should the provider later be gone from the
-- deployment, the core lets requesters in with links all the same, so that they always have a way
-- in, and keeps the switch as it is for when a provider is configured again.
ALTER TABLE installation_settings ADD COLUMN portal_email_link boolean NOT NULL DEFAULT true;

-- How the session was opened: with an e-mail link, or through the identity provider for
-- requesters. The sessions open now count as opened with a link: signing out of one opened through
-- the provider ends only the portal's session, as before. The default stays so that a core of the
-- previous version, still serving while a new one starts or after going back to it, keeps opening
-- the sessions it knows.
ALTER TABLE requester_sessions ADD COLUMN opened_with text NOT NULL DEFAULT 'email_link'
    CHECK (opened_with IN ('email_link', 'openid_connect'));
-- The ID token of a sign-in through the identity provider for requesters, kept only to end the
-- provider's session too when the requester signs out, and gone with the session. In plain text,
-- as the agents' is (migration 0044): it opens nothing in the help desk, is short-lived at the
-- provider, and is deleted at sign-out and soon after the session ends.
ALTER TABLE requester_sessions ADD COLUMN id_token text
    CHECK (id_token IS NULL OR (opened_with = 'openid_connect' AND id_token <> ''));
