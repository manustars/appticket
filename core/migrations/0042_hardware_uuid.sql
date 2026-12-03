-- An asset's hardware UUID (docs/domain-rules.md, "Add-ons"): the system UUID a computer's firmware
-- reports (SMBIOS), which identifies the machine across systems. Its source supplies it; the core
-- stores none for a value that is not a UUID or is a placeholder firmware reports, which identify
-- no machine. Existing assets have none until their source supplies one.

ALTER TABLE assets
    ADD COLUMN hardware_uuid uuid CHECK (hardware_uuid NOT IN (
        '00000000-0000-0000-0000-000000000000',
        'ffffffff-ffff-ffff-ffff-ffffffffffff',
        '03000200-0400-0500-0006-000700080009'));

-- So that link proposals can look for a customer's assets with the same hardware UUID.
CREATE INDEX assets_customer_hardware_uuid ON assets (customer_id, hardware_uuid)
    WHERE hardware_uuid IS NOT NULL;
