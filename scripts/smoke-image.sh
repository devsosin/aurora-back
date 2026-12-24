#!/usr/bin/env bash
# Starts an image against a throwaway PostGIS and checks that it answers.
# Usage: scripts/smoke-image.sh <image>
set -euo pipefail

image=$1
name=smoke-$$-$RANDOM

cleanup() {
    docker rm -f -v "$name-app" "$name-db" > /dev/null 2>&1 || true
    docker network rm "$name" > /dev/null 2>&1 || true
}
trap cleanup EXIT

psql() { docker exec "$name-db" psql -h 127.0.0.1 -U postgres -Atc "$1"; }

answers() {
    for _ in $(seq 30); do
        if docker run --rm --network "$name" curlimages/curl:8.11.1 -fsS --max-time 5 \
            -H 'Content-Type: application/json' -d '{}' \
            "http://$name-app:3000/v1/articles/search"; then
            echo
            return 0
        fi
        sleep 1
    done
    docker logs "$name-app"
    return 1
}

docker network create "$name" > /dev/null
# The PostGIS image exists for amd64 only.
docker run -d --platform linux/amd64 --name "$name-db" --network "$name" \
    -e POSTGRES_PASSWORD=postgres postgis/postgis:16-3.4 > /dev/null
for _ in $(seq 90); do
    psql 'SELECT 1' > /dev/null 2>&1 && break
    sleep 1
done

docker run -d --name "$name-app" --network "$name" \
    -e DATABASE_URL="postgres://postgres:postgres@$name-db:5432/postgres" \
    -e JWT_SECRET=smoke "$image" > /dev/null
answers
[ "$(docker exec "$name-app" id -u)" != 0 ] || { echo "runs as root"; exit 1; }

# Going back: an older image must start on a schema migrated by a newer one.
psql "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
      VALUES (999999, 'from a newer image', true, '', 0)"
docker restart "$name-app" > /dev/null
answers
echo "ok: $image"
