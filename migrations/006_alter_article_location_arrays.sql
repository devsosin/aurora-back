-- country, city는 여러 지역을 커버하는 아티클을 위해 TEXT[] 로 변경
ALTER TABLE tb_article_metadata
    ALTER COLUMN country TYPE TEXT[] USING CASE WHEN country IS NULL THEN NULL ELSE ARRAY[country] END,
    ALTER COLUMN city    TYPE TEXT[] USING CASE WHEN city    IS NULL THEN NULL ELSE ARRAY[city]    END;

DROP INDEX IF EXISTS idx_article_country;
DROP INDEX IF EXISTS idx_article_city;

CREATE INDEX idx_article_country ON tb_article_metadata USING GIN(country);
CREATE INDEX idx_article_city    ON tb_article_metadata USING GIN(city);
