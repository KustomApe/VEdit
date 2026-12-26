# Releasing

1. Bump `VERSION` and commit it to `master`.
2. Run `scripts/release.sh`. It builds a universal app with `scripts/build-app.sh --universal`, creates the GitHub release `v<VERSION>` on `KustomApe/VEdit` with `dist/VEdit-<VERSION>.zip`, and updates `Casks/vedit.rb` in the tap.

The script needs `gh` logged in, and stops if the release for `VERSION` already exists. Override the repositories with `REPO` and `TAP_REPO`.

## Signing

Releases are signed ad hoc, not notarised. The cask removes the quarantine flag on install; a ZIP downloaded by hand needs `xattr -dr com.apple.quarantine /Applications/VEdit.app` before Gatekeeper opens it.

## Homebrew

`packaging/vedit.rb.template` is the template for `Casks/vedit.rb` in the [`KustomApe/homebrew-tap`](https://github.com/KustomApe/homebrew-tap) repository; edit it here, not in the tap. `scripts/release.sh` fills in the version, the ZIP's SHA-256 and the download URL. Check the result with `brew style` and `brew audit`.

Users then install with:

```sh
brew tap kustomape/tap
brew trust kustomape/tap          # Homebrew 7 loads non-official taps only once trusted
brew install --cask vedit
```

and update with `brew upgrade`. The cask downloads the release ZIP without credentials, so this repository and the tap must stay public.
