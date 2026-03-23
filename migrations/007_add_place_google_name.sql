-- Google Places API의 공식 displayName을 별도 컬럼으로 분리
-- name: 서비스에서 사용할 이름 (한글 우선)
-- google_name: Google Places API가 반환한 원어 명칭
ALTER TABLE tb_place ADD COLUMN google_name VARCHAR(255);
