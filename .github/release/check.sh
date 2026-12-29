set -euo pipefail
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ $GITHUB_REF_NAME == "v$version" && ${GITHUB_REPOSITORY,,} == brano-san/syntra ]]
test -s "docs/releases/$version.md"
[[ $(git rev-parse HEAD) == "$GITHUB_SHA" ]]
[[ $(gh api "repos/$GITHUB_REPOSITORY/commits/master" --jq .sha) == "$GITHUB_SHA" ]]
[[ $(gh api "repos/$GITHUB_REPOSITORY/git/ref/tags/$GITHUB_REF_NAME" --jq 'select(.object.type == "commit") | .object.sha') == "$GITHUB_SHA" ]] || {
  echo "::error::Syntra requires a lightweight tag pointing directly at the release commit."
  exit 1
}
existing=$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases?per_page=100" --jq '.[].tag_name')
if grep -Fxq "$GITHUB_REF_NAME" <<<"$existing"; then exit 1; fi
if [[ $version == 0.1.0 ]]; then [[ -z $existing ]]; fi
cd packages
sha256sum "syntra-$version-x86_64-windows.zip" "syntra-$version-x86_64-linux.tar.gz" "syntra_${version}_amd64.deb" > SHA256SUMS
