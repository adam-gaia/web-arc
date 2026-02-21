-- Add view count for tracking most viewed archives
ALTER TABLE archives ADD COLUMN view_count INTEGER NOT NULL DEFAULT 0;

-- Index for efficient sorting by view_count
CREATE INDEX idx_archives_view_count ON archives(view_count DESC);
