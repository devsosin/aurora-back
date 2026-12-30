-- Sign-ups and new passwords wait here for the code that was sent by mail, for at most a day.
-- Every statement can run twice, for the same reason as in 010.

CREATE TABLE IF NOT EXISTS tb_mail_code (
    -- SHA-256 of the id that only the browser has
    id_hash       BYTEA        PRIMARY KEY,
    email         VARCHAR(255) NOT NULL,
    -- For a sign-up; NULL for a new password
    password_hash VARCHAR(255),
    -- The text of the consent, if the person agreed to it with the sign-up
    ad_wording    TEXT,
    -- For a new password; NULL also if the address has no account
    user_id       BIGINT       REFERENCES tb_user(id) ON DELETE CASCADE,
    -- SHA-256 of the id and the code; NULL if no code was sent, so that none is ever right
    code_hash     BYTEA,
    code_at       TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    tries         SMALLINT     NOT NULL DEFAULT 0,
    created_at    TIMESTAMPTZ  NOT NULL DEFAULT NOW()
);

-- Mails per day, for the limit of all together
CREATE TABLE IF NOT EXISTS tb_mail_day (
    day  DATE    PRIMARY KEY,
    sent INTEGER NOT NULL
);

-- When the owner of the address proved it with a code. NULL for the accounts from before.
ALTER TABLE tb_user ADD COLUMN IF NOT EXISTS email_verified_at TIMESTAMPTZ;
