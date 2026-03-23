-- Allow NULL email for OAuth users who don't expose their email
ALTER TABLE tb_user ALTER COLUMN email DROP NOT NULL;

-- Drop single-column unique on oauth_id (different providers can have same oauth_id)
ALTER TABLE tb_user DROP CONSTRAINT IF EXISTS tb_user_oauth_id_key;

-- Composite unique: one account per (provider, provider_user_id)
ALTER TABLE tb_user ADD CONSTRAINT uq_user_provider UNIQUE (oauth_provider, oauth_id);
