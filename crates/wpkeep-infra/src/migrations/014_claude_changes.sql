-- What Claude wanted to change, and what came of it. Both are empty for a
-- question that only reads.
ALTER TABLE claude_asked ADD COLUMN change TEXT;
ALTER TABLE claude_asked ADD COLUMN outcome TEXT;
