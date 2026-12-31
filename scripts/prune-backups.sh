#!/usr/bin/env bash
# Runs every day on the server, from cron (DEPLOY.md). The privacy notice says that a database
# backup is gone after 30 days. So the dumps in the home folder are removed by age; the newest one
# always stays, and when it gets old a new one is made first.
# Usage: prune-backups.sh [--dry-run]
set -euo pipefail
shopt -s nullglob

days=29 # A run a day: nothing gets older than 30 days.
db=${DB_CONTAINER:-aurora-db-1}
case ${1-} in
    '') dry=false ;;
    --dry-run) dry=true ;;
    *) echo "usage: ${0##*/} [--dry-run]" >&2; exit 2 ;;
esac

now=$(date +%s)
older() { (( now - $(date -r "$1" +%s) >= $2 * 86400 )); }
say() { echo "$(date '+%F %T') $*"; }

newest=
for file in "$HOME"/aurora-*.dump; do
    [ -f "$file" ] && [ ! -L "$file" ] || continue
    [ -n "$newest" ] && [ ! "$file" -nt "$newest" ] || newest=$file
done

failed=0
if [ -n "$newest" ] && older "$newest" "$days"; then
    file=$HOME/aurora-auto-$(date +%Y%m%d-%H%M%S).dump
    if $dry; then
        say "would make $file, the newest backup is old"
        newest=$file
    # The user and the database are those that the container was made with.
    elif (umask 077 && sudo -n docker exec "$db" sh -c 'pg_dump -U "$POSTGRES_USER" -Fc "$POSTGRES_DB"' > "$file.part") &&
        sudo -n docker exec -i "$db" pg_restore --list < "$file.part" | grep ' TABLE DATA public tb_place ' > /dev/null; then
        mv "$file.part" "$file"
        say "made $file"
        newest=$file
    else
        rm -f -- "$file.part"
        say "FAILED to make a new backup, $newest stays"
        failed=1
    fi
fi

# keep-*: backups that were renamed so that the clean-up of a deployment leaves them.
for file in "$HOME"/{aurora,keep}-*.dump "$HOME"/{aurora,keep}-*.dump.part; do
    [ -f "$file" ] && [ ! -L "$file" ] && [ "$file" != "$newest" ] || continue
    # A .part was cut off; a young one may still be written.
    case $file in *.part) age=1 ;; *) age=$days ;; esac
    older "$file" "$age" || continue
    if $dry; then
        say "would remove $file"
    else
        rm -f -- "$file"
        say "removed $file"
    fi
done

say "newest backup: ${newest:-none}"
exit "$failed"
