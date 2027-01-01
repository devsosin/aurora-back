# aurora-back

Settings are environment variables; `.env.example` has an example.

| Variable | Meaning |
|---|---|
| `DATABASE_URL` | Required |
| `ALLOWED_ORIGINS` | Origins whose pages may change accounts and trips, besides `https://aurora.sosin.biz`. Only for local work |
| `RUST_LOG` | Log filter, `backend=debug,tower_http=debug` if unset |
| `SMTP_HOST`, `SMTP_USER`, `SMTP_PASSWORD` | The mail server and the login for it. Without all three, sign-up and new passwords are closed and everything else works |
| `SMTP_PORT` | 465 if unset: TLS from the first byte. Every other port, such as 587, must offer STARTTLS. Nothing is ever sent without TLS |
| `MAIL_FROM_ADDRESS` | Sender address, `SMTP_USER` if unset. Gmail replaces it unless it is the account itself or one of its verified aliases |
| `MAIL_FROM_NAME` | Sender name, `오로라` if unset |
| `MAIL_DAILY_LIMIT` | Mails per day in total, 200 if unset |

## Accounts and trips

Login takes an e-mail address and a password. A sign-up and a forgotten password need a 6-digit code from a mail: nothing is created or changed before it is right.

1. `signup` or `password-code` answers with a `requestId` and sends the code. The page keeps the id: a code works only together with it.
2. The person types the code on the same page, which calls `signup/verify` or `password-reset`.

- `ALLOWED_ORIGINS`: origins whose pages may change accounts and trips, besides `https://aurora.sosin.biz`. Comma-separated, exact match, without a slash at the end. Use it for local development: `http://localhost:5173`.
- Every `POST`, `PUT` and `DELETE` below needs an `Origin` header with one of these (403 otherwise) and `Content-Type: application/json` (415 otherwise), also without a body. The routes are not open to other sites by CORS, and no answer may be cached.
- The session is the cookie `__Host-aurora_session`. It ends 90 days after its last use and at the latest one year after the login. Safari does not store it on `http://localhost`; Chrome and Firefox do.
- Errors are `{message, error_code}`. Requests without a session answer 401 `UNAUTHORIZED`, a body of another form 400 `BAD_REQUEST`.

| Request | Answer |
|---|---|
| `POST /v1/auth/signup` `{email, password, adConsentVersion?}` | 202 `{requestId, expiresIn}`, the same if the address has an account: only the mail says so. 422 `INVALID_EMAIL`, `PASSWORD_TOO_SHORT` (under 8 characters), `PASSWORD_TOO_LONG` (over 72 bytes of UTF-8), `OLD_CONSENT_TEXT`; 503 `SIGNUP_CLOSED`, `MAIL_FAILED` (send the form again), `MAIL_LIMIT` |
| `POST /v1/auth/signup/resend` `{requestId}` | 202 like the sign-up, with the same id and a new code. 410 `CODE_EXPIRED` (start again); 503 as above |
| `POST /v1/auth/signup/verify` `{requestId, code}` | 201 account and the cookie. 422 `WRONG_CODE` with `triesLeft`; 410 `CODE_EXPIRED`; 409 `EMAIL_TAKEN` |
| `POST /v1/auth/password-code` `{email}` | 202 `{requestId, expiresIn}`, the same without an account; then no mail is sent. 422 `INVALID_EMAIL`; 503 `MAIL_CLOSED`, `MAIL_FAILED` (the mail server is checked at most once a minute, so this can last that long), `MAIL_LIMIT`. To send again, call it again and use the new id |
| `POST /v1/auth/password-reset` `{requestId, code, newPassword}` | 200 account and the cookie. Ends all other sessions. 422 `WRONG_CODE` with `triesLeft`, `PASSWORD_TOO_SHORT`, `PASSWORD_TOO_LONG`; 410 `CODE_EXPIRED` |
| `POST /v1/auth/login` `{email, password}` | 200 account and the cookie. 401 `WRONG_LOGIN` |
| `POST /v1/auth/logout` | 204, also without a session |
| `POST /v1/auth/logout-all` | 204. Ends all sessions of the account, this one too |
| `GET /v1/me` | 200 account |
| `GET /v1/ad-consent` | 200 `{version, text}`: the text that must stand next to the checkbox, word for word |
| `PUT /v1/me/ad-consent` `{agreed, version?}` | 200 account. `version` is needed to agree. 403 `EMAIL_NOT_VERIFIED`; 422 `OLD_CONSENT_TEXT` |
| `POST /v1/me/password` `{password, newPassword}` | 204. Ends all other sessions. 403 `WRONG_PASSWORD`; 422 `PASSWORD_TOO_SHORT`, `PASSWORD_TOO_LONG` |
| `DELETE /v1/me` `{password}` | 204. Removes the account and everything of it. 403 `WRONG_PASSWORD` |
| `GET /v1/trips` | 200 `{trips: [{id, rev, doc}]}` with an `ETag`. 304 if `If-None-Match` has it |
| `PUT /v1/trips/:id` `{baseRev, doc}` | 200 `{rev}`, also if the server has the same document already. 409 `TRIP_CHANGED` with `{rev, doc}` of the server, `rev: 0` and `doc: null` if it has none. 413 `TOO_LARGE`; 422 `TOO_MANY_TRIPS`, `TRIPS_TOO_LARGE`, `OLD_TRIP_VERSION` |
| `DELETE /v1/trips/:id?baseRev=` | 204, also if there is no such trip. 409 like `PUT` |

