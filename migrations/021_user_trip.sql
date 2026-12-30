-- The trips of an account, each one the document that the frontend works with.
-- Every statement can run twice, for the same reason as in 010.

-- Goes up by one with every change and every deletion of a trip of this account. The new number
-- becomes the rev of that trip.
ALTER TABLE tb_user ADD COLUMN IF NOT EXISTS trip_rev BIGINT NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS tb_user_trip (
    user_id    BIGINT      NOT NULL REFERENCES tb_user(id) ON DELETE CASCADE,
    -- Made by the browser, so it is unique only for one account
    id         VARCHAR(40) NOT NULL,
    rev        BIGINT      NOT NULL,
    doc        JSONB       NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, id)
);
