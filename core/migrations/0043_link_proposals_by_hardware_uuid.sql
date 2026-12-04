-- Link proposals by hardware UUID (docs/domain-rules.md, "Add-ons"): an add-on that would create an
-- asset gets a proposal for its customer's asset with the same hardware UUID first, then the same
-- serial number, then the same name. A proposal records the hardware UUID the add-on sent, as the
-- core keeps it, for the agents to compare. Proposals recorded before have none until their add-on
-- sends the asset again.

ALTER TABLE asset_link_proposals
    ADD COLUMN hardware_uuid uuid CHECK (hardware_uuid NOT IN (
        '00000000-0000-0000-0000-000000000000',
        'ffffffff-ffff-ffff-ffff-ffffffffffff',
        '03000200-0400-0500-0006-000700080009')),
    DROP CONSTRAINT asset_link_proposals_matched_by_check,
    ADD CONSTRAINT asset_link_proposals_matched_by_check
        CHECK (matched_by IN ('hardware_uuid', 'serial_number', 'name'));
