-- Lets the collector repair wrong article-place links and undo a repair batch.
-- Every statement can run twice: rolling back to a binary without this file means
-- deleting its row from _sqlx_migrations, and the next upgrade applies it again.

-- NULL = the link was removed; the row keeps its sequence and review_context.
ALTER TABLE tb_mentioned_place ALTER COLUMN place_id DROP NOT NULL;

-- History of changes to places and their links. Ids have no foreign key, so the history
-- outlives the rows it describes. Never store original Google values here.
CREATE TABLE IF NOT EXISTS tb_place_change_log (
    id           BIGSERIAL   PRIMARY KEY,
    kind         TEXT        NOT NULL
        CHECK (kind IN ('merge', 'split', 'geo', 'relink', 'unlink', 'undo')),
    -- Place the change is about; for relink and unlink, the old place.
    place_id     INT         NOT NULL,
    -- One run of the collector. An undo row carries the id of the batch it reverts.
    batch_id     TEXT,
    -- tb_mentioned_place.id and its place_id before and after the change.
    mention_id   BIGINT,
    old_place_id INT,
    new_place_id INT,
    reason       TEXT,
    detail       JSONB       NOT NULL DEFAULT '{}',
    decided_by   TEXT        NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),

    -- A link change must hold everything needed to undo it.
    CONSTRAINT ck_place_change_log_link CHECK (
        kind NOT IN ('relink', 'unlink')
        OR (
            batch_id IS NOT NULL
            AND mention_id IS NOT NULL
            AND reason IS NOT NULL
            AND old_place_id IS NOT NULL
            AND place_id = old_place_id
            AND (kind = 'relink') = (new_place_id IS NOT NULL)
            AND new_place_id IS DISTINCT FROM old_place_id
        )
    )
);

-- Finds a batch, and stops the same change from being logged twice in it.
CREATE UNIQUE INDEX IF NOT EXISTS uq_place_change_log_batch
    ON tb_place_change_log(batch_id, mention_id, kind);
CREATE INDEX IF NOT EXISTS idx_place_change_log_place ON tb_place_change_log(place_id);
