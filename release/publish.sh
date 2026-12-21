#!/usr/bin/env bash
# The only publishing step. Never authorize this on a PR or a manual check.
set -euo pipefail
if [[ ${GITHUB_ACTIONS:-} != true || ${GITHUB_EVENT_NAME:-} != push ||
      ${GITHUB_REPOSITORY:-} != fazzatti/rattle-soroban || ${GITHUB_REF:-} != refs/heads/main ]]; then
    echo 'Releases run only on pushes to this repository’s main branch.' >&2
    exit 1
fi
root=$(cd "$(dirname "$0")/.." && pwd)
[[ $(git -C "$root" rev-parse HEAD) == "$GITHUB_SHA" ]] || { echo 'The checkout changed.' >&2; exit 1; }
tag=$(bash "$root/release/version.sh")
cd "${1:?Supply the assembled release directory.}"
shasum -a 256 -c SHA256SUMS
repo=$GITHUB_REPOSITORY
head=$(gh api "repos/$repo/commits/main" --jq .sha)
if [[ $head != "$GITHUB_SHA" ]]; then
    echo "A newer commit is on main. Leaving this run unpublished."
    exit 0
fi
matches=$(gh api "repos/$repo/git/matching-refs/tags/$tag" --jq '.[].ref')
if grep -Fxq "refs/tags/$tag" <<< "$matches"; then
    echo "$tag is already tagged. No release or tag will be replaced."
    exit 0
fi
# gh creates the tag at the tested SHA, stages the files in a draft and
# publishes after uploading. Never use the moving default branch as target.
assets=(rattle-soroban-linux-x86_64 rattle-soroban-macos-arm64 stellar-rattle install.sh SHA256SUMS LICENSE)
expected=$(shasum -a 256 "${assets[@]}" | sed 's/^/uploaded sha256:/' | LC_ALL=C sort)
url="https://github.com/$repo/blob/$tag/README.md"
gh release create "$tag" --repo "$repo" --target "$GITHUB_SHA" \
    --title "Rattle Soroban $tag" --generate-notes \
    --notes "Experimental compiler for Stellar Soroban. See the [quick start and installation instructions]($url) for prerequisites and verification limits." \
    "${assets[@]}"
[[ $(gh api "repos/$repo/commits/$tag" --jq .sha) == "$GITHUB_SHA" ]] || {
    echo 'The published tag does not resolve to the tested commit.' >&2
    exit 1
}
# Verify the actual release, including SHA256SUMS itself, against local bytes.
published=$(gh api "repos/$repo/releases/tags/$tag" \
    --jq 'select(.draft == false and .prerelease == false) | .assets[] | "\(.state) \(.digest)  \(.name)"' \
    | LC_ALL=C sort)
if [[ $published != "$expected" ]]; then
    echo 'The published assets differ from the tested release. Check the GitHub release before installing.' >&2
    exit 1
fi
echo "Verified $tag at $GITHUB_SHA and all ${#assets[@]} uploaded files."
