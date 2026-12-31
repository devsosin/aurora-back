# 배포

이미지는 GitHub Actions 가 만들어 `ghcr.io/devsosin/aurora-back` 에 올리고, 서버는 받기만 한다.

| 태그 | 뜻 |
|---|---|
| `<커밋 SHA 40자>` | `main` 의 그 커밋. CI 를 통과하면 올라가고 바뀌지 않는다. amd64 와 arm64 를 모두 담는다 |
| `production` | 운영에 쓰는 이미지. `Deploy` 워크플로만 옮긴다. 서버의 compose 파일은 이 태그를 쓴다 |

`main` 에 병합해도 배포되지 않는다. **배포하면 새 마이그레이션이 운영 DB 에 적용되므로** 사람이 직접 시작한다.

서버에 레지스트리 토큰은 필요 없다. 저장소와 이미지가 공개라서 로그인 없이 받는다. 이미지에는 비밀값이 없고, 설정은 서버의 환경변수로만 넣는다.

## 배포하기

1. 새 마이그레이션이 있으면 먼저 DB 를 백업한다. 서버에서:

   ```bash
   docker exec <DB 컨테이너> pg_dump -U <DB 사용자> -Fc <DB 이름> > ~/aurora-$(date +%F).dump
   ```

2. 워크플로를 시작한다. GitHub 의 Actions → Deploy → Run workflow 에서 SHA 를 넣어도 같다.

   ```bash
   gh workflow run deploy.yml -R devsosin/aurora-back -f sha=<커밋 SHA 40자>
   ```

3. `DEPLOY_OVER_SSH` 를 켜지 않았으면 서버에서 직접 받는다.

   ```bash
   docker compose -f <compose 파일> pull <서비스>
   docker compose -f <compose 파일> up -d --no-deps <서비스>
   ```

   켰으면 워크플로가 같은 일을 하고, 컨테이너가 20초 동안 떠 있는지와 공개 API 응답까지 확인한다. 실패해도 자동으로 되돌리지 않는다.

## 마이그레이션별로 할 일

모두 위의 "배포하기" 순서를 따른다. 백업이 먼저다.

앱 계정에는 `GRANT` 가 필요 없다. 서버가 시작할 때 `DATABASE_URL` 의 계정으로 테이블을 만들어서, 그 계정이 테이블의 주인이 된다. 새 테이블에 쓰는 **다른** 계정(수집기)만 권한을 따로 준다.

### 018 `tb_place_fact`: 폐업, 휴업, 시간, 요금, 예약

- 테이블만 만든다. 비어 있으면 API 는 전과 같은 답에 `status`(`null`)와 `facts`(`[]`)만 더해 준다. 지금 화면은 이 값을 쓰지 않으므로 화면보다 먼저 배포해도 된다.
- 수집기의 `load-facts` 보다 **먼저** 배포한다.

배포한 뒤 확인한다.

```bash
docker exec <DB 컨테이너> psql -U <DB 사용자> <DB 이름> -c \
  "SELECT version, success FROM _sqlx_migrations WHERE version >= 18" -c \
  "SELECT tableowner FROM pg_tables WHERE tablename = 'tb_place_fact'"
curl -s https://aurora.sosin.biz/v1/places/73 | grep -o '"facts":\[[^]]*\]'    # "facts":[]
```

18 이 `t` 이고, 주인이 `DATABASE_URL` 의 계정이면 된다.

`load-facts` 를 처음 실행하기 전에, 테이블 주인 계정으로 수집기 계정에 권한을 준다.

```sql
BEGIN;
GRANT SELECT, INSERT, UPDATE (undone_at, replaced_batch_id) ON tb_place_fact TO <수집기 계정>;
GRANT USAGE ON SEQUENCE tb_place_fact_id_seq TO <수집기 계정>;
COMMIT;
```

이전 이미지로 돌아가면 폐업한 곳이 추천에 다시 나온다. 테이블과 내용은 그대로 두면 된다.

### 019 `tb_place_report`: 방문자 제보

- 테이블만 만든다. 장소, 답, 날짜마다 개수만 저장하고 IP, 기기, 글은 저장하지 않는다. nginx 접속 기록의 IP 는 지금처럼 남는다.
- 제보는 화면을 바꾸지 않는다. `GET /v1/reports` 가 마지막으로 확인한 날 **뒤의** 개수를 준다. 확인한 날은 `tb_place_fact` 의 `checked_on` 이다. 그래서 확인했더니 그대로였던 곳도 행(`open` 등)을 새로 넣어야 제보가 목록에서 빠진다.
- **제보 버튼이 있는 화면보다 먼저** 배포하고, 아래 nginx 규칙도 화면보다 먼저 넣는다.

배포한 뒤 확인한다. 없는 장소로 시험하므로 아무것도 저장되지 않는다.

