#!/usr/bin/env bash
# Start a private, short-lived cluster for the optional PostgreSQL suite.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'if [[ -f "$work/db/postmaster.pid" ]]; then pg_ctl -D "$work/db" -m fast -w stop; fi; rm -rf -- "$work"' EXIT
export PGPASSWORD
PGPASSWORD=$(openssl rand -hex 24)
port=$((20000 + RANDOM))
printf '%s\n' "$PGPASSWORD" > "$work/pw"
initdb -D "$work/db" -U admin --no-locale -E UTF8 -A scram-sha-256 --pwfile="$work/pw" >/dev/null
pg_ctl -D "$work/db" -l "$work/postgres.log" -o "-k '$work' -h 127.0.0.1 -p $port" -w start
admin=(psql -X -h 127.0.0.1 -p "$port" -d postgres -U admin -v ON_ERROR_STOP=1)
[[ "$("${admin[@]}" -Atc 'SHOW data_directory')" == "$work/db" ]]
for role in pgtests v60 v61_synthetic v62 v64 v65 v67; do
    printf "CREATE ROLE %s LOGIN CREATEDB PASSWORD '%s';\n" "$role" "$PGPASSWORD" | "${admin[@]}" >/dev/null
done
export ROSETTA_TEST_POSTGRES_URL="postgres://pgtests@127.0.0.1:$port/postgres"
export ROSETTA_V60_TEST_PG="postgres://v60@127.0.0.1:$port/postgres"
export ROSETTA_V61_PG_PORT=$port ROSETTA_V62_TEST_PORT=$port ROSETTA_V64_TEST_PORT=$port
export ROSETTA_V65_TEST_PORT=$port ROSETTA_V67_TEST_PORT=$port
cargo test --workspace --all-features --locked --no-fail-fast -- --ignored --test-threads=2
[[ "$("${admin[@]}" -Atc "SELECT count(*) FROM pg_database WHERE NOT datistemplate AND datname <> 'postgres'")" == 0 ]]