- The account is `{accountId, email, emailVerified, adConsent, adConsentChangedAt}`. `adConsentChangedAt` is `null` without any decision.
- A code is valid for 10 minutes and 5 tries, then the answer is 410 `CODE_EXPIRED`. A sign-up waits for at most a day (23 hours, removed by an hourly task).
- Mails with a code: 5 per mailbox in 24 hours, separately for sign-ups and new passwords, and 20 per IP in 24 hours, then 429 as below. All mails together: `MAIL_DAILY_LIMIT`, then 503 `MAIL_LIMIT` until midnight of the database.
- A request that sends a code can take about 13 seconds if the mail server does not answer.
- Agreeing to advertising mail: 5 times per account in 24 hours, then 429. Withdrawing is never refused.
- Accounts from before have `emailVerified: false`. They log in with their password as before, but cannot agree to advertising mail until a password code has proven the address. Those that only had a social link set their first password with a code.
- Requests with a password (login, sign-up, password change, account deletion): 10 wrong ones per account and 30 per IP in 15 minutes, then 429 `TOO_MANY_ATTEMPTS` with `retryAfter` in seconds and a `Retry-After` header. If too many wait for a hash: 503 `BUSY`.
- A new trip has `baseRev: 0`. Its `id` has 1 to 40 letters, digits, `-` or `_`. `doc` is an object with the same `id` and `v`, the number of its format, from 1 on. A lower `v` than the stored one is refused.
- Limits: 128 KB per trip as compact JSON, 100 trips and about 2 MB per account.

## Mail

`services/mail.rs` sends through SMTP with [lettre](https://crates.io/crates/lettre): the common crate for it, maintained, and it works on the OpenSSL and tokio that sqlx already brings. The texts are in `services/letter.rs`. `backend send-test-mail <address>` checks the settings.

A failure is logged as `mail "<subject>" was not sent: <reason>`, without the address.

## Consent to advertising mail

Optional and separate: the checkbox is empty at first and nothing else depends on it. The rules are article 50 of the 정보통신망법 and articles 61 to 62-3 of its decree (both as in force since 2026-10-02), and the [guide of KISA](https://www.kisa.or.kr/2060301/form?postSeq=19) (8th edition, November 2026).

- `tb_ad_consent` has a row for every decision with its time and the exact text. A decision is never changed: the sender has to prove a consent.
- The text must say `광고성 정보 수신 동의`: the guide does not accept a consent to "마케팅" or "혜택 알림". For a new text, change `WORDING` in `services/consent.rs` and raise `WORDING_VERSION`.
- After every consent and withdrawal the person gets a mail with the sender, the decision, its date and the result, within 14 days and without advertising. With a sign-up it is part of the welcome mail. A failed one is tried again every 6 hours for 14 days.
- Deleting the account deletes the history too. The act and the decree name no time for which a proof must stay.

There is no code that sends advertising. One that does must:

1. send only to accounts whose last row in `tb_ad_consent` is `agreed`, checked right before sending: a withdrawal counts at once;
2. begin the subject with exactly `(광고)`;
3. have in the body, as text and not in an image, the name of the sender and its e-mail address, phone number and postal address. The e-mail address may be left out if a reply reaches the sender;
4. have in the body, in Korean and English, a link to withdraw without a login: `https://aurora.sosin.biz/v1/ad-consent/withdraw?token=<tb_user.withdraw_token>` (`withdraw_url` in `services/letter.rs`), and the same in the headers `List-Unsubscribe: <link>` and `List-Unsubscribe-Post: List-Unsubscribe=One-Click`;
5. ask every two years, before the day on which the person agreed, with a mail that names the sender, the consent and its date, and how to keep or withdraw it. This one is no advertising and has no `(광고)`. It needs a column for when it was sent;
6. not use the Gmail account of the codes: a block there would close the sign-up too.

The link opens a page with a button, because programs that check mails open links by themselves. The button, or a `POST` from the mail program, withdraws. The token is random and belongs to the account, so there is no signing key to keep, and links in old mails work as long as the account exists.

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

Nothing runs on GitHub for a pull request or a push: run `scripts/verify.sh` yourself. The `Deploy` workflow, started by a person, checks the commit, builds the image if there is none and publishes it to `ghcr.io/devsosin/aurora-back`. Deploying and going back: [DEPLOY.md](DEPLOY.md).

Check the image locally: `scripts/verify.sh --only image`.