```bash
docker exec <DB 컨테이너> psql -U <DB 사용자> <DB 이름> -c \
  "SELECT version, success FROM _sqlx_migrations WHERE version >= 18" -c \
  "SELECT tableowner FROM pg_tables WHERE tablename = 'tb_place_report'"
curl -s https://aurora.sosin.biz/v1/reports                                       # []
curl -s -o /dev/null -w '%{http_code}\n' -H 'Content-Type: application/json' \
  -d '{"answer":"same"}' https://aurora.sosin.biz/v1/places/0/reports             # 404
```

#### nginx: 제보는 IP 마다 1분에 5건 (처음 한 번)

nginx 는 다른 서비스도 함께 처리한다. 그래서 **재시작하지 않고**, `nginx -t` 를 통과했을 때만 reload 한다.

1. 컨테이너가 보는 설정과 서버의 파일이 같은지 확인하고 백업한다. `diff` 가 무언가를 출력하면 멈춘다.

   ```bash
   cd <nginx.conf 가 있는 폴더>
   docker exec <nginx 컨테이너> cat /etc/nginx/conf.d/default.conf | diff - nginx.conf && echo 같음
   cp nginx.conf nginx.conf.bak-$(date +%Y%m%d-%H%M%S)
   cp nginx.conf nginx.conf.new
   ```

2. `nginx.conf.new` 의 맨 위, 모든 `server` 블록 **밖에** 넣는다.

   ```nginx
   # 제보를 보내는 요청만 센다. 나머지는 값이 비어서 이 제한을 받지 않는다.
   map "$request_method $uri" $report_client {
       "~^POST /v1/places/[^/]+/reports" $binary_remote_addr;
       default "";
   }
   limit_req_zone $report_client zone=place_reports:1m rate=5r/m;
   ```

3. 오로라의 `/v1` 에 이미 있는 `limit_req` 줄(분당 100건) **바로 아래에** 넣는다. 있던 줄은 지우지 않는다. 근처에 `limit_req_status` 가 이미 있으면 둘째 줄은 뺀다.

   ```nginx
   limit_req zone=place_reports burst=4 nodelay;
   limit_req_status 429;
   ```

4. 파일을 갈아 끼우지 말고 내용만 덮어쓴다. `mv` 로 바꾸면 컨테이너는 예전 파일을 계속 본다.

   ```bash
   diff nginx.conf nginx.conf.new          # 바꾼 곳만 나오는지 확인
   cat nginx.conf.new > nginx.conf
   docker exec <nginx 컨테이너> nginx -t && docker exec <nginx 컨테이너> nginx -s reload
   ```

   `nginx -t` 가 실패하면 reload 되지 않고 이전 설정으로 계속 동작한다. 바로 백업으로 되돌린다: `cat nginx.conf.bak-<시각> > nginx.conf`

5. 확인한다. 404 가 다섯 번 나온 뒤 429 가 나오고, 다른 주소는 200 이어야 한다.

   ```bash
   for i in 1 2 3 4 5 6 7; do curl -s -o /dev/null -w '%{http_code} ' -H 'Content-Type: application/json' \
     -d '{"answer":"same"}' https://aurora.sosin.biz/v1/places/0/reports; done; echo
   curl -s -o /dev/null -w '%{http_code}\n' https://aurora.sosin.biz/v1/reports
   ```

한 번에 5건까지 받고, 그 뒤로는 12초마다 1건을 받는다.

### 020 ~ 023: 이메일 로그인, 일정 저장, 메일 코드, 광고 수신 동의

- 020 `tb_user_session`, 021 `tb_user_trip`, 022 `tb_mail_code`·`tb_mail_day`, 023 `tb_ad_consent`. `tb_user` 에는 열 세 개를 더한다. 모두 더하기만 하고, 있던 계정과 북마크 테이블은 그대로다.
- 소셜 로그인과 북마크 API 는 없어진다. 지금 화면은 둘 다 쓰지 않는다.
- 가입과 비밀번호 재설정은 메일로 받은 코드가 있어야 한다. 메일 설정이 없으면 이 두 가지만 닫히고 나머지는 동작한다.

#### 이번 배포 순서

1. DB 를 백업한다("배포하기" 1번).
2. 있던 계정을 센다(아래 "있던 계정 세기").
3. nginx 가 `X-Real-IP` 를 넘기는지 확인하고, 없으면 넣는다(아래 "방문자의 IP 넘기기"). 수신거부 링크의 token 이 접속 기록에 남지 않게 한다(아래 "수신거부 링크를 접속 기록에서 빼기").
4. Gmail 계정을 준비한다(아래 "Gmail 준비").
5. 백엔드 컨테이너의 환경변수에 넣는다. 저장소에는 넣지 않는다.

   ```bash
   SMTP_HOST=smtp.gmail.com
   SMTP_PORT=465
   SMTP_USER=<Gmail 주소>
   SMTP_PASSWORD=<앱 비밀번호 16자, 공백 없이>
   ```

   `MAIL_FROM_ADDRESS`(기본 `SMTP_USER`), `MAIL_FROM_NAME`(기본 `오로라`), `MAIL_DAILY_LIMIT`(기본 200)은 바꿀 때만 넣는다. compose 의 `environment:` 가 변수를 하나씩 적는 방식이면 거기에도 이름을 더해야 컨테이너에 들어간다.
