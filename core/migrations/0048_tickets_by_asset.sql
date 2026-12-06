-- The ticket list filtered by an asset, and the number of an asset's tickets that are not closed,
-- which every read of assets gives, look up the tickets linking an asset: the primary key leads
-- with the ticket.
CREATE INDEX ticket_assets_asset ON ticket_assets (asset_id);
