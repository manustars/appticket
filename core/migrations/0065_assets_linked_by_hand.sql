-- Linking by hand (docs/domain-rules.md, "Add-ons"; ADR 0002): for the pair no link proposal
-- matched, agents who manage the catalog link an asset an add-on supplied into another active asset
-- of the same customer that it is. The add-on that is its source becomes linked to the chosen asset
-- with its reference, as when a link proposal is accepted, and the asset is retired: it keeps its
-- source, says which asset it was linked into and who linked it, and loses the reference, which
-- from then on reaches only the chosen asset.

ALTER TABLE assets
    -- The asset it was linked into, of its own customer, and the agent who linked it.
    ADD COLUMN linked_into uuid,
    ADD COLUMN linked_by uuid REFERENCES agents (id),
    ADD CONSTRAINT assets_linked_into_of_customer
        FOREIGN KEY (linked_into, customer_id) REFERENCES assets (id, customer_id),
    ADD CONSTRAINT assets_linked_into_by_an_agent CHECK ((linked_into IS NULL) = (linked_by IS NULL)),
    ADD CONSTRAINT assets_linked_into_another CHECK (linked_into <> id),
    -- An asset linked into another is retired, and keeps its source without a reference.
    ADD CONSTRAINT assets_linked_into_retired CHECK (
        linked_into IS NULL
        OR (retired_at IS NOT NULL AND source_addon IS NOT NULL AND source_ref IS NULL)),
    -- A source comes with its reference, except on an asset linked into another.
    DROP CONSTRAINT assets_check,
    ADD CONSTRAINT assets_source_with_its_reference CHECK (
        (source_addon IS NULL) = (source_ref IS NULL) OR linked_into IS NOT NULL);

-- The assets linked into an asset, to tell an add-on that unlinks itself again that it was linked.
CREATE INDEX assets_linked_into ON assets (linked_into) WHERE linked_into IS NOT NULL;

-- An asset keeps its source and the reference its source knows it by, except that linking it into
-- another takes the reference away; once linked into another, it stays so.
CREATE OR REPLACE FUNCTION assets_keep_their_source() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.source_addon IS NOT NULL
       AND (NEW.source_addon IS DISTINCT FROM OLD.source_addon
            OR (NEW.source_ref IS DISTINCT FROM OLD.source_ref
                AND NOT (NEW.source_ref IS NULL AND OLD.linked_into IS NULL
                         AND NEW.linked_into IS NOT NULL))) THEN
        RAISE EXCEPTION 'an asset keeps its source and the reference its source knows it by'
            USING ERRCODE = 'check_violation';
    END IF;
    IF OLD.linked_into IS NOT NULL
       AND (NEW.linked_into IS DISTINCT FROM OLD.linked_into
            OR NEW.linked_by IS DISTINCT FROM OLD.linked_by) THEN
        RAISE EXCEPTION 'an asset linked into another stays so'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END;
$$;

DROP TRIGGER assets_keep_their_source ON assets;
CREATE TRIGGER assets_keep_their_source
    AFTER UPDATE OF source_addon, source_ref, linked_into, linked_by ON assets
    FOR EACH ROW EXECUTE FUNCTION assets_keep_their_source();

-- The rules of an add-on's references, seen from an asset given a source: an asset without a
-- reference, linked into another, names none.
CREATE OR REPLACE FUNCTION assets_source_not_linked() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.source_addon IS NOT NULL AND NEW.source_ref IS NOT NULL THEN
        PERFORM addon_references_fit(NEW.source_addon, NEW.id, NEW.source_ref);
    END IF;
    RETURN NULL;
END;
$$;

-- A link is made by accepting the link proposal that proposed it, or by hand, from the asset
-- linked into the linked one, whose source is the add-on linked.
ALTER TABLE asset_linked_addons
    ALTER COLUMN proposal_id DROP NOT NULL,
    ADD COLUMN linked_from uuid UNIQUE REFERENCES assets (id),
    ADD CONSTRAINT asset_linked_addons_one_reason CHECK ((proposal_id IS NULL) <> (linked_from IS NULL));

-- A link made by accepting a proposal is checked as before; one made by hand needs the asset it
-- comes from linked into this one, of the add-on linked (locked against changes meanwhile). Both
-- fit the add-on's other references.
CREATE OR REPLACE FUNCTION asset_linked_addons_fit() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.proposal_id IS NOT NULL THEN
        PERFORM 1 FROM asset_link_proposals WHERE id = NEW.proposal_id AND state = 'accepted'
            FOR SHARE;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'a link is made by accepting the link proposal that proposed it'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'asset_linked_addons_accepted';
        END IF;
    ELSE
        PERFORM 1 FROM assets
            WHERE id = NEW.linked_from AND linked_into = NEW.asset_id
              AND source_addon = NEW.addon
            FOR SHARE;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'a link by hand comes from an asset of the add-on linked into this one'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'asset_linked_addons_by_hand';
        END IF;
    END IF;
    PERFORM addon_references_fit(NEW.addon, NEW.asset_id, NEW.reference);
    RETURN NULL;
END;
$$;
