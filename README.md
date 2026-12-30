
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
## Accounts and trips

Sign-up and login take an e-mail address and a password. There is no confirmation mail and no reset by mail: `backend reset-password <e-mail>`, run on the server, sets a temporary password ([DEPLOY.md](DEPLOY.md)).

- `ALLOWED_ORIGINS`: origins whose pages may change accounts and trips, besides `https://aurora.sosin.biz`. Comma-separated, exact match, without a slash at the end. Use it for local development: `http://localhost:5173`.
- Every `POST`, `PUT` and `DELETE` below needs an `Origin` header with one of these (403 otherwise) and `Content-Type: application/json` (415 otherwise), also without a body. The routes are not open to other sites by CORS, and no answer may be cached.
- The session is the cookie `__Host-aurora_session`. It ends 90 days after its last use and at the latest one year after the login. Safari does not store it on `http://localhost`; Chrome and Firefox do.
- Errors are `{message, error_code}`. Requests without a session answer 401 `UNAUTHORIZED`, a body of another form 400 `BAD_REQUEST`.

| Request | Answer |
|---|---|
| `POST /v1/auth/signup` `{email, password}` | 201 `{accountId, email}` and the cookie. 409 `EMAIL_TAKEN`; 422 `INVALID_EMAIL`, `PASSWORD_TOO_SHORT` (under 8 characters), `PASSWORD_TOO_LONG` (over 72 bytes of UTF-8) |
| `POST /v1/auth/login` `{email, password}` | 200 `{accountId, email}` and the cookie. 401 `WRONG_LOGIN` |
| `POST /v1/auth/logout` | 204, also without a session |
| `POST /v1/auth/logout-all` | 204. Ends all sessions of the account, this one too |
| `GET /v1/me` | 200 `{accountId, email}` |
| `POST /v1/me/password` `{password, newPassword}` | 204. Ends all other sessions. 403 `WRONG_PASSWORD`; 422 as for the sign-up |
| `DELETE /v1/me` `{password}` | 204. Removes the account and everything of it. 403 `WRONG_PASSWORD` |
| `GET /v1/trips` | 200 `{trips: [{id, rev, doc}]}` with an `ETag`. 304 if `If-None-Match` has it |
| `PUT /v1/trips/:id` `{baseRev, doc}` | 200 `{rev}`, also if the server has the same document already. 409 `TRIP_CHANGED` with `{rev, doc}` of the server, `rev: 0` and `doc: null` if it has none. 413 `TOO_LARGE`; 422 `TOO_MANY_TRIPS`, `TRIPS_TOO_LARGE`, `OLD_TRIP_VERSION` |
| `DELETE /v1/trips/:id?baseRev=` | 204, also if there is no such trip. 409 like `PUT` |

- Requests with a password: 10 wrong ones per account and 30 per IP in 15 minutes, then 429 `TOO_MANY_ATTEMPTS` with `retryAfter` in seconds and a `Retry-After` header. If too many wait for a hash: 503 `BUSY`.
- A new trip has `baseRev: 0`. Its `id` has 1 to 40 letters, digits, `-` or `_`. `doc` is an object with the same `id` and `v`, the number of its format, from 1 on. A lower `v` than the stored one is refused.
- Limits: 128 KB per trip as compact JSON, 100 trips and about 2 MB per account.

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
