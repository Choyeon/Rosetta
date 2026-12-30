#!/bin/sh
# Read-only checks for an upstream or its HTTPS proxy. A redirect is not a pass.
set -eu
origin=${1:?supply a loopback or public HTTPS site origin}
origin=${origin%/}
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
fetch() {
    code=$(curl -sS --noproxy '*' --connect-timeout 4 --max-time 12 -o "$work/body" -w '%{http_code}' "$origin$1")
    if [ "$code" != 200 ] || [ ! -s "$work/body" ]; then
        echo "Failed GET $1 (HTTP $code)" >&2
        exit 1
    fi
}
fetch /api/v1/system/health
grep -q '"status":"ok"' "$work/body"
fetch /api/v1/system/ready
grep -q '"status":"ready"' "$work/body"
for path in / /en /ja /zh_Hant /login; do
    fetch "$path"
    grep -qi '<html' "$work/body"
done
css=$(grep -Eo '/assets/[a-f0-9]{16}/site.css' "$work/body" | head -1)
test -n "$css"
fetch "$css"
grep -q '.bar' "$work/body"
fetch "${css%/*}/editor_bg.wasm"
test "$(od -An -t x1 -N 4 "$work/body" | tr -d ' \n')" = 0061736d
fetch /rss.xml
grep -q '<rss' "$work/body"
fetch /sitemap.xml
grep -Eq '<(sitemapindex|urlset)' "$work/body"
printf 'Rosetta ready at %s\n' "$origin"
