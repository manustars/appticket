-- An asset's page reads its remote sessions and refused attempts, the most recent first, 20 at a
-- time, and asks again every minute: in the order it reads them, the start then the id telling
-- apart those that started at the same time.
CREATE INDEX remote_sessions_asset ON remote_sessions (asset_id, started_at DESC, id DESC);
