#!/usr/bin/env bash
# Replace gh with a recording executable. Even the positive case is local.
set -euo pipefail
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
unset GH_TOKEN GITHUB_TOKEN
export PATH="$tmp:$PATH" CALLS="$tmp/calls" GITHUB_ACTIONS=true
export GITHUB_REF=refs/heads/main GITHUB_REPOSITORY=fazzatti/rattle-soroban
export GITHUB_EVENT_NAME=push GITHUB_SHA
GITHUB_SHA=$(git rev-parse HEAD)
tag=$(bash release/version.sh)
cat > "$tmp/gh" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
case "$1 $2" in
    "api repos/$GITHUB_REPOSITORY/commits/main") echo "${CURRENT:-$GITHUB_SHA}" ;;
    "api repos/$GITHUB_REPOSITORY/git/matching-refs/tags/"*) echo "${MATCH:-}" ;;
    "release create") echo "$*" >> "$CALLS" ;;
    "api repos/$GITHUB_REPOSITORY/commits/v"*) echo "${PUBLISHED_SHA:-$GITHUB_SHA}" ;;
    "api repos/$GITHUB_REPOSITORY/releases/tags/v"*)
        # Mirror the projected GitHub asset fields, in an arbitrary order.
        for file in LICENSE stellar-rattle install.sh rattle-soroban-macos-arm64 \
            rattle-soroban-linux-x86_64 SHA256SUMS; do
            if [[ $file == "${MISSING_ASSET:-}" ]]; then continue; fi
            digest=$(shasum -a 256 "$file")
            if [[ $file == "${CHANGED_ASSET:-}" ]]; then digest="wrong  $file"; fi
            printf 'uploaded sha256:%s\n' "$digest"
        done ;;
    *) echo "Unexpected invocation of gh." >&2; exit 10 ;;
esac
FAKE
chmod +x "$tmp/gh"
test "$(command -v gh)" = "$tmp/gh"
mkdir "$tmp/out"
echo linux > "$tmp/out/rattle-soroban-linux-x86_64"
echo macos > "$tmp/out/rattle-soroban-macos-arm64"
bash release/assemble.sh "$tmp/out" >/dev/null

reject() {
    if bash release/publish.sh "$tmp/out" > "$tmp/report" 2>&1; then
        echo 'An unsafe publish was accepted.' >&2; exit 1
    fi
    test ! -e "$CALLS"
}
GITHUB_EVENT_NAME=pull_request reject
GITHUB_EVENT_NAME=workflow_dispatch reject
GITHUB_EVENT_NAME=merge_group reject
GITHUB_ACTIONS=false reject
GITHUB_REF=refs/heads/next reject
GITHUB_REPOSITORY=other/fork reject
GITHUB_SHA=unrelated reject
CURRENT=newer bash release/publish.sh "$tmp/out" > "$tmp/report"
grep -Fq 'A newer commit is on main' "$tmp/report"
MATCH="refs/tags/$tag" bash release/publish.sh "$tmp/out" > "$tmp/report"
grep -Fq "$tag is already tagged" "$tmp/report"
test ! -e "$CALLS"
cp "$tmp/out/stellar-rattle" "$tmp/plugin"
printf 'changed' >> "$tmp/out/stellar-rattle"
reject
cp "$tmp/plugin" "$tmp/out/stellar-rattle"
MATCH="refs/tags/$tag-rc.1" bash release/publish.sh "$tmp/out" > "$tmp/report"
grep -Fq "Verified $tag at $GITHUB_SHA and all 6 uploaded files." "$tmp/report"
test "$(wc -l < "$CALLS")" -eq 1
grep -F "release create $tag " "$CALLS" | grep -F -- "--target $GITHUB_SHA" >/dev/null
grep -F "rattle-soroban-linux-x86_64" "$CALLS" | grep -F "rattle-soroban-macos-arm64" >/dev/null
grep -F "install.sh" "$CALLS" | grep -F "stellar-rattle" | grep -F "SHA256SUMS" >/dev/null
echo "Simulated GitHub release for $tag. Only a new version on the current main commit qualified."

# A failed postcondition must fail the job, even if release creation succeeded.
incomplete_release() {
    local complaint=$1
    : > "$CALLS"
    if bash release/publish.sh "$tmp/out" > "$tmp/report" 2>&1; then
        echo 'An incorrect published release was accepted.' >&2; exit 1
    fi
    test "$(wc -l < "$CALLS")" -eq 1
    grep -Fq "$complaint" "$tmp/report" || { cat "$tmp/report"; exit 1; }
}
PUBLISHED_SHA=unrelated incomplete_release 'published tag'
MISSING_ASSET=stellar-rattle incomplete_release 'published assets'
CHANGED_ASSET=rattle-soroban-linux-x86_64 incomplete_release 'published assets'
CHANGED_ASSET=SHA256SUMS incomplete_release 'published assets'
echo 'Incorrect tags, missing files and altered uploads fail the release check.'
