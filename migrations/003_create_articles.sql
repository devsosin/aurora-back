CREATE TABLE tb_article_metadata (
    id            BIGSERIAL    PRIMARY KEY,
    title         VARCHAR(255) NOT NULL,
    link          VARCHAR(255) NOT NULL,
    summary       TEXT,
    continent     VARCHAR(50),
    country       VARCHAR(100),
    city          VARCHAR(100),
    post_type     VARCHAR(50),
    companion     VARCHAR(50),
    duration      VARCHAR(50),
    budget_level  VARCHAR(50),
    best_season   VARCHAR(50),
    quality       REAL,
    keywords      TEXT[],
    search_vector tsvector,
    created_at    TIMESTAMPTZ  NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_article_search    ON tb_article_metadata USING GIN(search_vector);
CREATE INDEX idx_article_keywords  ON tb_article_metadata USING GIN(keywords);
CREATE INDEX idx_article_continent ON tb_article_metadata(continent);
CREATE INDEX idx_article_country   ON tb_article_metadata(country);
CREATE INDEX idx_article_city      ON tb_article_metadata(city);
CREATE INDEX idx_article_quality   ON tb_article_metadata(quality DESC);

-- Auto-update search_vector from title + summary
CREATE OR REPLACE FUNCTION article_search_vector_update() RETURNS trigger AS $$
BEGIN
    NEW.search_vector :=
        setweight(to_tsvector('simple', coalesce(NEW.title, '')), 'A') ||
        setweight(to_tsvector('simple', coalesce(NEW.summary, '')), 'B');
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER article_search_vector_trigger
    BEFORE INSERT OR UPDATE ON tb_article_metadata
    FOR EACH ROW EXECUTE FUNCTION article_search_vector_update();

-- Theme master table
CREATE TABLE tb_theme (
    id   SMALLSERIAL  PRIMARY KEY,
    name VARCHAR(50)  UNIQUE NOT NULL
);

-- Theme-article mapping with relevance score
CREATE TABLE tb_theme_meta (
    theme_id   SMALLINT NOT NULL REFERENCES tb_theme(id) ON DELETE CASCADE,
    article_id BIGINT   NOT NULL REFERENCES tb_article_metadata(id) ON DELETE CASCADE,
    score      SMALLINT CHECK (score >= 0 AND score <= 100),
    PRIMARY KEY (theme_id, article_id)
);

CREATE INDEX idx_theme_meta_article ON tb_theme_meta(article_id);
