-- Labels that say at which time of the year a place is best, e.g. autumn leaves, with the posts
-- that say so. aurora-collector loads them from a list that the owner approved.
-- Every statement can run twice, for the same reason as in 010.

CREATE TABLE IF NOT EXISTS tb_season_label (
    id         BIGSERIAL   PRIMARY KEY,
    place_id   INT         NOT NULL REFERENCES tb_place(id) ON DELETE CASCADE,
    season     TEXT        NOT NULL CHECK (season IN ('봄', '여름', '가을', '겨울')),
    -- What there is at that time: 벚꽃
    what       TEXT        NOT NULL CHECK (btrim(what) <> ''),
    -- The sentence to show
    line       TEXT        NOT NULL CHECK (btrim(line) <> ''),
    -- One run of the collector
    batch_id   TEXT        NOT NULL,
    decided_by TEXT        NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- When the batch was undone. NULL = the label is in use.
    undone_at  TIMESTAMPTZ
);

CREATE UNIQUE INDEX IF NOT EXISTS uq_season_label
    ON tb_season_label(place_id, season, what) WHERE undone_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_season_label_batch ON tb_season_label(batch_id);

-- What the posts say. No foreign keys to them, as in 014: evidence of a post or a place link that is
-- gone, or that belongs to another place now, is skipped when read.
CREATE TABLE IF NOT EXISTS tb_season_evidence (
    label_id   BIGINT NOT NULL REFERENCES tb_season_label(id) ON DELETE CASCADE,
    -- tb_article_metadata.id
    article_id BIGINT NOT NULL,
    -- tb_mentioned_place.id, when the stored text of that place link says it.
    mention_id BIGINT,
    -- Otherwise what the post says, in our words.
    line       TEXT CHECK (btrim(line) <> ''),
    CHECK ((mention_id IS NULL) <> (line IS NULL))
);

CREATE UNIQUE INDEX IF NOT EXISTS uq_season_evidence
    ON tb_season_evidence(label_id, article_id, (COALESCE(mention_id, 0)));
