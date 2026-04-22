
.env

```
DB_HOST=db
DB_PORT=5432
DB_FORWARD_PORT=3567
DB_USER=test
DB_PASSWORD=1234
DB_DATABASE=test_db
GOOGLE_API_KEY=
DATABASE_URL=postgres://test:1234@localhost:3567/test_db
JWT_SECRET=your-super-secret-key-change-this-in-production
JWT_EXPIRY_HOURS=24
RUST_LOG=aurora_back=debug,tower_http=debug

# 구글로그인
GOOGLE_CLIENT_ID=
GOOGLE_CLIENT_SECRET=

# 카카오 로그인
KAKAO_CLIENT_ID=
KAKAO_CLIENT_SECRET=

# 네이버 로그인
NAVER_CLIENT_ID=
NAVER_CLIENT_SECRET=

OAUTH_REDIRECT_BASE=http://localhost:3001
FRONTEND_REDIRECT_URL=https://aurora.com/oauth/callback
```