# VEdit

eisukenakanishi.com のブログ (Rust 製の静的サイト) を手元で書いて、そのまま公開できる Mac アプリです。Rust (Dioxus) で書いています。

## できること

- `content/posts/` と `content/pages/` の記事の一覧・検索・編集
- 前付け (タイトル・スラッグ・日時・下書き・カテゴリ・タグ・説明) をフォームで編集。`[extra]` など触らない項目は書いてあったまま残す
- Markdown の編集 (⌘B 太字 / ⌘I 斜体 / ⌘K リンク)。画像はドラッグ&ドロップか貼り付けで `static/images/年/月/` に取り込み、本文にリンクを入れる
- プレビュー
  - **サイトの見た目**: ブログの sitegen で下書きも含めて生成したページを表示 (テンプレートや CSS を変えても本番と同じ見た目)。保存すると更新。広告などの外部スクリプトはプレビューでは動かさない
  - **すぐ反映**: 打つたびに更新する簡易表示 (サイトの CSS を使う)
- 自動保存 (1.5 秒止まったら)。公開済みの記事の本文やタイトルを変えると `updated` を付ける
- **公開** (⇧⌘P): 変更したファイルを選んで Git にコミット → GitHub に push → `make deploy` でさくらへ転送。ログを見ながら実行し、本番に出す前に確認を出す。「転送内容を確認」で `make deploy-dry` も実行できる

## インストール (Homebrew)

```sh
brew install --cask kustomape/tap/vedit
```

Homebrew 7 で「untrusted tap」と言われたら `brew trust kustomape/tap` を一度実行してください。
Developer ID で署名していないので、インストール時に Cask が隔離属性を外します。

## 設定 (⌘,)

| 項目 | 既定値 |
|---|---|
| ブログのフォルダ | `~/dev/eisukenakanishi.com` があれば自動で使う |
| 転送のコマンド | `make deploy` |
| 転送内容の確認のコマンド | `make deploy-dry` |
| 公開するときに push する | オン |

コマンドはブログのフォルダで `zsh -l` から実行します (Homebrew と `~/.cargo/bin` を PATH に追加)。
端末が無いので、SSH 鍵のパスフレーズなどを聞かれる設定だと失敗します。ssh-agent / キーチェーンに鍵を入れておいてください。

## 開発

```sh
cargo test                         # テスト (実際の記事の読み書きが元と一致するかも確かめる)
cargo run -p vedit                 # そのまま起動
scripts/build-app.sh               # dist/VEdit.app と dist/VEdit-<版>.zip を作る (--universal で Intel 用も)
open dist/VEdit.app
# アイコンを作り直すとき
swift scripts/make-icon.swift packaging/AppIcon.iconset && iconutil -c icns packaging/AppIcon.iconset -o packaging/AppIcon.icns
```

ほかのフォルダで試すときは、引数で上書きできます (設定には残りません)。

```sh
open -n dist/VEdit.app --args --repo /path/to/blog-copy --deploy-command "echo deploy" --dry-run-command "echo dry"
```

設定は `~/Library/Application Support/com.kustomape.vedit/settings.json`、サイトのプレビューは `~/Library/Caches/com.kustomape.vedit/` に置きます。

### リリース

1. `VERSION` を上げる
2. `scripts/release.sh` — universal ビルド → GitHub Release (`KustomApe/VEdit`) に zip を上げる → tap (`KustomApe/homebrew-tap`) の `Casks/vedit.rb` を更新

## 構成

| パス | 内容 |
|---|---|
| `crates/vedit-core/` | 前付けの読み書き (toml_edit で書式を保つ)、ブログのフォルダの操作、プレビューの HTML、シェル実行、公開の手順。テストは `tests/` |
| `crates/vedit/` | Dioxus (WebView) のアプリ。`ui.rs` 画面、`state.rs` 状態と操作、`main.rs` ウインドウ・メニュー・プレビュー用の `vedit-site://`、`bridge.js` 本文の欄の補助 |
| `packaging/` | アイコンと Cask のひな形 |
| `scripts/` | アプリの組み立て・リリース・アイコン生成 |
