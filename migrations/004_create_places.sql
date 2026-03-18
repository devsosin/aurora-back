CREATE TABLE tb_place (
    id                SERIAL       PRIMARY KEY,
    google_place_id   VARCHAR(255) UNIQUE NOT NULL,
    name              VARCHAR(255) NOT NULL,
    category          VARCHAR(50)  NOT NULL,
    geom              GEOMETRY(Point, 4326) NOT NULL,
    rating            REAL,
    formatted_address TEXT
);

CREATE INDEX idx_place_geom     ON tb_place USING GIST(geom);
CREATE INDEX idx_place_category ON tb_place(category);

-- Article-place relationship with review context
CREATE TABLE tb_mentioned_place (
    id             BIGSERIAL    PRIMARY KEY,
    article_id     BIGINT       NOT NULL REFERENCES tb_article_metadata(id) ON DELETE CASCADE,
    place_id       INT          NOT NULL REFERENCES tb_place(id) ON DELETE CASCADE,
    sequence       INT,
    review_context VARCHAR(255)
);

CREATE INDEX idx_mentioned_place_article ON tb_mentioned_place(article_id);
CREATE INDEX idx_mentioned_place_place   ON tb_mentioned_place(place_id);
