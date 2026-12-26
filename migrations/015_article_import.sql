-- Lets the collector add a batch of reviewed posts, and undo it.
-- Every statement can run twice, for the same reason as in 010.

-- Whether the author was in the city for the first time or had been there before.
-- NULL = the post does not say.
ALTER TABLE tb_article_metadata
    ADD COLUMN IF NOT EXISTS visit_type VARCHAR(10) CHECK (visit_type IN ('first', 'repeat')),
    -- TRUE = an earlier article has the same link. Only for rows older than this file: they stay
    -- as they are, because bookmarks and links point at them.
    ADD COLUMN IF NOT EXISTS is_duplicate BOOLEAN NOT NULL DEFAULT FALSE;

UPDATE tb_article_metadata a SET is_duplicate = TRUE
WHERE NOT a.is_duplicate
  AND EXISTS (SELECT 1 FROM tb_article_metadata e WHERE e.link = a.link AND e.id < a.id);

-- One article per link from now on, also against the links that are already there.
CREATE UNIQUE INDEX IF NOT EXISTS uq_article_link
    ON tb_article_metadata(link) WHERE NOT is_duplicate;

-- History of added articles, like tb_place_change_log. Ids have no foreign key, so the history
-- outlives the rows it describes. No text of a post goes there.
CREATE TABLE IF NOT EXISTS tb_article_change_log (
    id         BIGSERIAL   PRIMARY KEY,
    kind       TEXT        NOT NULL CHECK (kind IN ('import', 'undo')),
    article_id BIGINT      NOT NULL,
    -- One run of the collector. An undo row carries the id of the batch it reverts.
    batch_id   TEXT        NOT NULL,
    -- For an import: the link, and the IDs of its place links with their places.
    detail     JSONB       NOT NULL DEFAULT '{}',
    decided_by TEXT        NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Finds a batch, and stops the same change from being logged twice in it.
CREATE UNIQUE INDEX IF NOT EXISTS uq_article_change_log_batch
    ON tb_article_change_log(batch_id, article_id, kind);
CREATE INDEX IF NOT EXISTS idx_article_change_log_article ON tb_article_change_log(article_id);
