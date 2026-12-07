-- Requesters sign in to the portal through the identity provider for requesters too
-- (docs/domain-rules.md, "Portal"; ADR 0017), beside the agents' (ADR 0008).

-- A sign-in under way is set out from one side, the agents' or the requesters', and comes back to
-- that side only; each side counts the sign-ins under way from an address on its own, so that
-- requesters setting sign-ins out never hold the agents back. Those under way now are all agents',
-- and the default stays so that a core of an earlier version, still serving while a new one
-- starts or after going back to it, keeps setting out the agents' sign-ins it alone knows.
ALTER TABLE identity_provider_sign_ins ADD COLUMN side text NOT NULL DEFAULT 'agents';
DROP INDEX identity_provider_sign_ins_address;
CREATE INDEX identity_provider_sign_ins_address
    ON identity_provider_sign_ins (side, address, expires_at);

-- An identity at the identity provider for requesters, linked to the requester it signs in as:
-- linked by a verified address of theirs the first time, found by the provider's stable
-- identifier from then on, whatever address the provider gives then. A requester has at most one
-- identity per provider. A merge passes the identity of the requester merged away to the one that
-- remains, unless that one has their own at the provider: then it goes with the requester merged
-- away.
CREATE TABLE requester_identities (
    -- The provider: an OpenID Connect issuer URL.
    issuer        text NOT NULL CHECK (btrim(issuer) <> ''),
    -- The provider's stable identifier of the person (OpenID Connect: the `sub` claim).
    subject       text NOT NULL CHECK (subject <> ''),
    requester_id  uuid NOT NULL REFERENCES requesters (id) ON DELETE CASCADE,
    -- The address the identity was linked by: the one the requester signs in with when the
    -- provider's is not verified or not theirs, as long as it is still theirs.
    linked_by     text NOT NULL,
    linked_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (issuer, subject),
    UNIQUE (requester_id, issuer)
);