6. `RUST_LOG` 에 `aurora_back` 이 있으면 `backend=debug,tower_http=debug` 로 바꾸거나 변수를 지운다. 그대로 두면 메일 실패가 로그에 남지 않는다.
7. 배포한다("배포하기" 2번과 3번).
8. 시험 메일을 보낸다. `sent` 가 나오고, 보낸 사람이 `오로라` 인 메일이 도착해야 한다.

   ```bash
   docker exec <백엔드 컨테이너> backend send-test-mail <받을 주소>
   ```

9. 아래 "배포한 뒤 확인" 을 실행한다.
10. 아래 "보관 기간 지키기" 를 설정한다.
11. 로그인 버튼이 있는 화면은 이 모든 것이 끝난 뒤에 배포한다.

`JWT_SECRET`, `JWT_EXPIRY_HOURS`, `LOGIN_PROVIDERS`, `OAUTH_REDIRECT_BASE`, `FRONTEND_REDIRECT_URL`, `ALLOWED_REDIRECT_URLS`, `GOOGLE_CLIENT_*`, `KAKAO_CLIENT_*`, `NAVER_CLIENT_*` 는 더 이상 읽지 않는다. 이전 이미지로 돌아가려면 `JWT_SECRET` 이 필요하므로, 되돌릴 일이 없다고 판단한 뒤에 지운다. `ALLOWED_ORIGINS` 는 로컬 개발용이라 운영에서는 설정하지 않는다.

#### Gmail 준비

