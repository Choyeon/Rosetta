#!/usr/bin/env bash
# Exercise an unpacked release without inheriting site configuration or data.
set -euo pipefail
bin=$(realpath "${1:?pass the path to the Rosetta executable}")
test -x "$bin"
work=$(mktemp -d)
pid=
stop() {
    if [[ -n "$pid" ]]; then
        kill -TERM "$pid"
        wait "$pid"
        pid=
    fi
}
trap 'stop; rm -rf -- "$work"' EXIT
cd "$work"
start() {
    env -i PATH="$PATH" ROSETTA_BIND=127.0.0.1:0 ROSETTA_DATABASE_URL="sqlite://$work/test.db" "$@" "$bin" >server.log 2>&1 &
    pid=$!
    for _ in {1..150}; do
        kill -0 "$pid" || { cat server.log; return 1; }
        addr=$(sed -nE 's/.*listening on (127\.0\.0\.1:[0-9]+).*/\1/p' server.log | head -1)
        if [[ -n "$addr" ]]; then
            base="http://$addr"
            curl -fsS --noproxy '*' "$base/api/v1/system/health" | grep -q '"status":"ok"'
            return 0
        fi
        sleep 0.1
    done
    return 1
}
start
[[ $(curl -sS --noproxy '*' -o /dev/null -w '%{http_code}' "$base/api/v1/system/ready") == 503 ]]
printf '{"site_name":"Release check","username":"owner","password":"Aa9!%s"}' "$(openssl rand -hex 24)" |
    curl -fsS --noproxy '*' -H "Origin: $base" -H 'Content-Type: application/json' --data-binary @- "$base/api/v1/setup" | grep -q '"installed":true'
stop
start ROSETTA_PRODUCTION=true ROSETTA_SITE_URL=https://blog.example.org
curl -fsS --noproxy '*' "$base/api/v1/system/ready" | grep -q '"status":"ready"'
curl -fsS --noproxy '*' "$base/" > index.html
grep -q 'Release check' index.html
asset=$(grep -Eo '/assets/[a-f0-9]{16}/site.css' index.html | head -1)
curl -fsS --noproxy '*' "$base/${asset#/}" -o site.css
test -s site.css
stop
echo 'Install, readiness, production restart, SSR, assets and SIGTERM passed.'
