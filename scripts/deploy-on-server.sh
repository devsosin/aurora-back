#!/usr/bin/env bash
# Runs on the server, sent over SSH by .github/workflows/deploy.yml.
# Replaces one compose service and nothing else. The workflow log is public:
# never print container logs or settings here.
# Usage: deploy-on-server.sh <compose file> <service> <commit sha> <docker needs sudo: true|false>
set -euo pipefail

file=$1 service=$2 sha=$3 sudo=$4

docker() { if [ "$sudo" = true ]; then sudo -n docker "$@"; else command docker "$@"; fi; }
compose() { docker compose -f "$file" "$@"; }

compose pull "$service"
compose up -d --no-deps "$service"

id=$(compose ps -aq "$service")
revision=$(docker inspect -f '{{index .Config.Labels "org.opencontainers.image.revision"}}' "$id")
if [ "$revision" != "$sha" ]; then
    echo "The service does not run $sha. Its image in the compose file must be the :production tag."
    exit 1
fi

# A failed migration or a missing setting ends the process right after the start.
for _ in $(seq 10); do
    sleep 2
    state=$(docker inspect -f '{{.State.Status}} {{.RestartCount}}' "$id")
    if [ "$state" != "running 0" ]; then
        echo "The container does not stay up ($state). See its logs on the server."
        exit 1
    fi
done
echo "running $sha"
