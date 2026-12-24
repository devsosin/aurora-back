#!/usr/bin/env bash
# Local checks. Tests run against a throwaway PostGIS container that is removed at the end.
# Usage: scripts/verify.sh            fmt, clippy, all tests, image build and smoke test
#        scripts/verify.sh --quick    fmt, clippy, the tests touched since origin/main (VERIFY_BASE overrides)
#        scripts/verify.sh --only fmt|clippy|image
#        scripts/verify.sh --only test [cargo test arguments]
set -euo pipefail

cd "$(dirname "$0")/.."

# No step may reach a real database: replaces the caller's value, and a set variable wins over .env.
export DATABASE_URL=postgres://unset@127.0.0.1:1/unset

id=aurora-verify-$$-$RANDOM
db=$id-db
image=$id
summary='' current='' repeat='' started=0

usage() { sed -n '3,6s/^# //p' scripts/verify.sh >&2; exit 2; }

record() { summary+=$(printf '%-7s %5ss  %s' "$current" $((SECONDS - started)) "$1")$'\n'; }

finish() {
    local status=$? commit
    trap '' INT TERM HUP
    docker rm -f -v "$db" > /dev/null 2>&1 || true
    docker image rm "$image" > /dev/null 2>&1 || true
    [ -z "$current" ] || record FAILED
    if [ -n "$summary" ]; then
        commit=$(git rev-parse --short HEAD)
        [ -z "$(git status --porcelain)" ] || commit+=' + uncommitted changes'
        printf '\nverify.sh %s, commit %s\n%s' "$mode" "$commit" "$summary"
    fi
    [ -z "$current" ] || printf '\nRepeat only this step: scripts/verify.sh --only %s\n' "$repeat"
    exit "$status"
}

step() { # step <name> <--only arguments> <command...>
    current=$1 repeat=$2 started=$SECONDS
    shift 2
    printf '\n==> %s\n' "$current"
    "$@"
    record ok
    current=''
}

start_db() {
    local host=127.0.0.1 port
    # Inside an agent container, published ports are on the Docker host.
    [ ! -f /.dockerenv ] || host=host.docker.internal
    # The PostGIS image exists for amd64 only.
    docker run -d --platform linux/amd64 --name "$db" -p 127.0.0.1::5432 \
        -e POSTGRES_PASSWORD=postgres postgis/postgis:16-3.4 > /dev/null
    for _ in $(seq 90); do
        # Over TCP: the server that initializes the database listens on the socket only.
        if docker exec "$db" pg_isready -q -h 127.0.0.1 -U postgres; then
            port=$(docker port "$db" 5432/tcp)
            db_url=postgres://postgres:postgres@$host:${port##*:}/postgres
            return 0
        fi
        sleep 1
    done
    docker logs "$db"
    return 1
}

run_tests() { # run_tests [cargo test arguments]
    start_db
    DATABASE_URL=$db_url cargo test --locked "$@"
}

build_image() {
    local queue=''
    ! command -v heavy > /dev/null || queue=heavy
    $queue docker build -t "$image" .
}

fmt() { step fmt fmt cargo fmt --check; }
clippy() { step clippy clippy cargo clippy --all-targets --locked -- -D warnings; }
tests() { step test "test${*:+ $*}" run_tests "$@"; }
image_checks() {
    step image image build_image
    step smoke image scripts/smoke-image.sh "$image"
}

targets=''
add() {
    local t
    for t in "$@"; do
        case " $targets " in *" $t "*) ;; *) targets+=" $t" ;; esac
    done
}

quick() {
    local base changed file code='' all='' src='' args=''
    base=$(git merge-base "${VERIFY_BASE:-origin/main}" HEAD)
    changed=$(git -c core.quotePath=false diff --name-only --no-renames "$base"
        git -c core.quotePath=false ls-files --others --exclude-standard)

    # Which test files cover which sources. A source that is not listed runs everything.
    while IFS= read -r file; do
        case $file in
            migrations/* | Cargo.toml | Cargo.lock | rust-toolchain* | build.rs | .cargo/* | tests/*/*) all=1 ;;
            tests/*.rs)
                file=${file#tests/}
                [ ! -f "tests/$file" ] || add "${file%.rs}"
                ;;
            tests/*) all=1 ;;
            src/services/oauth.rs) src=1; add oauth_account oauth_redirect ;;
            src/*/article.rs | src/*/bookmark.rs) src=1; add unlinked_places ;;
            src/*/place.rs) src=1; add api unlinked_places ;;
            src/*) all=1 ;;
            *) continue ;;
        esac
        code=1
    done <<< "$changed"

    if [ -z "$code" ]; then
        echo "No code change since ${VERIFY_BASE:-origin/main}: nothing to check."
        return
    fi

    fmt
    clippy
    if [ -n "$all" ]; then
        tests
        return
    fi
    if [ -n "$src" ]; then
        args=--lib
        # A test file that the list above does not know yet runs with every source change.
        for file in tests/*.rs; do
            file=$(basename "$file" .rs)
            case $file in api | oauth_account | oauth_redirect | unlinked_places) ;; *) add "$file" ;; esac
        done
    fi
    for file in $targets; do args+=" --test $file"; done
    if [ -z "$args" ]; then
        echo "No test to run for this change."
        return
    fi
    # shellcheck disable=SC2086 # one word per argument
    tests $args
}

trap finish EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

mode=${1:-full}
case $mode in
    full)
        [ $# -eq 0 ] || usage
        fmt
        clippy
        tests
        image_checks
        ;;
    --quick)
        [ $# -eq 1 ] || usage
        quick
        ;;
    --only)
        mode="--only ${2:-}"
        case ${2:-} in
            fmt) fmt ;;
            clippy) clippy ;;
            test) shift 2; tests "$@" ;;
            image) image_checks ;;
            *) usage ;;
        esac
        ;;
    *) usage ;;
esac
