#!/bin/bash
# Hardening K6 (SEC-13): asks OSV (https://api.osv.dev/v1/query) for advisories against each
# vendored component and prints, per component, exactly what was sent and what came back.
#
#   tools/check-advisories.sh
#
# Exit 0: no advisory. Exit 1: at least one advisory. Exit 2: a request failed (no answer, an HTTP
# status other than 200, or a body that is not JSON). 2 wins over 1: a run with a failed request
# is incomplete, whatever else it found.
#
# Only public identifiers are sent: upstream repository URLs, release tags and upstream commits.
#
# OSV answers {} both for "no advisory" and for "never heard of this", so an empty answer proves
# nothing by itself. A component is COVERED only when a canary, a query for a version OSV is known
# to list advisories against under the same identifier scheme, returns at least one. A component
# without a working canary is printed NOT COVERED with the reason, and does not fail the run unless
# its own query returns an advisory.
set -uo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
lock="$root/upstream.lock"
endpoint=https://api.osv.dev/v1/query

# MARK: pinned versions

pin=$(grep -oE '^notepad-plus-plus tag=[^ ]+ commit=[0-9a-f]{40}' "$lock")
tag=$(grep -oE 'tag=[^ ]+' <<<"$pin" | cut -d= -f2)
commit=$(grep -oE '[0-9a-f]{40}$' <<<"$pin")
boost=$(grep -oE 'boost=[0-9.]+' "$lock" | cut -d= -f2)
scintilla=$(grep -oE 'scintilla=[0-9.]+' "$lock" | cut -d= -f2)
lexilla=$(grep -oE 'lexilla=[0-9.]+' "$lock" | cut -d= -f2)
# pugixml is not in upstream.lock's header line; its own header pins it (1160 = 1.16).
pugixml_code=$(grep -oE 'define PUGIXML_VERSION [0-9]+' "$root/Sources/NppCore/upstream/pugixml/pugixml.hpp" | grep -oE '[0-9]+$')
if [[ -z "$tag" || -z "$commit" || -z "$boost" || -z "$scintilla" || -z "$lexilla" || -z "$pugixml_code" ]]; then
	echo "check-advisories: could not read the pinned versions" >&2
	exit 2
fi
pugixml="$((pugixml_code / 1000)).$((pugixml_code % 1000 / 10))"

# MARK: query

failed=0
found=0

# query <json>: prints the advisories (id and summary) to stdout, one per line, and returns 0; or
# prints the failure to stderr and returns 1.
query() {
	local response status body
	if ! response=$(curl -sS -m 30 -w '\n%{http_code}' -H 'Content-Type: application/json' -d "$1" "$endpoint" 2>&1); then
		echo "    request failed: $response" >&2
		return 1
	fi
	status=${response##*$'\n'}
	body=${response%$'\n'*}
	if [[ "$status" != 200 ]]; then
		echo "    request failed: HTTP $status: ${body:0:200}" >&2
		return 1
	fi
	if ! jq -e 'type == "object"' <<<"$body" >/dev/null 2>&1; then
		echo "    request failed: the answer is not a JSON object: ${body:0:200}" >&2
		return 1
	fi
	if jq -e 'has("next_page_token")' <<<"$body" >/dev/null; then
		echo "    request failed: OSV paginated the answer (more than one page); not handled" >&2
		return 1
	fi
	jq -r '.vulns // [] | .[] | "\(.id)  \(.summary // (.details // "" | split("\n")[0]))"' <<<"$body"
}

# component <name> <query> <canary query or ""> <reason when there is no canary>
component() {
	local name=$1 sent=$2 canary=$3 reason=$4 advisories canary_hits=""
	echo "== $name"
	echo "  sent: $sent"
	if ! advisories=$(query "$sent"); then
		echo "  result: REQUEST FAILED"
		failed=1
		return
	fi
	if [[ -n "$canary" ]]; then
		echo "  canary sent: $canary"
		if ! canary_hits=$(query "$canary"); then
			echo "  result: REQUEST FAILED (canary)"
			failed=1
			return
		fi
		if [[ -z "$canary_hits" ]]; then
			reason="the canary returned nothing, so OSV no longer indexes this identifier"
		fi
	fi
	if [[ -n "$advisories" ]]; then
		echo "  result: $(grep -c . <<<"$advisories") ADVISORIES"
		sed 's/^/    /' <<<"$advisories"
		found=1
	elif [[ -n "$canary_hits" ]]; then
		echo "  result: no advisories (covered: the canary returned $(grep -c . <<<"$canary_hits"))"
	else
		echo "  result: NOT COVERED: $reason"
	fi
}

component "Notepad++ $tag" \
	"{\"commit\": \"$commit\"}" \
	'{"commit": "e39deab7782a89990ac5d3b35f910a33949ea740"}' \
	""
# v8.5.6's commit is the canary: CVE-2023-40031 and others are recorded against it.

component "Boost $boost (Boost.Regex, header-only)" \
	"{\"package\": {\"name\": \"https://github.com/boostorg/boost\", \"ecosystem\": \"GIT\"}, \"version\": \"boost-$boost\"}" \
	'{"commit": "9072bfc2d969ca1e8c49651232817201e05e3eae"}' \
	""
# Boost.Regex is a submodule of the superproject, which OSS-Fuzz's records name; the canary is the
# commit those records give as "introduced". Advisories against the superproject can concern any
# Boost library: each one printed needs triage against the vendored Boost.Regex.

component "pugixml $pugixml" \
	"{\"package\": {\"name\": \"https://github.com/zeux/pugixml\", \"ecosystem\": \"GIT\"}, \"version\": \"v$pugixml\"}" \
	"" \
	"OSV lists no advisory against any pugixml release under this repository (v1.0, v1.5, v1.8 and v1.16 tried), so an empty answer cannot be told from an unindexed project"

component "Lexilla $lexilla" \
	"{\"package\": {\"name\": \"https://github.com/ScintillaOrg/lexilla\", \"ecosystem\": \"GIT\"}, \"version\": \"rel-${lexilla//./-}\"}" \
	"" \
	"OSV lists no advisory against any Lexilla release under its GitHub repository (rel-5-0-0, rel-5-1-0, rel-5-5-5 tried), so an empty answer cannot be told from an unindexed project"

echo "== Scintilla $scintilla"
echo "  sent: nothing"
echo "  result: NOT COVERED: Scintilla's source of record is a Mercurial repository on SourceForge, which OSV does not index, and no OSV ecosystem packages it"

echo "== uchardet (vendored by Notepad++ $tag)"
echo "  sent: nothing"
echo "  result: NOT COVERED: Notepad++ vendors uchardet without a version or upstream commit, so there is no identifier to ask about"

if [[ $failed -ne 0 ]]; then
	echo "check-advisories: a request failed (exit 2)"
	exit 2
fi
if [[ $found -ne 0 ]]; then
	echo "check-advisories: advisories found (exit 1)"
	exit 1
fi
echo "check-advisories: no advisories (exit 0)"
exit 0
