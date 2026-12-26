-- A polished line that describes a place, shown instead of the words of one post. The posts keep
-- theirs. aurora-collector loads the lines from a list that the owner approved.
-- Every statement can run twice, for the same reason as in 010.

CREATE TABLE IF NOT EXISTS tb_place_line (
    id         BIGSERIAL   PRIMARY KEY,
    place_id   INT         NOT NULL REFERENCES tb_place(id) ON DELETE CASCADE,
    line       TEXT        NOT NULL CHECK (btrim(line) <> ''),
    -- One run of the collector
    batch_id   TEXT        NOT NULL,
    decided_by TEXT        NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- When the batch was undone. NULL = the line is in use.
    undone_at  TIMESTAMPTZ
);

CREATE UNIQUE INDEX IF NOT EXISTS uq_place_line
    ON tb_place_line(place_id) WHERE undone_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_place_line_batch ON tb_place_line(batch_id);
