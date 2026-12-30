-- Consent to advertising mail, for the proof that article 50 of the Network Act puts on the sender.
-- Every decision is a new row, never a change; the last one counts. All go with the account.
-- Every statement can run twice, for the same reason as in 010.

CREATE TABLE IF NOT EXISTS tb_ad_consent (
    id              BIGSERIAL   PRIMARY KEY,
    user_id         BIGINT      NOT NULL REFERENCES tb_user(id) ON DELETE CASCADE,
    agreed          BOOLEAN     NOT NULL,
    -- What the person agreed to, or withdrew from, word for word
    wording         TEXT        NOT NULL,
    -- signup, account or link
    source          VARCHAR(10) NOT NULL,
    decided_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- The mail about the result, due 14 days after the decision
    notified_at     TIMESTAMPTZ,
    notice_tried_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS idx_ad_consent_user ON tb_ad_consent(user_id, id);

-- For the link in a mail that withdraws the consent without a login
ALTER TABLE tb_user ADD COLUMN IF NOT EXISTS withdraw_token UUID NOT NULL DEFAULT gen_random_uuid();
CREATE UNIQUE INDEX IF NOT EXISTS idx_user_withdraw_token ON tb_user(withdraw_token);
