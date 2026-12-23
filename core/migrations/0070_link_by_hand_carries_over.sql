-- Linking by hand carries over what else the retired asset had (docs/domain-rules.md, "Add-ons";
-- ADR 0002): the other add-ons linked to it, with their references, and its open link proposals pass
-- to the chosen asset. Only columns are added: what was linked by hand before stays as it is.

-- A link made by a proposal or by hand keeps that reason only on the asset it was made on: on the
-- chosen asset, the reason is the asset it passed from.
ALTER TABLE asset_linked_addons
    ADD COLUMN carried_from uuid REFERENCES assets (id),
    DROP CONSTRAINT asset_linked_addons_one_reason,
    ADD CONSTRAINT asset_linked_addons_one_reason
        CHECK (num_nonnulls(proposal_id, linked_from, carried_from) = 1);

-- A link made by accepting a proposal, or by hand, is checked as before; one that passed from
-- another asset needs that asset linked into this one (locked against changes meanwhile). All fit
-- the add-on's other references.
CREATE OR REPLACE FUNCTION asset_linked_addons_fit() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.proposal_id IS NOT NULL THEN
        PERFORM 1 FROM asset_link_proposals WHERE id = NEW.proposal_id AND state = 'accepted'
            FOR SHARE;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'a link is made by accepting the link proposal that proposed it'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'asset_linked_addons_accepted';
        END IF;
    ELSIF NEW.linked_from IS NOT NULL THEN
        PERFORM 1 FROM assets
            WHERE id = NEW.linked_from AND linked_into = NEW.asset_id
              AND source_addon = NEW.addon
            FOR SHARE;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'a link by hand comes from an asset of the add-on linked into this one'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'asset_linked_addons_by_hand';
        END IF;
    ELSE
        PERFORM 1 FROM assets
            WHERE id = NEW.carried_from AND linked_into = NEW.asset_id
            FOR SHARE;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'a link passes only from an asset linked into this one'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'asset_linked_addons_carried';
        END IF;
    END IF;
    PERFORM addon_references_fit(NEW.addon, NEW.asset_id, NEW.reference);
    RETURN NULL;
END;
$$;

-- An open proposal passed to the chosen asset still says which asset it matched, of the same
-- customer, which what they had in common is about.
ALTER TABLE asset_link_proposals
    ADD COLUMN matched_asset_id uuid,
    ADD CONSTRAINT asset_link_proposals_matched_of_customer
        FOREIGN KEY (matched_asset_id, customer_id) REFERENCES assets (id, customer_id),
    ADD CONSTRAINT asset_link_proposals_matched_another CHECK (matched_asset_id <> asset_id);
