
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
## Development

The Rust version is pinned in `rust-toolchain.toml` (sqlx 0.7.4 does not compile on newer ones).

Tests need a PostGIS database. Each test creates its own database and applies `migrations/`, so the user needs the `CREATEDB` privilege. Never point it at a real database.

```bash
docker run -d --name aurora-test-db -e POSTGRES_PASSWORD=postgres -p 5433:5432 postgis/postgis:16-3.4
export DATABASE_URL=postgres://postgres:postgres@localhost:5433/postgres

cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
