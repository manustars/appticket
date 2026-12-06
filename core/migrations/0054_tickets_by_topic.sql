-- The agents' ticket list filters by topic, a topic including the topics under it
-- (docs/domain-rules.md, "Topics"): it looks up the tickets of a few topics.
CREATE INDEX tickets_topic ON tickets (topic_id) WHERE topic_id IS NOT NULL;
