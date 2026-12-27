-- What is known about a place today: closed, closed for a time, hours, fees, booking. Each row has
-- the page that says so. aurora-collector loads the rows that the owner approved.
-- Every statement can run twice, for the same reason as in 010.

CREATE TABLE IF NOT EXISTS tb_place_fact (
    id                BIGSERIAL   PRIMARY KEY,
    place_id          INT         NOT NULL REFERENCES tb_place(id) ON DELETE CASCADE,
    -- closed = for good, paused = for a time, partial = only a part can be visited
    kind              TEXT        NOT NULL
        CHECK (kind IN ('closed', 'paused', 'partial', 'open', 'hours', 'fee', 'booking')),
    -- The sentence to show
    text              TEXT        NOT NULL CHECK (btrim(text) <> ''),
    -- First and last day on which it is true, in Korea. NULL = not known, no limit.
    starts_on         DATE,
    ends_on           DATE,
    source_url        TEXT        NOT NULL CHECK (source_url ~ '^https?://'),
    -- The text of the link: 휴관을 알린 기사 보기
    source_label      TEXT        NOT NULL CHECK (btrim(source_label) <> ''),
    source_kind       TEXT        NOT NULL CHECK (source_kind IN ('official', 'press', 'other')),
    checked_on        DATE        NOT NULL,
    recheck_on        DATE        NOT NULL,
    -- One run of the collector
    batch_id          TEXT        NOT NULL,
    decided_by        TEXT        NOT NULL,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- The batch whose rows took the place of this one. Undoing that batch sets it back to NULL.
    replaced_batch_id TEXT,
    -- When the batch was undone. A row is in use when this and replaced_batch_id are NULL.
    undone_at         TIMESTAMPTZ,
    CHECK (ends_on >= starts_on)
);

-- A place can be paused until one day and partial, or paused again, from another.
CREATE UNIQUE INDEX IF NOT EXISTS uq_place_fact
    ON tb_place_fact(place_id, kind, (COALESCE(starts_on, DATE '-infinity')))
    WHERE undone_at IS NULL AND replaced_batch_id IS NULL;
CREATE INDEX IF NOT EXISTS idx_place_fact_batch ON tb_place_fact(batch_id);
