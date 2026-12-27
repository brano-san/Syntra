set -euo pipefail
tag=$GITHUB_REF_NAME
version=${tag#v}
cd packages
assets=("syntra-$version-x86_64-windows.zip" "syntra-$version-x86_64-linux.tar.gz" "syntra_${version}_amd64.deb" latest.json SHA256SUMS)
sha256sum --strict -c SHA256SUMS
gh release create "$tag" --verify-tag --draft --title "Syntra $version" --notes-file "../docs/releases/$version.md" "${assets[@]}"
gh release download "$tag" --dir staged
for asset in "${assets[@]}"; do cmp "$asset" "staged/$asset"; done
[[ $(gh release view "$tag" --json isDraft --jq .isDraft) == true ]]
[[ $(gh api "repos/$GITHUB_REPOSITORY/git/ref/tags/$GITHUB_REF_NAME" --jq 'select(.object.type == "commit") | .object.sha') == "$GITHUB_SHA" ]] || {
  echo "::error::Syntra requires a lightweight tag pointing directly at the release commit."
  exit 1
}
gh release edit "$tag" --draft=false --latest
