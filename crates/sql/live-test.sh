#!/usr/bin/env bash
# Starts a throwaway database server, runs tests/live.rs against it and stops the server.
#   crates/sql/live-test.sh mssql|postgres|mysql8|mysql57
# RE_CASES, RE_SEED and RE_SHOW are passed on. RE_KEEP=1 leaves the server running for the next run.
# Passwords are made up here, at run time, and kept only in the work folder.
set -euo pipefail
cd "$(dirname "$0")/../.."
kind=${1:?mssql, postgres, mysql8 or mysql57}
work=${RE_WORK:-${TMPDIR:-/tmp}/re-live}/$kind
umask 077
mkdir -p "$work"
secret=$work/secret
name=re-$kind-sql

# Only what this script itself puts in the work folder.
clean() {
  rm -rf -- "${work:?}/data" "${work:?}/sock"
  rm -f -- "${work:?}/secret"
}
stop() {
  [ "${RE_KEEP:-}" = 1 ] && return
  if [ "$kind" = postgres ]; then
    as_postgres "$pg/pg_ctl" -D "$work/data" -m immediate stop >/dev/null || true
  else
    docker rm -f "$name" >/dev/null || true
  fi
  clean
}
wait_for() {
  for _ in $(seq 90); do
    "$@" >/dev/null 2>&1 && return
    sleep 1
  done
  echo "$name does not answer" >&2
  exit 1
}
running() { docker ps --format '{{.Names}}' | grep -qx "$name"; }
as_postgres() {
  if [ "$(id -u)" = 0 ]; then setpriv --reuid=postgres --regid=postgres --clear-groups "$@"; else "$@"; fi
}
trap stop EXIT

case $kind in
mssql)
  test=sql_server port=14331
  sqlcmd() { docker exec -e SQLCMDPASSWORD "$name" /opt/mssql-tools/bin/sqlcmd -S localhost -U sa -b "$@"; }
  if ! running; then
    echo "Aa1-$(openssl rand -hex 16)" >"$secret"
    MSSQL_SA_PASSWORD=$(cat "$secret") docker run -d --name "$name" -p "127.0.0.1:$port:1433" \
      -e ACCEPT_EULA=Y -e MSSQL_SA_PASSWORD -e MSSQL_MEMORY_LIMIT_MB=3000 \
      mcr.microsoft.com/mssql/server:2017-latest >/dev/null
  fi
  SQLCMDPASSWORD=$(cat "$secret")
  export SQLCMDPASSWORD
  wait_for sqlcmd -Q "SELECT 1"
  # 110 is SQL Server 2012.
  sqlcmd -Q "IF DB_ID('re_sql') IS NULL CREATE DATABASE re_sql"
  sqlcmd -Q "ALTER DATABASE re_sql SET COMPATIBILITY_LEVEL = 110; ALTER DATABASE re_sql SET RECOVERY SIMPLE"
  ;;
mysql8 | mysql57)
  test=mysql_${kind#mysql} image=mysql:8.0 port=14333
  [ "$kind" = mysql57 ] && image=mysql:5.7 port=14334
  if ! running; then
    openssl rand -hex 16 >"$secret"
    MYSQL_ROOT_PASSWORD=$(cat "$secret") docker run -d --name "$name" -p "127.0.0.1:$port:3306" \
      -e MYSQL_ROOT_PASSWORD --tmpfs /var/lib/mysql "$image" --skip-log-bin \
      --innodb-buffer-pool-size=64M --innodb-flush-log-at-trx-commit=0 >/dev/null
  fi
  MYSQL_PWD=$(cat "$secret")
  export MYSQL_PWD
  wait_for docker exec -e MYSQL_PWD "$name" mysql -h127.0.0.1 -uroot -e "SELECT 1"
  ;;
postgres)
  test=postgres port=0
  pg=${PG_BIN:-$(ls -d /usr/lib/postgresql/*/bin | tail -1)}
  if ! [ -S "$work/sock/.s.PGSQL.5432" ]; then
    clean
    mkdir "$work/data" "$work/sock"
    [ "$(id -u)" = 0 ] && chown postgres "$work" "$work/data" "$work/sock"
    # No password: only a socket in a folder nobody else can open.
    (cd / && as_postgres "$pg/initdb" -D "$work/data" -U postgres -A trust -E UTF8 --locale=C.UTF-8 >/dev/null)
    # A statement that needs more memory than this fails, instead of the whole machine.
    (cd / && ulimit -v 3000000 && as_postgres "$pg/pg_ctl" -D "$work/data" -w -l "$work/data/log" \
      -o "-c listen_addresses='' -k $work/sock -c fsync=off" start >/dev/null)
    (cd / && as_postgres "$pg/createdb" -h "$work/sock" -U postgres re_sql)
  fi
  export RE_LIVE_SOCKET=$work/sock
  ;;
esac
export RE_LIVE_PORT=$port
if [ -f "$secret" ]; then
  RE_LIVE_PASSWORD=$(cat "$secret")
  export RE_LIVE_PASSWORD
fi
cargo test -j "${RE_JOBS:-2}" -p sql --test live -- --ignored --nocapture "$test"
