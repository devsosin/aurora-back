CREATE TABLE tb_user (
    id              BIGSERIAL    PRIMARY KEY,
    email           VARCHAR(255) UNIQUE NOT NULL,
    oauth_provider  VARCHAR(20)  NOT NULL DEFAULT 'local',
    oauth_id        VARCHAR(100) UNIQUE NOT NULL,
    nickname        VARCHAR(50)  NOT NULL,
    profile_image_url VARCHAR(255),
    password_hash   VARCHAR(255),
    created_at      TIMESTAMPTZ  NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_user_email ON tb_user(email);
