-- The name as search compares it, stored: normalizing every name on every search was most of its
-- time. Rewrites tb_place, so reads and writes of that table wait; about 12,000 rows, about a second.
ALTER TABLE tb_place
    ADD COLUMN IF NOT EXISTS name_norm TEXT GENERATED ALWAYS AS (place_name_norm(name)) STORED;
