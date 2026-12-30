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
   docker exec <DB 컨테이너> pg_dump -U <DB 사용자> -Fc <DB 이름> > aurora-$(date +%F).dump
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

## 쓰지 않는 로그인 API 정리

마이그레이션이 없고 테이블과 그 안의 내용은 그대로다. 위의 "배포하기" 2번부터 따른다. 서버의 환경변수는 바꾸지 않아도 된다.

- 이메일 가입과 로그인(`/v1/auth/signup`, `/v1/auth/login`), 북마크(`/v1/bookmarks*`)가 없어진다. 지금 화면은 쓰지 않는다.
- 소셜 로그인은 `LOGIN_PROVIDERS` 에 적은 제공자만 열린다. **설정하지 않으면 모두 닫힌다.** `kakao`, `google`, `naver` 가 아닌 이름이 있으면 서버가 시작하지 않는다. compose 파일에 `environment:` 로 하나씩 적는 방식이면, 열 때 그 목록에도 더해야 한다.
- 앱의 요청 로그에는 경로만 남는다. nginx 접속 기록은 이 배포와 상관없이 지금과 같다.

배포한 뒤 확인한다. 둘 다 404 여야 한다.

```bash
curl -s -o /dev/null -w '%{http_code}\n' -X POST https://aurora.sosin.biz/v1/auth/signup
curl -s -o /dev/null -w '%{http_code}\n' https://aurora.sosin.biz/v1/auth/oauth/google
```

이전 이미지로 돌아가면 없앤 API 가 다시 열린다.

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
4. 환경변수가 모두 들어가는지 확인한다. 필수는 `DATABASE_URL`, `JWT_SECRET` 이고 나머지는 `README.md` 와 예시 환경 파일에 있다. `JWT_SECRET` 이 바뀌면 모든 사용자가 다시 로그인해야 한다. 예전 이미지 안에 환경 파일이 들어 있었다면 그 값을 서버로 옮겨야 한다.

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