2026-12-30 에 Google 문서로 확인했다: [SMTP 서버](https://knowledge.workspace.google.com/admin/gmail/send-email-from-a-printer-scanner-or-app), [앱 비밀번호](https://support.google.com/accounts/answer/185833), [보내기 한도](https://support.google.com/mail/answer/22839), [다른 주소로 보내기](https://support.google.com/mail/answer/22370).

1. 보내는 데만 쓸 개인 Gmail 계정을 정한다. 회사·학교 계정이나 고급 보호를 켠 계정에서는 앱 비밀번호를 못 만들 수 있다.
2. Google 계정의 보안에서 2단계 인증을 켠다. 보안 키만 등록하면 앱 비밀번호가 나오지 않는다.
3. <https://myaccount.google.com/apppasswords> 에서 앱 비밀번호를 만들어 공백 없이 `SMTP_PASSWORD` 에 넣는다.
4. 다른 주소로 보내고 싶을 때만: Gmail 설정의 "계정" 탭, "다른 주소에서 메일 보내기" 에 그 주소를 더하고 확인 메일의 링크를 누른다. 그다음 `MAIL_FROM_ADDRESS` 에 넣는다. **이 계정의 주소나 확인된 별칭이 아니면 Gmail 이 보낸 사람 주소를 계정 주소로 바꾼다.**

알아 둘 것:

- **Google 계정의 비밀번호를 바꾸면 앱 비밀번호가 없어진다.** 새로 만들어 넣고 컨테이너를 다시 만든다.
- Gmail 은 하루에 500통까지 보낼 수 있고, 넘으면 1~24시간 막힌다. 앱은 DB 의 자정부터 세므로 24시간 안에 이틀 치가 들어올 수 있다. 그래서 기본값이 200이다. 250을 넘기지 않는다.
- 포트는 465(처음부터 TLS)나 587(STARTTLS)이다. 서버 회사가 465 를 막아 두었으면 `SMTP_PORT=587` 로 바꾼다.
- 보낸 메일이 그 계정의 보낸편지함에 받는 주소와 함께 쌓일 수 있다. 앱에서 계정을 삭제해도 여기서는 지워지지 않는다. 30일 안에 지우는 방법은 아래 "보관 기간 지키기".

메일이 오지 않으면 로그를 본다. 받는 주소는 남지 않는다.

```bash
docker logs --since 1h <백엔드 컨테이너> 2>&1 | grep mail
```

| 로그 | 뜻 |
|---|---|
| `no mail settings` | 변수가 컨테이너에 들어가지 않았다 |
| `wrong mail settings` | 뒤에 나온 변수가 없거나 값이 잘못됐다 |
| `answered 535`, `answered 534` | 로그인 실패. 앱 비밀번호가 틀렸거나 없어졌다 |
| `answered 550`, `answered 421`, `answered 454` | Gmail 이 거절했다. 하루 한도를 넘었거나 잠시 막혔을 수 있다 |
| `no answer in time`, `no connection` | 서버에서 그 포트로 나갈 수 없다. 다른 포트를 써 본다 |
| `the daily limit of mails is reached` | `MAIL_DAILY_LIMIT` 만큼 보냈다. 자정에 풀린다 |

#### 배포 전: 있던 계정 세기

읽기만 한다.

```bash
docker exec -e PGOPTIONS='-c default_transaction_read_only=on' <DB 컨테이너> psql -U <DB 사용자> <DB 이름> -c "
  SELECT CASE WHEN password_hash IS NULL THEN 'social only' ELSE 'password' END AS kind,
         oauth_provider, count(*)
  FROM tb_user GROUP BY 1, 2 ORDER BY 1, 2" -c "
  SELECT count(*) AS same_address_twice
  FROM (SELECT 1 FROM tb_user GROUP BY lower(email) HAVING lower(email) IS NOT NULL AND count(*) > 1) t"
```

- `password`: 전에 쓰던 비밀번호로 그대로 로그인한다.
- `social only`: 비밀번호가 없다. 비밀번호 재설정에서 메일로 받은 코드로 첫 비밀번호를 정한다. 같은 이메일로 가입하려고 하면 이미 계정이 있다는 메일이 간다.
- `same_address_twice`: 대소문자만 다른 이메일로 만든 계정의 수. 0이 아니면 로그인은 비밀번호가 있는 쪽, 그다음 모두 소문자로 저장된 쪽을 쓴다.

#### nginx: 방문자의 IP 넘기기 (처음 한 번)

앱은 비밀번호를 보내는 요청을 IP 마다 15분에 30번까지 받는다. IP 는 **`X-Real-IP` 헤더**에서만 읽는다.

1. 지금 설정에 있는지 본다.

   ```bash
   docker exec <nginx 컨테이너> nginx -T 2> /dev/null | grep -nE 'location|proxy_pass|proxy_set_header'
   ```

2. 오로라의 `/v1` 을 처리하는 `location` 안에 아래 줄이 없으면 넣는다. 바깥(`server`)에만 있을 때도, 이 `location` 안에 다른 `proxy_set_header` 가 있으면 물려받지 않으므로 안에 넣는다. 파일을 백업하고 바꾸는 방법은 위의 019 와 같다.

   ```nginx
   proxy_set_header X-Real-IP $remote_addr;
   ```

3. `location /v1/auth/ { return 404; }` 를 넣어 두었다면 지운다.

이 줄이 없으면:

- 브라우저가 보낸 `X-Real-IP` 가 그대로 앱에 온다. 값을 바꿔 가며 IP 제한을 피할 수 있다. 계정마다 틀린 비밀번호 10번 제한은 그래도 동작한다.
- 헤더가 없는 요청은 **모두 한 사람으로** 센다. 전체 방문자가 비밀번호 요청은 15분에 30번, 코드 메일은 하루 20통을 나눠 쓰게 되어 다른 사람의 로그인과 가입까지 막힌다.

앞에 CDN 이나 다른 proxy 가 있으면 `$remote_addr` 는 그 서버의 IP 다. 그때는 nginx 의 `real_ip` 설정이 먼저 필요하다.

앱의 포트가 인터넷에 바로 열려 있으면 nginx 를 거치지 않고 헤더를 꾸밀 수 있다. **서버 밖에서** 아래가 실패해야 한다. 포트는 `docker port <백엔드 컨테이너>` 로 본다.

```bash
curl --max-time 5 http://<서버 주소>:<포트>/v1/reports
```

#### nginx: 수신거부 링크를 접속 기록에서 빼기 (처음 한 번)

광고 메일의 수신거부 링크(`/v1/ad-consent/withdraw?token=...`)의 token 은 바뀌지 않는다. 접속 기록을 읽을 수 있는 사람은 그 token 으로 남의 동의를 철회할 수 있다. 앱의 로그에는 남지 않지만 nginx 는 기본으로 query 까지 기록한다.

1. 지금 기록하는 파일과 형식을 본다.

   ```bash
   docker exec <nginx 컨테이너> nginx -T 2> /dev/null | grep -nE 'access_log|server_name'
   ```

2. `nginx.conf` 의 맨 위, 모든 `server` 블록 **밖에** 넣는다.

   ```nginx
   map $uri $keeps_query {
       /v1/ad-consent/withdraw 0;
       default 1;
   }
   ```

3. 오로라의 `server` 블록 안에 넣는다. 파일 경로와 형식(`main`)은 1번에서 본 것을 그대로 쓴다. 형식이 적혀 있지 않았으면 `combined` 다. 그 블록에 이미 `access_log` 줄이 있으면 더하지 말고 그 줄 끝에 `if=$keeps_query` 만 붙인다.

   ```nginx
   access_log /var/log/nginx/access.log main if=$keeps_query;
   ```

   파일을 백업하고, `nginx -t` 뒤에 reload 하는 방법은 위의 019 와 같다. 오로라의 `location` 안에 `access_log` 가 따로 있으면 거기에도 `if=$keeps_query` 를 붙인다.

4. 확인한다. 둘째 명령이 `0` 이어야 한다.

   ```bash
   curl -s -o /dev/null "https://aurora.sosin.biz/v1/ad-consent/withdraw?token=access-log-test"
   docker logs --since 1m <nginx 컨테이너> 2>&1 | grep -c access-log-test
   ```

   접속 기록을 파일로 남기면 둘째 명령 대신 `grep -c access-log-test <그 파일>` 로 본다.

#### 배포한 뒤 확인

계정을 만들거나 바꾸지 않는다. 마지막 요청은 주소의 형식이 틀려서 메일도 보내지 않는다.

```bash
docker exec <DB 컨테이너> psql -U <DB 사용자> <DB 이름> -c \
  "SELECT version, success FROM _sqlx_migrations WHERE version >= 20"                      # 20 ~ 23 이 t
A=https://aurora.sosin.biz
curl -s -o /dev/null -w '%{http_code}\n' $A/v1/me                                         # 401
curl -s -o /dev/null -w '%{http_code}\n' -X POST $A/v1/auth/login                         # 403
curl -s -o /dev/null -w '%{http_code}\n' -H "Origin: $A" -H 'Content-Type: application/json' \
  -d '{"email":"nobody@example.com","password":"wrong password"}' $A/v1/auth/login        # 401
curl -s -o /dev/null -w '%{http_code}\n' $A/v1/auth/oauth/google                          # 404
curl -s -o /dev/null -w '%{http_code}\n' "$A/v1/ad-consent/withdraw?token=x"               # 404
curl -s -H "Origin: $A" -H 'Content-Type: application/json' \
  -d '{"email":"x","password":"xxxxxxxx"}' $A/v1/auth/signup                               # INVALID_EMAIL
```

셋째 요청이 403 이면 nginx 가 `Origin` 헤더를 지우거나 바꾸는 것이다. 마지막이 `SIGNUP_CLOSED` 면 메일 설정이 없거나 잘못된 것이다.

광고 수신 동의와 철회의 처리 결과는 14일 안에 메일로 알려야 한다. 실패하면 앱이 6시간 간격으로 다시 보내지만 14일이 지나면 멈춘다. 가끔 확인한다. 0 이어야 한다.

```sql
SELECT count(*) FROM tb_ad_consent WHERE notified_at IS NULL AND decided_at < NOW() - interval '3 days';
```

비밀번호를 잊은 사람은 화면에서 메일로 코드를 받아 직접 바꾼다. 운영자가 할 일은 없다.

이전 이미지로 돌아가면 새 로그인과 일정 저장이 멈추고, 전의 로그인 API 가 다시 열린다. 테이블과 내용은 그대로 두면 된다. 다시 새 이미지로 바꾸면 로그인과 일정이 이어진다.

## 보관 기간 지키기 (가입을 열기 전에)

개인정보 처리방침에는 접속 기록 3개월, DB 백업 30일, 보낸 메일 30일이 지나면 자동으로 지운다고 적혀 있다. 아래 세 가지를 **한 번씩** 설정해야 그 말이 맞게 된다.

### 접속 기록: 3개월

먼저 로그가 어디에 있는지 본다. 모두 읽기만 한다.

```bash
sudo docker inspect -f '{{.Name}} {{.HostConfig.LogConfig.Type}}' aurora-nginx-1 aurora-backend-1   # logging driver
sudo docker exec aurora-nginx-1 sh -c 'nginx -T 2>/dev/null | grep -E "access_log|error_log"'       # nginx 가 쓰는 파일
```

| 경우 | 확인하는 명령 | 이렇게 나오면 해당 | 할 일 |
|---|---|---|---|
| A. docker 가 파일로 보관 | `sudo docker exec aurora-nginx-1 ls -l /var/log/nginx` | driver 가 `json-file` 이나 `local` 이고, 로그가 `/dev/stdout`, `/dev/stderr` 로 연결된 링크 | 아래 "journald 로 옮기기" |
| B. 서버의 폴더에 파일 | `sudo docker inspect -f '{{range .Mounts}}{{.Source}} -> {{.Destination}}{{println}}{{end}}' aurora-nginx-1 \| grep /var/log` | 줄이 나옴 | 아래 "파일이면" 과 "journald 로 옮기기"(backend 의 로그) |
| C. 컨테이너 안의 파일 | `sudo docker exec aurora-nginx-1 find /var/log -name '*.log*' -type f` | B 가 아닌데 파일이 나옴 | 그 `access_log` 를 `/var/log/nginx/access.log` 로 바꾸면 A 가 된다 |
| D. 이미 journald | 위의 첫 명령 | driver 가 `journald` | "journald 로 옮기기" 의 2번만 |

docker 가 파일로 보관하는 로그는 [크기와 개수로만 지울 수 있고 기간으로는 못 지운다](https://docs.docker.com/engine/logging/drivers/json-file/). 그래서 기간으로 지우는 journald 로 옮긴다. `docker logs` 는 [그대로 쓸 수 있다](https://docs.docker.com/engine/logging/drivers/journald/).

**같이 쓰는 다른 서비스에도 영향이 있다.**

- nginx 는 다른 서비스도 처리하므로 **그 서비스의 접속 기록도** journald 로 가고 같은 기간 뒤에 지워진다.
- journald 의 보관 기간은 서버 전체에 적용된다. 그보다 오래된 시스템 로그도 지워지고, **지워진 로그는 되살릴 수 없다.**
- nginx 컨테이너를 새로 만드는 동안 두 서비스가 잠깐 끊긴다.

#### journald 로 옮기기

1. nginx 컨테이너 안에서만 바뀐 파일이 있는지 본다. 컨테이너를 새로 만들면 없어진다. 인증서(`/etc/letsencrypt` 등)나 설정 파일이 `A`, `C` 로 나오면 **멈춘다.** `/var/cache`, `/run` 아래는 괜찮다.

   ```bash
   sudo docker diff aurora-nginx-1
   ```

2. journald 의 보관 기간을 정한다. 파일 하나에 1주까지 담고 10주가 지난 파일을 지우므로, 가장 오래된 기록도 3개월을 넘지 않는다([`MaxRetentionSec`, `MaxFileSec`](https://www.freedesktop.org/software/systemd/man/latest/journald.conf.html)).

   ```bash
   sudo mkdir -p /etc/systemd/journald.conf.d
   printf '[Journal]\nStorage=persistent\nMaxRetentionSec=10week\nMaxFileSec=1week\n' | sudo tee /etc/systemd/journald.conf.d/aurora-retention.conf
   sudo systemctl restart systemd-journald
   ```

3. compose 파일을 복사해 두고, `nginx` 와 `backend` 서비스에 넣는다. `logging:` 이 이미 있으면 바꾼다.

   ```yaml
       logging:
         driver: journald
   ```

4. 두 컨테이너만 새로 만든다. 예전 로그 파일은 이때 함께 지워진다. compose 파일에 아직 적용하지 않은 다른 수정이 있으면 함께 적용되므로 먼저 확인한다.

   ```bash
   sudo docker exec aurora-nginx-1 nginx -t && sudo docker compose -p aurora -f <compose 파일> up -d --no-deps --force-recreate backend nginx
   ```

#### 파일이면

경우 B 에서만 한다. `/etc/logrotate.d/aurora-nginx` 를 만든다. `<로그 폴더>` 의 파일이 다른 서비스의 것이면 그 파일도 함께 지워지는지 보고 정한다.

```text
<로그 폴더>/*.log {
    weekly
    rotate 10
    maxage 70
    missingok
    sharedscripts
    postrotate
        docker exec aurora-nginx-1 nginx -s reopen
    endscript
}
```

`sudo logrotate -d /etc/logrotate.d/aurora-nginx` 로 바꾸지 않고 미리 본다.

#### 확인

```bash
sudo docker inspect -f '{{.Name}} {{.HostConfig.LogConfig.Type}}' aurora-nginx-1 aurora-backend-1   # journald
curl -s -o /dev/null https://aurora.sosin.biz/v1/reports
sudo journalctl CONTAINER_NAME=aurora-nginx-1 -n 3 --no-pager                                        # 방금 요청이 보인다
sudo systemd-analyze cat-config systemd/journald.conf | grep -E '^(Storage|Max)'                     # 뒤에 나온 값이 쓰인다
cat /etc/logrotate.d/rsyslog                                                                         # weekly, rotate 4 처럼 12주 안
```

마지막은 Ubuntu 가 journald 의 내용을 `/var/log/syslog` 에도 적기 때문이다. 그 파일이 12주 넘게 남는 설정이면 줄인다. 3개월이 지난 뒤에는 `sudo journalctl CONTAINER_NAME=aurora-nginx-1 -o short-iso --no-pager | head -1` 의 날짜가 3개월 안이어야 한다.

#### 되돌리기

compose 파일에서 `logging:` 을 지우고(또는 복사해 둔 것으로 바꾸고) 4번을 다시 실행한다. 보관 기간은 `sudo rm /etc/systemd/journald.conf.d/aurora-retention.conf && sudo systemctl restart systemd-journald`. 지워진 로그는 돌아오지 않는다.

### DB 백업: 30일

`scripts/ship.py` 의 정리는 배포에 성공했을 때만, 개수로 지운다. 배포가 없으면 오래된 백업이 계속 남는다. 그래서 서버의 cron 이 매일 [`scripts/prune-backups.sh`](scripts/prune-backups.sh) 를 실행한다.

- 홈 폴더의 `aurora-*.dump` 와 `keep-*.dump` 가운데 29일이 지난 것을 지운다. **이름을 `keep-` 으로 바꾼 백업도 지운다.**
- 가장 새로운 `aurora-*.dump` 는 남긴다. 그것이 29일이 지났으면 새 백업(`aurora-auto-…`)을 먼저 만들고 지운다. 새 백업에 실패하면 남겨 둔다.
- 나이는 파일의 수정 시각으로 센다. 백업을 복사할 때는 `cp -p` 를 쓴다.

#### 설정

`main` 에 병합한 뒤 서버에서 실행한다. 둘째 줄은 지울 것을 보여 주기만 한다.

```bash
curl -fsSL -o ~/prune-backups.sh https://raw.githubusercontent.com/devsosin/aurora-back/main/scripts/prune-backups.sh
bash ~/prune-backups.sh --dry-run
(crontab -l 2>/dev/null | grep -v prune-backups; echo '17 4 * * * /bin/bash $HOME/prune-backups.sh >> $HOME/prune-backups.log 2>&1') | crontab -
```

스크립트가 다루지 않는 백업이 있는지 한 번 찾는다. 서비스 DB 의 것이면 지우거나 홈 폴더로 옮긴다(`aurora-` 로 시작하는 이름, `mv`). 백업을 내려받았던 컴퓨터에서도 찾아 지운다.

```bash
sudo find / -xdev \( -name '*.dump' -o -name '*.dump.part' -o -name '*.sql.gz' \) -printf '%TY-%Tm-%Td %p\n' 2>/dev/null
```

서버 회사의 자동 스냅샷을 켜 두었으면 그 안에도 DB 가 있다. 보관 기간을 30일 이하로 정한다.

#### 확인

```bash
crontab -l | grep prune-backups
tail -n 5 ~/prune-backups.log        # 설정한 다음 날부터. 매일 "newest backup:" 줄이 남고 FAILED 가 없어야 한다
ls -l --time-style=long-iso ~/*.dump # 30일이 지난 파일이 없어야 한다
```

실패해도 알림은 오지 않는다. 가끔 로그를 본다.

#### 되돌리기

`crontab -l | grep -v prune-backups | crontab -`. 지운 백업은 돌아오지 않는다.

### 보낸 메일: 30일

앱의 메일은 SMTP 로 보내서 그 Gmail 계정의 보낸편지함에 남는다.

| 방법 | 판단 (2026-12-31) |
|---|---|
| [Apps Script 를 매일 실행](https://developers.google.com/apps-script/guides/triggers/installable) | **쓴다.** 서버를 바꾸지 않고, 메일마다 제목, 보낸 사람 이름, 헤더를 확인할 수 있다 |
| 백엔드의 IMAP 작업 | 만들지 않는다. 코드가 늘고, 서버가 메일함 전체를 읽고 지울 수 있게 된다 |
| [Vault 보관 규칙](https://knowledge.workspace.google.com/vault/retention/how-retention-works) | 쓰지 않는다. Google Workspace 의 [Vault 관리자만](https://support.google.com/vault/answer/2990828) 정할 수 있고, 규칙을 잘못 정하면 대표의 메일까지 지워진다 |

[`scripts/gmail-cleanup.gs`](scripts/gmail-cleanup.gs) 는 **셋이 모두 맞는 메일만** 다룬다: 보낸 사람 이름이 `오로라`, 제목이 앱의 제목과 똑같음, 앱이 붙이는 `Auto-Submitted: auto-generated` 헤더. 직접 쓴 메일과 답장(`Re:`, `Fwd:`)은 남는다.

보낸 지 21일이 지나면 휴지통으로 옮기고, 28일이 지나면 완전히 삭제한다. Gmail 은 [휴지통에 들어간 지 30일 뒤에](https://support.google.com/mail/answer/7401) 지우므로 휴지통에 맡기면 늦다. 완전 삭제는 [되돌릴 수 없고](https://developers.google.com/workspace/gmail/api/reference/rest/v1/users.messages/delete), 그래서 스크립트는 Gmail 전체 권한을 요청한다.

#### 설정

1. **앱 메일을 보내는 계정**(`SMTP_USER`)으로 <https://script.google.com> 에서 새 프로젝트를 만든다.
2. `Code.gs` 의 내용을 지우고 `scripts/gmail-cleanup.gs` 를 붙여 넣고 저장한다. `MAIL_FROM_NAME` 을 바꿨으면 `SENDER_NAME` 도 바꾼다.
3. 왼쪽 "서비스" 옆의 `+` 에서 **Gmail API** 를 [추가한다](https://developers.google.com/apps-script/guides/services/advanced). 이름은 `Gmail` 그대로 둔다.
4. 함수에서 `preview` 를 골라 실행하고 권한을 허용한다. "확인하지 않은 앱" 화면은 직접 만든 스크립트라서 나온다([개인 용도는 확인을 받지 않아도 된다](https://support.google.com/cloud/answer/13464323)). "고급" 에서 계속한다.
5. 실행 로그를 본다. 앱의 메일만 `kept`, `trashed`, `deleted` 로 나오고 아무것도 바뀌지 않는다. `notOfApp` 은 검색에 걸렸지만 건드리지 않는 메일의 수다. 시험 메일을 먼저 보냈으면(`send-test-mail`) `kept` 가 1 이상이어야 한다. 0 이면 멈춘다.
6. `install` 을 골라 한 번 실행한다. 매일 새벽 4시쯤 `cleanUp` 이 돈다.

#### 확인

- 왼쪽 "트리거" 에 `cleanUp` 하나가 있고, "실행" 에 매일 성공이 남는다. 실패하면 Google 이 [메일로 알려 준다](https://developers.google.com/apps-script/guides/triggers/installable).
- 5주 뒤 Gmail 에서 `from:me subject:오로라 older_than:30d in:anywhere` 를 검색해 앱의 메일이 없어야 한다.
- 앱에 메일 종류를 더하면 스크립트의 `SUBJECTS` 를 고치고 다시 붙여 넣는다. 저장소의 테스트는 저장소의 파일만 확인한다.

#### 되돌리기

`uninstall` 을 실행하면 멈춘다. 휴지통에 있는 메일은 Gmail 에서 "받은편지함으로 이동" 으로 되살린다. `install` 되어 있으면 다음 날 다시 옮기므로 먼저 멈춘다. 완전히 삭제한 메일은 돌아오지 않는다.

#### 스크립트가 지우지 않는 것

- 주소가 틀려 돌아온 메일(`from:mailer-daemon`)에는 받는 주소가 들어 있다. 한 달에 한 번 찾아서 앱의 메일에 대한 것만 완전히 삭제한다.
- 받은 사람의 답장. 문의 메일처럼 다룬다.

## 되돌리기

위 명령에 이전 SHA 를 넣는다. 이전 SHA 는 Actions 의 Deploy 실행 목록 제목에 있다. GitHub 를 쓸 수 없으면 서버에서:

```bash
I=ghcr.io/devsosin/aurora-back; docker pull $I:<이전 SHA> && docker tag $I:<이전 SHA> $I:production && docker compose -f <compose 파일> up -d --no-deps <서비스>
```

- 이미지만 돌아가고 DB 스키마는 그대로다. 그래서 마이그레이션은 이전 코드가 계속 동작하도록 작성한다(추가만 하고, 지우거나 이름을 바꾸지 않는다).
- **GHCR 이전에 만든 이미지**는 모르는 마이그레이션이 DB 에 있으면 시작하지 않는다. 첫 배포에 새 마이그레이션이 없으면 문제가 없다.

## 서버 준비 (한 번)

1. 지금 쓰는 compose 파일을 복사해 둔다.
2. 백엔드 서비스에서 `build:` 를 지우고 `image: ghcr.io/devsosin/aurora-back:production` 으로 바꾼다. DB 서비스는 건드리지 않는다.
3. 앱은 컨테이너 안에서 3000 번 포트를 쓴다. `ports:` 의 왼쪽(호스트) 번호는 nginx 가 보는 지금 값을 유지한다.
4. 환경변수가 모두 들어가는지 확인한다. 필수는 `DATABASE_URL` 하나이고 나머지는 `README.md` 와 예시 환경 파일에 있다. 예전 이미지 안에 환경 파일이 들어 있었다면 그 값을 서버로 옮겨야 한다.

## GitHub 설정

SSH 없이 쓰면 아무것도 등록하지 않아도 된다. SSH 로 배포하려면 Settings → Environments → `production` 에 등록한다. variable 을 secret 으로 등록하면 빈 값으로 읽힌다.

| 이름 | 종류 | 뜻 |
|---|---|---|
| `DEPLOY_OVER_SSH` | variable | `true` 면 워크플로가 서버에 접속해 교체한다 |
| `DEPLOY_SERVICE` | variable | compose 파일의 백엔드 서비스 이름 |
| `DEPLOY_SSH_PORT` | variable | 선택. SSH 포트, 기본 22 |
| `DEPLOY_DOCKER_SUDO` | variable | 선택. docker 에 sudo 가 필요하면 `true`(비밀번호 없는 sudo 여야 한다) |
| `DEPLOY_SSH_HOST` | secret | 서버 주소 |
| `DEPLOY_SSH_USER` | secret | SSH 사용자 |
| `DEPLOY_SSH_KEY` | secret | 배포 전용 개인 키. 공개 키는 서버의 `authorized_keys` 에 넣는다 |
| `DEPLOY_SSH_KNOWN_HOSTS` | secret | `ssh-keyscan <서버 주소>` 결과. 서버의 지문과 한 번 비교한 뒤 넣는다 |
| `DEPLOY_COMPOSE_FILE` | secret | compose 파일의 전체 경로 |

이미지를 올리는 데는 GitHub 가 실행마다 주는 `GITHUB_TOKEN` 을 쓰므로 등록할 것이 없다. 같은 화면의 Required reviewers 를 켜면 배포 전에 승인을 한 번 더 받는다.
