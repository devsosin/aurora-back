CREATE TABLE tb_bookmark_folder (
    id         BIGSERIAL    PRIMARY KEY,
    user_id    BIGINT       NOT NULL REFERENCES tb_user(id) ON DELETE CASCADE,
    name       VARCHAR(100) NOT NULL,
    created_at TIMESTAMPTZ  NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_bookmark_folder_user ON tb_bookmark_folder(user_id);

CREATE TABLE tb_bookmark (
    id            BIGSERIAL   PRIMARY KEY,
    user_id       BIGINT      NOT NULL REFERENCES tb_user(id) ON DELETE CASCADE,
    folder_id     BIGINT      REFERENCES tb_bookmark_folder(id) ON DELETE SET NULL,
    bookmark_type VARCHAR(16) NOT NULL CHECK (bookmark_type IN ('ARTICLE', 'PLACE')),
    article_id    BIGINT      REFERENCES tb_article_metadata(id) ON DELETE CASCADE,
    place_id      INT         REFERENCES tb_place(id) ON DELETE CASCADE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_bookmark_user   ON tb_bookmark(user_id);
CREATE INDEX idx_bookmark_folder ON tb_bookmark(folder_id);
