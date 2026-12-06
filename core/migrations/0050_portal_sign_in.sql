-- Requesters sign in to the portal with a link sent by e-mail (docs/domain-rules.md, "Portal";
-- ADR 0017), into sessions of their own, apart from the agents'.

-- The language the portal speaks to the requester, and writes their sign-in links in: taken from
-- their browser at their first sign-in, then as they choose. Empty until they first sign in.
ALTER TABLE requesters ADD COLUMN portal_language text CHECK (portal_language IN ('en', 'it'));

-- Signed-in requesters, by the rules of the agents' sessions (ADR 0013): they end with the browser,
-- whose cookie carries no expiry, and the core ends them a time after the requester's last
-- activity or a maximum after they opened. Only a hash of the session token is stored. A merge
-- removes the requester merged away, and their sessions with them.
CREATE TABLE requester_sessions (
    token_hash      bytea PRIMARY KEY,
    requester_id    uuid NOT NULL REFERENCES requesters (id) ON DELETE CASCADE,
    -- The address the requester signed in with.
    address         text NOT NULL,
    created_at      timestamptz NOT NULL,
    -- When the requester last did something in the session; the portal's own refreshes do not
    -- count.
    last_active_at  timestamptz NOT NULL
);

CREATE INDEX requester_sessions_requester ON requester_sessions (requester_id);

-- Links sent to sign in, each valid once until it ends, 15 minutes after it was asked for. Only a
-- hash of the link's token is stored; a link followed is deleted, and one that ended is deleted
-- with the e-mail that carried it, if still queued.
CREATE TABLE portal_sign_in_links (
    token_hash    bytea PRIMARY KEY,
    requester_id  uuid NOT NULL REFERENCES requesters (id) ON DELETE CASCADE,
    -- The address the link was sent to, which the requester then signs in with.
    address       text NOT NULL,
    created_at    timestamptz NOT NULL,
    ends_at       timestamptz NOT NULL,
    CHECK (ends_at > created_at)
);

CREATE INDEX portal_sign_in_links_requester ON portal_sign_in_links (requester_id);
CREATE INDEX portal_sign_in_links_end ON portal_sign_in_links (ends_at);

-- The e-mail that carries a sign-in link, queued until the loop that delivers the outbox sends it,
-- with the outbox's retries. It is no message of any ticket. Its text holds the link's token in
-- clear, so it is deleted once sent, and with its link when that ends unsent.
CREATE TABLE portal_sign_in_mail (
    link_token_hash  bytea PRIMARY KEY
                     REFERENCES portal_sign_in_links (token_hash) ON DELETE CASCADE,
    from_address     text NOT NULL,
    from_name        text,
    to_address       text NOT NULL,
    subject          text NOT NULL,
    body_text        text NOT NULL,
    created_at       timestamptz NOT NULL,
    send_attempts    integer NOT NULL DEFAULT 0,
    last_error       text,
    -- When a failed e-mail is tried again; empty means as soon as possible.
    next_attempt_at  timestamptz
);
