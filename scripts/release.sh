#!/bin/bash
# GitHub のリリースを作り、Homebrew の tap の Cask を更新する。
# 使い方: scripts/release.sh            (VERSION の版で公開)
# 前提: gh にログイン済み。アプリのリポジトリ ($REPO) と tap のリポジトリ ($TAP_REPO) が GitHub にあること。
set -euo pipefail
cd "$(dirname "$0")/.."

REPO=${REPO:-KustomApe/VEdit}
TAP_REPO=${TAP_REPO:-KustomApe/homebrew-tap}
VERSION=$(cat VERSION)
ZIP="dist/VEdit-${VERSION}.zip"

scripts/build-app.sh --universal
SHA=$(shasum -a 256 "$ZIP" | cut -d' ' -f1)

if gh release view "v${VERSION}" --repo "$REPO" >/dev/null 2>&1; then
  echo "v${VERSION} のリリースはもうあります。VERSION を上げてください。" >&2
  exit 1
fi
gh release create "v${VERSION}" "$ZIP" --repo "$REPO" --title "VEdit ${VERSION}" --notes "VEdit ${VERSION}"

URL="https://github.com/${REPO}/releases/download/v#{version}/VEdit-#{version}.zip"
TMP=$(mktemp -d)
gh repo clone "$TAP_REPO" "$TMP/tap" -- -q
mkdir -p "$TMP/tap/Casks"
sed -e "s|@VERSION@|${VERSION}|" -e "s|@SHA256@|${SHA}|" -e "s|@URL@|${URL}|" -e "s|@REPO@|${REPO}|" \
  packaging/vedit.rb.template > "$TMP/tap/Casks/vedit.rb"
git -C "$TMP/tap" add Casks/vedit.rb
git -C "$TMP/tap" commit -qm "vedit ${VERSION}"
git -C "$TMP/tap" push -q
rm -rf "$TMP"
echo "公開しました。インストール: brew install --cask ${TAP_REPO%%/*}/${TAP_REPO#*/homebrew-}/vedit"
