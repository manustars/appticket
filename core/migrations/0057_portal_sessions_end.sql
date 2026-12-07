-- A requester's portal sessions end at once when they depart, are moved to another customer or
-- merged, or their customer is offboarded (docs/domain-rules.md, "Portal"; ADR 0017). Sessions
-- opened before this version did not end so, and which requesters moved since cannot be told:
-- every requester signs in to the portal again.
DELETE FROM requester_sessions;
