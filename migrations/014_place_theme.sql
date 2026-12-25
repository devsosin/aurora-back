-- Themes of places as aurora-collector computes them from what people say about each place, and
-- the lines to show. Without an active run the server decides from the articles, as before.
-- Every statement can run twice, for the same reason as in 010.

-- One computation of all places. Going back means making the replaced run active again.
CREATE TABLE IF NOT EXISTS tb_place_theme_run (
    id              BIGSERIAL   PRIMARY KEY,
    -- Version of the rules
    rules           TEXT        NOT NULL,
    is_active       BOOLEAN     NOT NULL DEFAULT FALSE,
    -- The run that was active before. NULL = there was none.
    replaced_run_id BIGINT      REFERENCES tb_place_theme_run(id),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uq_place_theme_run_active
    ON tb_place_theme_run(is_active) WHERE is_active;

CREATE TABLE IF NOT EXISTS tb_place_theme (
    run_id       BIGINT   NOT NULL REFERENCES tb_place_theme_run(id) ON DELETE CASCADE,
    place_id     INT      NOT NULL REFERENCES tb_place(id) ON DELETE CASCADE,
    -- NULL = no theme asked. Every place of the run has this row, also without any line.
    theme_id     SMALLINT REFERENCES tb_theme(id),
    -- 3 the category or the name says it, 2 enough people do, 1 only a hint, 0 no theme asked
    score        SMALLINT NOT NULL CHECK (score BETWEEN 0 AND 3),
    -- People who mention the theme
    author_count INT      NOT NULL,
    -- tb_mentioned_place.id of the lines that give a reason and fit the theme, the best first.
    -- No foreign key: an ID that is gone, or moved to another place, is skipped when read.
    mention_ids  BIGINT[] NOT NULL DEFAULT '{}',
    CHECK ((score = 0) = (theme_id IS NULL))
);

-- An expression instead of NULLS NOT DISTINCT, which needs PostgreSQL 15.
CREATE UNIQUE INDEX IF NOT EXISTS uq_place_theme
    ON tb_place_theme(run_id, place_id, (COALESCE(theme_id, 0)));
