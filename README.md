<div align="center">
    <img src="./packaging/AppIcon.svg" alt="VEdit icon" width="112" height="112">
    <h1>VEdit</h1>
    <p><strong>eisukenakanishi.com のブログを書いて、そのまま公開できる macOS 向けのエディタ。Rust 製。</strong></p>
    <p>
        <a href="./docs/guide.md">使い方</a> ·
        <a href="https://github.com/KustomApe/VEdit/releases/latest">ダウンロード</a> ·
        <a href="./docs/development.md">開発</a> ·
        <a href="./docs/releasing.md">リリース</a>
    </p>
</div>

## できること

- **記事の管理**: `content/posts/` と `content/pages/` の記事を一覧・検索・編集。状態 (公開・限定公開・非公開・下書き) で絞り込めます。削除はゴミ箱に移すので、Finder から戻せます。
- **ローカル下書き**: 新しい記事は、1 件ずつ `.md` の下書きとして専用のフォルダに保存し、一覧で並べます。フォルダを iCloud Drive に置けば、ほかの端末でも編集できます。「公開」を押すまでブログのフォルダにも Git にも入りません。
- **前付けのフォーム**: タイトル・スラッグ・状態・日時・カテゴリ・タグ・説明をフォームで編集。`[extra]` など触らない項目は書いてあったまま残します。
- **Markdown の編集**: 本文の上のボタンで見出し・太字・リンク・画像・箇条書き・引用・コードブロック・表などを入れられます。⌘B 太字・⌘I 斜体・⌘K リンク。画像はドラッグ&ドロップか貼り付けで `static/images/年/月/` に取り込み、本文にリンクを入れます。
- **プレビュー**: ブログの sitegen で下書きも含めて生成した「サイトの見た目」(本番と同じテンプレートと CSS、保存で更新) と、打つたびに更新する「すぐ反映」の 2 種類。
- **自動保存**: 1.5 秒止まったら保存。公開済みの記事の本文やタイトルを変えると `updated` を付けます。
- **予約投稿**: 下書きを日時を指定して予約すると、その時刻に記事にして公開します。アプリを閉じていても launchd から実行します。
- **公開** (⇧⌘P): (ブログにあればタイトル入りのサムネイルを作る →) 変更したファイルを選んで Git にコミット → GitHub に push → `make deploy` でサーバーへ転送。ログを見ながら実行し、本番に出す前に確認を出します。`make deploy-dry` で転送内容だけ確かめることもできます。

`~/dev/eisukenakanishi.com` があれば起動時に自動で開きます。

## インストール

```sh
brew tap kustomape/tap
brew trust kustomape/tap
brew install --cask vedit
```

Homebrew 7 以降は公式以外の tap を `brew trust` で信頼するまで読み込みません。更新は `brew upgrade` です。

macOS 14 Sonoma 以降が必要です (Apple silicon・Intel の両方)。[最新リリース](https://github.com/KustomApe/VEdit/releases/latest)の ZIP からも入れられます。

> ビルド済みの .app はアドホック署名です。Cask はインストール時に quarantine 属性を外します。ZIP から入れて Gatekeeper に「開けません」と止められた場合は `xattr -dr com.apple.quarantine /Applications/VEdit.app` を実行してください ([リリース](./docs/releasing.md))。

## ソースから

```sh
cargo run -p vedit               # 実行
cargo test                       # テスト (実際の記事の読み書きが元と一致するかも確かめる)
scripts/build-app.sh             # dist/VEdit.app と dist/VEdit-<版>.zip を作成 (--universal で Intel 用も)
```

crates/ に前付けや公開の手順を扱う `vedit-core` と Dioxus のアプリ `vedit`、packaging/ にアイコンと Homebrew の Cask、scripts/ にビルド用のスクリプトを置いています。詳しくは [開発](./docs/development.md) を参照してください。
