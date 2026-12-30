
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
FRONTEND_REDIRECT_URL=https://aurora.sosin.biz/auth/callback
LOGIN_PROVIDERS=
```
## Social login

No screen uses login yet. There is no signup or password login and no bookmark API; their tables stay.

- `LOGIN_PROVIDERS`: providers whose social login is open, comma-separated: `kakao`, `google`, `naver`. Empty if unset. For any other provider the start and callback requests return 404. An unknown name stops the server at start.
- `FRONTEND_REDIRECT_URL`: default frontend callback address. `https://aurora.sosin.biz/auth/callback` if unset.
- `ALLOWED_REDIRECT_URLS`: more allowed callback addresses, comma-separated. Use it for local development.
- `redirect_uri` is accepted only if it equals one of these strings or `https://aurora.sosin.biz/auth/callback` exactly. Otherwise the start request returns 400.
- `OAUTH_REDIRECT_BASE`: public base URL of this server. The login must be started on the same host, because a cookie set at the start is checked in the callback.

## Development

The Rust version is pinned in `rust-toolchain.toml` (sqlx 0.7.4 does not compile on newer ones).

`scripts/verify.sh` runs the local checks. It needs Docker and cargo.

| When | Command | Runs |
|---|---|---|
| Each PR | `scripts/verify.sh --quick` | fmt, clippy, the tests that the change touches compared with `origin/main` (`VERIFY_BASE` overrides). Nothing if no code changed |
| Before a merge, and for any migration | `scripts/verify.sh` | fmt, clippy, all tests, image build, `scripts/smoke-image.sh` |

It stops at the first failure, prints the command that repeats that step (`--only <step>`) and ends with a summary to paste into the PR.

The tests get their own PostGIS container, removed at the end. A `DATABASE_URL` from your shell or `.env` is not used.

To call `cargo test` yourself, set `DATABASE_URL` to a PostGIS database whose user has the `CREATEDB` privilege: each test creates its own database and applies `migrations/`. Never point it at a real database.

## Deployment

Images are built by CI and published to `ghcr.io/devsosin/aurora-back`. Deploying and going back: [DEPLOY.md](DEPLOY.md).

Check the image locally: `scripts/verify.sh --only image`.
