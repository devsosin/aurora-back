-- Logged-in browsers. Only the SHA-256 of the cookie value is kept, and neither an address nor a
-- device. Deleting the row logs the browser out.
-- Every statement can run twice, for the same reason as in 010.

CREATE TABLE IF NOT EXISTS tb_user_session (
    token_hash BYTEA       PRIMARY KEY,
    user_id    BIGINT      NOT NULL REFERENCES tb_user(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- Written once a day
    used_on    DATE        NOT NULL DEFAULT CURRENT_DATE
);

CREATE INDEX IF NOT EXISTS idx_user_session_user ON tb_user_session(user_id);

-- Login ignores the case of an address. Not unique: accounts from before were stored as typed, so
-- two of them can differ only in case.
CREATE INDEX IF NOT EXISTS idx_user_email_lower ON tb_user(lower(email));
