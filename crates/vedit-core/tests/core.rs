use std::fs;
use std::path::PathBuf;

use vedit_core::post::{PostDocument, Schedule, Status, Visibility, parse_date};
use vedit_core::repo::{self, PostKind, Repo};
use vedit_core::{DraftStore, Saved, drafts, preview, schedule, shell};

const SAMPLE: &str = r#"+++
title = "知人向けGMO \"まとめ\""
date = "2026-11-06T18:44:35+09:00"
updated = "2026-11-06T18:48:14+09:00"
slug = "知人向けgmo分析観点まとめ"
draft = false

[taxonomies]
categories = ["サイバーエンジニアリング", "セキュリティ"]
tags = ["セキュリティ"]

[extra]
wp_id = 847
wp_permalink = "https://eisukenakanishi.com/2026/11/06/%e7%9f%a5/"
wp_status = "publish"
+++

## 見出し

本文"#;

#[test]
fn parses_known_keys() {
    let d = PostDocument::parse(SAMPLE).unwrap();
    assert_eq!(d.title, "知人向けGMO \"まとめ\"");
    assert!(!d.draft);
    assert_eq!(d.categories, ["サイバーエンジニアリング", "セキュリティ"]);
    assert_eq!(d.body, "\n## 見出し\n\n本文");
    assert_eq!(d.wp_permalink(), Some("https://eisukenakanishi.com/2026/11/06/%e7%9f%a5/"));
}

#[test]
fn round_trip_keeps_file() {
    assert_eq!(PostDocument::parse(SAMPLE).unwrap().serialize(), SAMPLE);
}

#[test]
fn edits_keep_other_keys() {
    let mut d = PostDocument::parse(SAMPLE).unwrap();
    d.title = "新しい\nタイトル".into();
    d.tags = vec!["Rust".into(), "a\"b".into()];
    d.updated = None;
    d.description = Some("説明".into());
    let text = d.serialize();
    let again = PostDocument::parse(&text).unwrap();
    assert_eq!(again, d);
    assert!(text.contains("wp_id = 847"));
    assert!(!text.contains("updated"));
}

#[test]
fn new_post_and_missing_taxonomies() {
    let mut d = PostDocument::new("テスト", "2026-12-26T18:00:00+09:00", "hello");
    let text = d.serialize();
    assert!(text.starts_with("+++\ntitle = \"テスト\"\n"), "{text}");
    assert!(!text.contains("taxonomies"));
    d.categories = vec!["Rust".into()];
    let again = PostDocument::parse(&d.serialize()).unwrap();
    assert_eq!(again.categories, ["Rust"]);
    assert!(again.draft);
}

#[test]
fn errors() {
    assert!(PostDocument::parse("+++\ntitle = \"a\"\n+++\n").is_err());
    assert!(PostDocument::parse("no front matter").is_err());
    assert!(PostDocument::parse("+++\ntitle = 1\ndate = \"x\"\nslug = \"s\"\n+++\n").is_err());
}

/// 実際の記事を読み込んで書き戻しても、1 文字も変わらないこと。
#[test]
fn real_posts_round_trip() {
    let dir = PathBuf::from(std::env::var("HOME").unwrap()).join("dev/eisukenakanishi.com/content");
    if !dir.exists() {
        return;
    }
    let mut n = 0;
    for sub in ["posts", "pages"] {
        for e in fs::read_dir(dir.join(sub)).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|e| e == "md") {
                let text = fs::read_to_string(&p).unwrap();
                let d = PostDocument::parse(&text).unwrap_or_else(|e| panic!("{}: {e:#}", p.display()));
                assert_eq!(d.serialize(), text, "{}", p.display());
                n += 1;
            }
        }
    }
    assert!(n > 100, "{n}");
}

fn temp_repo() -> (tempfile::TempDir, Repo) {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir_all(t.path().join("content/posts")).unwrap();
    fs::write(t.path().join("site.toml"), "base_url = \"https://example.com\"\n").unwrap();
    let r = Repo::new(t.path());
    (t, r)
}

#[test]
fn create_list_and_path() {
    let (_t, r) = temp_repo();
    assert!(Repo::is_blog_root(&r.root));
    let p = r.check_new(PostKind::Post, "hello-world").unwrap();
    r.save(&PostDocument::new("テスト", "2026-12-26T18:00:00+09:00", "hello-world"), &p).unwrap();
    assert!(r.check_new(PostKind::Post, "hello-world").is_err());
    assert!(r.check_new(PostKind::Post, "a/b").is_err());
    let list = r.list(PostKind::Post);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].status, Status::Draft);
    let mut d = r.load(&p).unwrap();
    d.date = "2026-12-26T23:30:00+09:00".into();
    assert_eq!(r.site_path(&d, PostKind::Post), "/2026/12/26/hello-world/");
    assert_eq!(r.base_url(), "https://example.com");
    assert_eq!(Repo::find_root(&p), Some(r.root.clone()));
}

#[test]
fn import_image() {
    let (_t, r) = temp_repo();
    let a = r.import_image(&[1, 2], "スクリーンショット 2026.PNG").unwrap();
    let b = r.import_image(&[1, 2], "スクリーンショット 2026.PNG").unwrap();
    let c = r.import_image(&[3], "スクリーンショット 2026.PNG").unwrap();
    assert!(a.starts_with("/images/") && a.ends_with("/2026.png"), "{a}");
    assert_eq!(a, b);
    assert!(c.ends_with("/2026-2.png"), "{c}");
}

#[test]
fn slugs_and_names() {
    assert_eq!(repo::suggest_slug("Hello, Rust World!"), "hello-rust-world");
    assert!(repo::suggest_slug("日本語だけ").starts_with("post-"));
    assert!(repo::slug_is_valid("日本語スラッグ"));
    assert!(!repo::slug_is_valid("a b"));
    assert_eq!(repo::safe_file_name("My Photo.JPEG"), "my-photo.jpg");
}

#[test]
fn preview_html() {
    let html = preview::render_markdown("# T\n\n![a](//x.com/a.png)\n\n| a |\n|---|\n| b |\n\n<div>raw</div>\n");
    assert!(html.contains("<h1>T</h1>"));
    assert!(html.contains("src=\"https://x.com/a.png\""));
    assert!(html.contains("<table>"));
    assert!(html.contains("<div>raw</div>"));
}

#[test]
fn git_status_parsing() {
    let c = shell::parse_status(" M content/posts/a.md\0?? static/images/x.png\0R  new.md\0old.md\0");
    let paths: Vec<_> = c.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(paths, ["content/posts/a.md", "static/images/x.png", "new.md"]);
    assert_eq!(shell::shell_quote("it's"), "'it'\\''s'");
}

#[tokio::test]
async fn shell_runs() {
    let mut lines = vec![];
    let r = shell::run("echo hi; echo err 1>&2; exit 3", std::path::Path::new("/tmp"), |l| lines.push(l)).await.unwrap();
    assert_eq!(r.status, 3);
    assert!(lines.contains(&"hi".to_string()) && lines.contains(&"err".to_string()));
}

/// UTF-8 でない行 (macOS の rsync が出す日本語のファイル名) のあとも読み続け、
/// コマンドを途中で止めない。止めると転送が半分で終わり、終了コードが 0 でなくなる。
#[tokio::test]
async fn shell_keeps_reading_after_non_utf8_output() {
    let mut lines = vec![];
    // 観察 = e8 a6 b3 e5 af 9f を、rsync のように一部だけ \#ooo にしたもの。そのあと pipe の容量を超えるほど出す
    let cmd = r"printf 'category/\xe8\xa6\xb3\#345\xaf\#237/\n\xff\n'; yes line | head -n 50000; echo done";
    let r = shell::run(cmd, std::path::Path::new("/tmp"), |l| lines.push(l)).await.unwrap();
    assert!(r.ok(), "status {}", r.status);
    assert_eq!(lines[0], "category/観察/");
    assert_eq!(lines[1], "\u{fffd}");
    assert_eq!(lines.last().map(String::as_str), Some("done"));
    assert_eq!(lines.len(), 50003);
}

#[test]
fn decode_line_unescapes_rsync_octal() {
    assert_eq!(shell::decode_line(b"a\\#343\\#201\\#202b\r\n"), "aあb");
    // 8 進数でないものはそのまま
    assert_eq!(shell::decode_line(b"x\\#9z\\#4000"), "x\\#9z\\#4000");
}

/// 一時的なリポジトリと push 先で、公開の手順を実際に動かす。
#[tokio::test]
async fn publish_commits_only_selected_files() {
    let t = tempfile::tempdir().unwrap();
    let remote = t.path().join("remote.git");
    let work = t.path().join("work");
    fs::create_dir_all(work.join("content/posts")).unwrap();
    let q = |p: &std::path::Path| shell::shell_quote(&p.to_string_lossy());
    let setup = format!(
        "git init -q --bare {r} && git init -q -b main && git config user.email t@example.com && git config user.name t \
         && git remote add origin {r} && echo a > content/posts/a.md && echo x > other.txt \
         && git add -A && git commit -qm init && git push -q origin main",
        r = q(&remote)
    );
    assert!(shell::run(&setup, &work, |_| {}).await.unwrap().ok());

    fs::write(work.join("content/posts/日本語の記事.md"), "+++\n+++\n").unwrap();
    fs::create_dir_all(work.join("static/images/2026/12")).unwrap();
    fs::write(work.join("static/images/2026/12/x.png"), [1]).unwrap();
    fs::write(work.join("content/posts/a.md"), "b\n").unwrap();
    fs::write(work.join("other.txt"), "y\n").unwrap();

    let status = shell::run(shell::STATUS_COMMAND, &work, |_| {}).await.unwrap();
    let mut changed: Vec<_> = shell::parse_status(&status.output).into_iter().map(|c| c.path).collect();
    changed.sort();
    assert_eq!(changed, ["content/posts/a.md", "content/posts/日本語の記事.md", "static/images/2026/12/x.png"]);

    let paths = vec!["content/posts/日本語の記事.md".to_string(), "static/images/2026/12/x.png".to_string()];
    for s in shell::publish_steps(&paths, "記事「it's」を更新", true, true, None, Some("echo ok > deployed.txt")) {
        let r = shell::run(&s.command, &work, |_| {}).await.unwrap();
        assert!(r.ok(), "{}\n{}", s.command, r.output);
    }
    let log = shell::run(&format!("git --git-dir={} log -1 --name-only --format=%s main", q(&remote)), &work, |_| {}).await.unwrap();
    assert!(log.output.contains("記事「it's」を更新"), "{}", log.output);
    assert!(log.output.contains("x.png") && !log.output.contains("a.md"), "{}", log.output);
    assert!(work.join("deployed.txt").exists());
}

/// 別の Mac で push した記事を、起動時の pull で取り込む。
#[tokio::test]
async fn pull_fast_forwards_from_upstream() {
    let t = tempfile::tempdir().unwrap();
    let q = |p: &std::path::Path| shell::shell_quote(&p.to_string_lossy());
    let (remote, a, b) = (t.path().join("remote.git"), t.path().join("a"), t.path().join("b"));
    let cfg = "git config user.email t@example.com && git config user.name t";
    let setup = format!(
        "git init -q --bare -b main {r} && git clone -q {r} {a} && cd {a} && {cfg} && mkdir -p content/posts \
         && echo 1 > content/posts/x.md && git add -A && git commit -qm init && git push -q origin main \
         && git clone -q {r} {b}",
        r = q(&remote), a = q(&a), b = q(&b)
    );
    assert!(shell::run(&setup, t.path(), |_| {}).await.unwrap().ok());

    // 取り込むものが無い
    assert_eq!(shell::pull(&b).await.unwrap(), shell::PullOutcome::UpToDate);

    // a で 2 件 push → b で取り込む
    let push = format!("{cfg} && echo 2 > content/posts/y.md && git add -A && git commit -qm y \
         && echo 3 > content/posts/z.md && git add -A && git commit -qm z && git push -q origin main");
    assert!(shell::run(&push, &a, |_| {}).await.unwrap().ok());
    assert_eq!(shell::pull(&b).await.unwrap(), shell::PullOutcome::Updated(2));
    assert!(b.join("content/posts/z.md").exists());

    // 手元で書きかけの記事を、取り込みが上書きしそうなら止める (書きかけは残る)
    let edit = format!("{cfg} && echo 4 > content/posts/x.md && git commit -qam x && git push -q origin main");
    assert!(shell::run(&edit, &a, |_| {}).await.unwrap().ok());
    fs::write(b.join("content/posts/x.md"), "書きかけ\n").unwrap();
    assert!(matches!(shell::pull(&b).await.unwrap(), shell::PullOutcome::Failed(_)));
    assert_eq!(fs::read_to_string(b.join("content/posts/x.md")).unwrap(), "書きかけ\n");

    // 追跡するブランチが無い
    let solo = t.path().join("solo");
    assert!(shell::run(&format!("git init -q {}", q(&solo)), t.path(), |_| {}).await.unwrap().ok());
    assert_eq!(shell::pull(&solo).await.unwrap(), shell::PullOutcome::NoUpstream);
}

#[test]
fn visibility_and_status() {
    // 書いていなければ公開。書き換えなければ差分は出ない
    let d = PostDocument::parse(SAMPLE).unwrap();
    assert_eq!(d.visibility, Visibility::Public);
    assert_eq!(d.status(), Status::Public);
    assert_eq!(d.serialize(), SAMPLE);

    // 限定公開にすると visibility を書き、下書きは外れる
    let mut d2 = d.clone();
    d2.set_status(Status::Unlisted);
    let text = d2.serialize();
    assert!(text.contains("visibility = \"unlisted\""), "{text}");
    assert!(text.contains("draft = false"));
    let back = PostDocument::parse(&text).unwrap();
    assert_eq!(back.status(), Status::Unlisted);
    assert!(back.status().is_live());

    // 非公開
    d2.set_status(Status::Private);
    let back = PostDocument::parse(&d2.serialize()).unwrap();
    assert_eq!(back.status(), Status::Private);
    assert!(!back.status().is_live());

    // 下書きにすると visibility は消える
    d2.set_status(Status::Draft);
    let text = d2.serialize();
    assert!(!text.contains("visibility"), "{text}");
    assert!(text.contains("draft = true"));
    assert_eq!(PostDocument::parse(&text).unwrap().status(), Status::Draft);

    // 公開に戻すと元のファイルと同じ
    d2.set_status(Status::Public);
    assert_eq!(d2.serialize(), SAMPLE);

    // "public" と明示してあれば、そのまま残す
    let explicit = SAMPLE.replace("draft = false\n", "draft = false\nvisibility = \"public\"\n");
    let e = PostDocument::parse(&explicit).unwrap();
    assert_eq!(e.status(), Status::Public);
    assert_eq!(e.serialize(), explicit);

    // 知らない値は読めない
    assert!(PostDocument::parse(&SAMPLE.replace("draft = false\n", "draft = false\nvisibility = \"secret\"\n")).is_err());
}

#[test]
fn trash_refuses_files_outside_content() {
    let (t, r) = temp_repo();
    fs::write(t.path().join("site.toml.bak"), "x").unwrap();
    assert!(r.trash(&t.path().join("site.toml.bak")).is_err());
    fs::write(t.path().join("content/posts/note.txt"), "x").unwrap();
    assert!(r.trash(&t.path().join("content/posts/note.txt")).is_err());
    assert!(r.trash(&t.path().join("content/posts/missing.md")).is_err());
    assert!(t.path().join("site.toml.bak").exists());
}

/// 本当にゴミ箱に移す (ゴミ箱にファイルが残るので、ふだんは走らせない): cargo test -- --ignored
#[test]
#[ignore]
fn trash_moves_post_to_trash() {
    let (_t, r) = temp_repo();
    let p = r.check_new(PostKind::Post, "vedit-trash-test").unwrap();
    r.save(&PostDocument::new("消す", "2026-12-26T18:00:00+09:00", "vedit-trash-test"), &p).unwrap();
    r.trash(&p).unwrap();
    assert!(!p.exists());
}

fn draft_store(t: &tempfile::TempDir) -> DraftStore {
    let dir = t.path().join("drafts");
    fs::create_dir_all(&dir).unwrap();
    DraftStore::new(dir)
}

#[test]
fn local_drafts_stay_out_of_blog_until_published() {
    let (t, r) = temp_repo();
    let store = draft_store(&t);
    assert!(store.list().unwrap().is_empty());
    let a = store.create(&r, PostKind::Post, "一つ目", "first").unwrap();
    let b = store.create(&r, PostKind::Page, "二つ目", "second").unwrap();
    assert!(store.create(&r, PostKind::Post, "重複", "first").is_err());
    assert_eq!(store.list().unwrap().len(), 2);
    assert_eq!(store.path(&a.id), t.path().join("drafts/first.md"));
    assert!(r.list(PostKind::Post).is_empty() && r.list(PostKind::Page).is_empty());

    let base = a.document().unwrap();
    let mut doc = base.clone();
    doc.body = "\n本文 \"引用\"\n".into();
    doc.tags = vec!["Rust".into()];
    assert_eq!(store.save(&a.id, &base, &doc).unwrap(), Saved::Done);
    assert_eq!(store.get(&a.id).unwrap().document().unwrap(), doc);
    assert_eq!(store.get(&b.id).unwrap(), b);

    let path = store.publish(&r, &a.id, &doc, Status::Unlisted).unwrap();
    assert_eq!(path, r.dir(PostKind::Post).join("first.md"));
    assert!(!fs::read_to_string(&path).unwrap().contains("vedit"));
    let published = r.load(&path).unwrap();
    assert_eq!(published.status(), Status::Unlisted);
    assert_eq!((&published.body, &published.tags), (&doc.body, &doc.tags));
    let left = store.list().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, b.id);
    let page = store.publish(&r, &b.id, &b.document().unwrap(), Status::Public).unwrap();
    assert_eq!(page, r.dir(PostKind::Page).join("second.md"));
}

#[test]
fn publishing_draft_sets_date_and_refuses_conflicts() {
    let (t, r) = temp_repo();
    let store = draft_store(&t);
    let old = "2020-01-01T00:00:00+09:00";
    // 作ったままの日時なら、公開したときの日時になる
    let a = store.create(&r, PostKind::Post, "a", "aaa").unwrap();
    let file = store.path(&a.id);
    let text = fs::read_to_string(&file).unwrap().replace(&a.document().unwrap().date, old);
    fs::write(&file, text).unwrap();
    let base = store.get(&a.id).unwrap().document().unwrap();
    assert_eq!(base.date, old);
    assert_ne!(store.check_publish(&r, &a.id, &base, Status::Public).unwrap().0.date, old);
    // 自分で決めた日時は残す
    let mut doc = base.clone();
    doc.date = "2021-02-03T04:05:00+09:00".into();
    store.save(&a.id, &base, &doc).unwrap();
    assert_eq!(store.check_publish(&r, &a.id, &doc, Status::Public).unwrap().0.date, doc.date);
    // 画面に出ている内容と違えば公開しない
    assert!(store.publish(&r, &a.id, &base, Status::Public).is_err());
    assert!(r.list(PostKind::Post).is_empty());

    // 同じ名前の記事があれば上書きせず、下書きも残す
    let existing = r.dir(PostKind::Post).join("aaa.md");
    fs::write(&existing, SAMPLE).unwrap();
    assert!(store.publish(&r, &a.id, &doc, Status::Public).is_err());
    assert_eq!(fs::read_to_string(&existing).unwrap(), SAMPLE);
    assert_eq!(store.list().unwrap().len(), 1);
}

#[test]
fn draft_changed_elsewhere_is_not_overwritten() {
    let (t, r) = temp_repo();
    let store = draft_store(&t);
    let a = store.create(&r, PostKind::Page, "a", "aaa").unwrap();
    let base = a.document().unwrap();
    let mut mine = base.clone();
    mine.body = "こちら".into();

    // 画面に出ない項目だけの変更でも上書きしない
    let theirs = fs::read_to_string(store.path("aaa")).unwrap().replace("[vedit]", "[extra]\nx = 1\n\n[vedit]");
    fs::write(store.path("aaa"), &theirs).unwrap();
    assert_eq!(store.save("aaa", &base, &mine).unwrap(), Saved::Changed("aaa-2".into()));
    assert_eq!(fs::read_to_string(store.path("aaa")).unwrap(), theirs);
    let copy = store.get("aaa-2").unwrap();
    assert_eq!((copy.kind, copy.document().unwrap()), (PostKind::Page, mine.clone()));

    // 改行コードだけの違いは変更とみなさない
    fs::write(store.path("aaa-2"), mine.serialize().replace('\n', "\r\n")).unwrap();
    let mut next = mine.clone();
    next.title = "b".into();
    assert_eq!(store.save("aaa-2", &mine, &next).unwrap(), Saved::Done);

    // ほかで消されていても、書いたものは残す
    fs::remove_file(store.path("aaa-2")).unwrap();
    assert_eq!(store.save("aaa-2", &next, &mine).unwrap(), Saved::Gone("aaa-2".into()));
    assert_eq!(store.get("aaa-2").unwrap().document().unwrap(), mine);
}

#[test]
fn unreadable_drafts_and_missing_folder() {
    let (t, r) = temp_repo();
    let store = draft_store(&t);
    // 読めないファイルがあっても、ほかの下書きは使える
    fs::write(store.path("memo"), "前付けのないメモ").unwrap();
    fs::write(store.dir.join(".x.md.vedit-tmp"), "x").unwrap();
    fs::write(store.dir.join("note.txt"), "x").unwrap();
    store.create(&r, PostKind::Post, "a", "aaa").unwrap();
    let list = store.list().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().any(|d| d.id == "memo" && d.document().is_err()));
    // 見えないフォルダを勝手に作らない
    let gone = DraftStore::new(t.path().join("unmounted"));
    assert!(gone.list().is_err());
    let doc = list.iter().find(|d| d.id == "aaa").unwrap().document().unwrap();
    assert!(gone.save("aaa", &doc, &doc).is_err());
    assert!(!gone.dir.exists());
}

#[test]
fn moving_drafts_keeps_both_on_name_clash() {
    let (t, r) = temp_repo();
    let store = draft_store(&t);
    store.create(&r, PostKind::Post, "a", "aaa").unwrap();
    store.create(&r, PostKind::Post, "b", "bbb").unwrap();
    assert_eq!(store.move_to(&store).unwrap(), 0);
    assert_eq!(store.list().unwrap().len(), 2);
    let to = DraftStore::new(t.path().join("cloud"));
    assert!(store.move_to(&to).is_err());
    assert_eq!(store.list().unwrap().len(), 2);
    fs::create_dir(&to.dir).unwrap();
    fs::write(to.path("aaa"), SAMPLE).unwrap();
    fs::copy(store.path("bbb"), to.path("bbb")).unwrap(); // 前に途中まで移したもの
    assert_eq!(store.move_to(&to).unwrap(), 2);
    assert!(store.list().unwrap().is_empty());
    assert_eq!(fs::read_to_string(to.path("aaa")).unwrap(), SAMPLE);
    assert_eq!(to.get("aaa-2").unwrap().document().unwrap().title, "a");
    assert_eq!(to.list().unwrap().len(), 3);
}

#[test]
fn imports_drafts_json() {
    let (t, r) = temp_repo();
    let store = draft_store(&t);
    let file = t.path().join("drafts.json");
    assert_eq!(store.import_json(&file).unwrap(), 0);
    for bad in ["{ broken", r#"{"version": 99, "drafts": []}"#] {
        fs::write(&file, bad).unwrap();
        assert!(store.import_json(&file).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), bad);
    }
    let created = "2026-12-28T10:00:00+09:00";
    let text = |slug: &str| PostDocument::new("題", created, slug).serialize();
    let draft = |id: &str, kind: &str, modified: &str, text: &str| {
        serde_json::json!({ "id": id, "kind": kind, "created": created, "modified": modified, "text": text })
    };
    let json = serde_json::json!({ "version": 1, "drafts": [
        draft("1", "post", "2026-12-28T12:00:00+09:00", &text("new")),
        draft("2", "page", "2026-12-28T11:00:00+09:00", &text("old")),
        draft("3", "post", "2026-12-28T10:30:00+09:00", "壊れた中身"),
    ]})
    .to_string();
    // 途中で止まってやり直しても増えない
    for _ in 0..2 {
        fs::write(&file, &json).unwrap();
        assert_eq!(store.import_json(&file).unwrap(), 3);
        assert!(!file.exists());
    }
    assert_eq!(fs::read_to_string(t.path().join("drafts.json.bak")).unwrap(), json);
    assert!(t.path().join("drafts.json.bak2").exists());
    let list = store.list().unwrap();
    assert_eq!(list.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["new", "old", "3"]);
    assert_eq!(list[1].kind, PostKind::Page);
    let doc = list[0].document().unwrap();
    assert_ne!(store.check_publish(&r, "new", &doc, Status::Public).unwrap().0.date, created);
}

#[test]
fn no_conflicts_on_plain_files() {
    let (t, r) = temp_repo();
    let store = draft_store(&t);
    store.create(&r, PostKind::Post, "a", "aaa").unwrap();
    assert_eq!(store.recover_conflicts().unwrap(), 0);
    assert_eq!(store.list().unwrap().len(), 1);
}

#[test]
fn overlay_adds_drafts_without_touching_blog() {
    let (t, r) = temp_repo();
    fs::write(t.path().join("content/posts/a.md"), SAMPLE).unwrap();
    fs::write(t.path().join("content/taxonomies.toml"), "").unwrap();
    fs::create_dir_all(t.path().join("static/images")).unwrap();
    fs::write(t.path().join("static/images/x.png"), [1]).unwrap();
    let store = draft_store(&t);
    store.create(&r, PostKind::Post, "下書き", "draft").unwrap();
    // 同じ URL になるものと読めないものは出さない (sitegen が止まるため)
    fs::copy(store.path("draft"), store.path("draft-2")).unwrap();
    fs::write(store.path("same-as-post"), SAMPLE).unwrap();
    fs::write(store.path("memo"), "メモ").unwrap();
    let dir = t.path().join("cache/root");
    // 2 回目は作り直す。元のファイルは消えない
    for _ in 0..2 {
        drafts::overlay(&r, &store.list().unwrap(), &dir).unwrap();
    }
    assert_eq!(Repo::new(&dir).list(PostKind::Post).len(), 2);
    assert!(dir.join("static/images/x.png").exists() && dir.join("content/taxonomies.toml").exists());
    assert_eq!(r.list(PostKind::Post).len(), 1);
    assert!(t.path().join("static/images/x.png").exists());
    assert_eq!(store.list().unwrap().len(), 4);
}

/// ゴミ箱にファイルが残るので、ふだんは走らせない。
#[test]
#[ignore]
fn trash_removes_only_that_draft() {
    let (t, r) = temp_repo();
    let store = draft_store(&t);
    let a = store.create(&r, PostKind::Post, "消す", "vedit-trash-draft").unwrap();
    store.create(&r, PostKind::Post, "残す", "keep").unwrap();
    store.trash(&a.id).unwrap();
    assert_eq!(store.list().unwrap().len(), 1);
}

/// ブログにサムネイルの仕組みがあれば、コミットの前に作り、作った画像と書き換わった記事もコミットに入れる。
#[tokio::test]
async fn publish_makes_thumbnails_before_commit() {
    let t = tempfile::tempdir().unwrap();
    let work = t.path().join("work");
    fs::create_dir_all(work.join("content/posts")).unwrap();
    fs::create_dir_all(work.join(shell::THUMBNAIL_DIR)).unwrap();
    let setup = "git init -q -b main && git config user.email t@example.com && git config user.name t \
         && touch static/uploads/thumbnails/.keep && git add -A && git commit -qm init";
    assert!(shell::run(setup, &work, |_| {}).await.unwrap().ok());
    // Makefile に thumbnails が無ければ作らない
    assert_eq!(shell::thumbnail_command(&work), None);
    fs::write(
        work.join("Makefile"),
        "thumbnails:\n\techo jpg > static/uploads/thumbnails/a.jpg && echo 'thumbnail = \"/uploads/thumbnails/a.jpg\"' >> content/posts/a.md\n",
    )
    .unwrap();
    let cmd = shell::thumbnail_command(&work);
    assert!(cmd.is_some_and(|c| c.starts_with("make thumbnails")), "{cmd:?}");

    fs::write(work.join("content/posts/a.md"), "title\n").unwrap();
    let paths = vec!["content/posts/a.md".to_string()];
    let steps = shell::publish_steps(&paths, "記事「a」を公開", true, false, cmd, None);
    assert_eq!(steps.len(), 2);
    for s in steps {
        let r = shell::run(&s.command, &work, |_| {}).await.unwrap();
        assert!(r.ok(), "{}\n{}", s.command, r.output);
    }
    let log = shell::run("git log -1 --name-only --format=%s", &work, |_| {}).await.unwrap();
    assert!(log.output.contains("content/posts/a.md") && log.output.contains("static/uploads/thumbnails/a.jpg"), "{}", log.output);
    let posted = shell::run("git show HEAD:content/posts/a.md", &work, |_| {}).await.unwrap();
    assert!(posted.output.contains("thumbnail = "), "{}", posted.output);

    // 作れなくても、コミットは続ける
    fs::write(work.join("Makefile"), "thumbnails:\n\texit 1\n").unwrap();
    fs::write(work.join("content/posts/a.md"), "title 2\n").unwrap();
    for s in shell::publish_steps(&paths, "記事「a」を更新", true, false, shell::thumbnail_command(&work), None) {
        let r = shell::run(&s.command, &work, |_| {}).await.unwrap();
        assert!(r.ok(), "{}\n{}", s.command, r.output);
    }
    let log = shell::run("git log -1 --format=%s", &work, |_| {}).await.unwrap();
    assert!(log.output.contains("記事「a」を更新"), "{}", log.output);
}

#[test]
fn schedule_round_trips_in_draft_front_matter() {
    let (t, r) = temp_repo();
    let store = draft_store(&t);
    let a = store.create(&r, PostKind::Post, "予約", "yoyaku").unwrap();
    let base = a.document().unwrap();
    assert_eq!(base.schedule, None);

    let mut doc = base.clone();
    doc.date = "2030-01-02T09:00:00+09:00".into();
    doc.schedule = Some(Schedule::new(&doc.date, Status::Unlisted));
    assert_ne!(doc, base, "予約を変えたら保存が要る");
    store.save(&a.id, &base, &doc).unwrap();
    let text = fs::read_to_string(store.path(&a.id)).unwrap();
    assert!(text.contains("publish_at = \"2030-01-02T09:00:00+09:00\""), "{text}");
    assert!(text.contains("publish_status = \"unlisted\""), "{text}");
    let back = store.get(&a.id).unwrap().document().unwrap();
    assert_eq!(back, doc);
    // kind と created は残る
    assert_eq!(store.get(&a.id).unwrap().kind, PostKind::Post);
    assert!(text.contains("created ="));

    // 取り消すと消える
    let mut cancel = back.clone();
    cancel.schedule = None;
    store.save(&a.id, &back, &cancel).unwrap();
    let text = fs::read_to_string(store.path(&a.id)).unwrap();
    assert!(!text.contains("publish_"), "{text}");
    assert!(text.contains("created ="));

    assert!(PostDocument::parse("+++\ntitle = \"a\"\ndate = \"x\"\nslug = \"a\"\n[vedit]\npublish_at = \"いつか\"\n+++\n").is_err());
}

#[test]
fn due_drafts_skip_future_and_failed() {
    let (t, r) = temp_repo();
    let store = draft_store(&t);
    let now = parse_date("2030-01-02T09:00:00+09:00").unwrap();
    let set = |slug: &str, at: &str, error: Option<&str>| {
        let d = store.create(&r, PostKind::Post, slug, slug).unwrap();
        let base = d.document().unwrap();
        let mut doc = base.clone();
        doc.schedule = Some(Schedule { at: at.into(), status: Status::Public, error: error.map(Into::into) });
        store.save(&d.id, &base, &doc).unwrap();
    };
    set("later", "2030-01-02T09:01:00+09:00", None);
    set("second", "2030-01-02T08:59:00+09:00", None);
    set("first", "2030-01-01T23:00:00+00:00", None);
    set("failed", "2030-01-01T00:00:00+09:00", Some("だめ"));
    store.create(&r, PostKind::Post, "plain", "plain").unwrap();
    let due: Vec<String> = store.due(now).unwrap().into_iter().map(|(d, _)| d.id).collect();
    assert_eq!(due, ["first", "second"]);
}

/// 予約の時刻を過ぎた下書きを、記事にしてコミット・push・転送する。
#[tokio::test]
async fn run_due_publishes_and_commits_only_scheduled_posts() {
    let t = tempfile::tempdir().unwrap();
    let q = |p: &std::path::Path| shell::shell_quote(&p.to_string_lossy());
    let (remote, work) = (t.path().join("remote.git"), t.path().join("work"));
    let setup = format!(
        "git init -q --bare -b main {r} && git clone -q {r} {w} && cd {w} && git config user.email t@example.com \
         && git config user.name t && mkdir -p content/posts && printf 'base_url = \"x\"\\n' > site.toml \
         && echo a > content/posts/a.md && git add -A && git commit -qm init && git push -q origin main",
        r = q(&remote), w = q(&work)
    );
    assert!(shell::run(&setup, t.path(), |_| {}).await.unwrap().ok());
    let r = Repo::new(&work);
    let store = draft_store(&t);
    let opts = schedule::Options { push: true, deploy: Some("echo ok > deployed.txt".into()), lock: t.path().join("lock") };

    // 予約なし・未来の予約だけなら、何もしない (Git にも触らない)
    store.create(&r, PostKind::Post, "ただの下書き", "plain").unwrap();
    let future = store.create(&r, PostKind::Post, "未来", "future").unwrap();
    let base = future.document().unwrap();
    let mut doc = base.clone();
    doc.schedule = Some(Schedule::new("2999-01-01T00:00:00+09:00", Status::Public));
    store.save(&future.id, &base, &doc).unwrap();
    assert!(schedule::run_due(&r, &store, &opts, |_| {}).await.unwrap().is_empty());
    assert!(!work.join("deployed.txt").exists());

    // 時刻を過ぎた予約と、手元の関係ない変更
    let due = store.create(&r, PostKind::Post, "予約した記事", "due").unwrap();
    let base = due.document().unwrap();
    let mut doc = base.clone();
    doc.date = "2020-05-06T07:08:00+09:00".into();
    doc.schedule = Some(Schedule::new(&doc.date, Status::Unlisted));
    store.save(&due.id, &base, &doc).unwrap();
    // スラッグがぶつかる予約は失敗として下書きに残す
    fs::write(work.join("content/posts/clash.md"), "+++\ntitle = \"c\"\ndate = \"2020-01-01T00:00:00+09:00\"\nslug = \"clash\"\n+++\n").unwrap();
    let clash = store.create(&r, PostKind::Post, "ぶつかる", "clash2").unwrap();
    let base = clash.document().unwrap();
    let mut cdoc = base.clone();
    cdoc.slug = "clash".into();
    cdoc.schedule = Some(Schedule::new("2020-01-01T00:00:00+09:00", Status::Public));
    store.save(&clash.id, &base, &cdoc).unwrap();
    fs::write(work.join("content/posts/a.md"), "書きかけ\n").unwrap();

    let mut log = vec![];
    let report = schedule::run_due(&r, &store, &opts, |l| log.push(l)).await.unwrap();
    assert_eq!(report.published, [("予約した記事".to_string(), "content/posts/due.md".to_string())], "{log:?}");
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.step_error, None, "{log:?}");

    let post = r.load(&work.join("content/posts/due.md")).unwrap();
    assert_eq!((post.status(), post.date.as_str(), post.schedule.clone()), (Status::Unlisted, "2020-05-06T07:08:00+09:00", None));
    assert!(!fs::read_to_string(work.join("content/posts/due.md")).unwrap().contains("vedit"));
    let left: Vec<String> = store.list().unwrap().into_iter().map(|d| d.id).collect();
    assert!(!left.contains(&"due".to_string()) && left.contains(&"clash2".to_string()));
    let failed = store.get("clash2").unwrap().document().unwrap();
    assert!(failed.schedule.unwrap().error.is_some());

    let pushed = shell::run(&format!("git --git-dir={} log -1 --name-only --format=%s main", q(&remote)), &work, |_| {}).await.unwrap();
    assert!(pushed.output.contains("予約投稿: 記事「予約した記事」を公開"), "{}", pushed.output);
    assert!(pushed.output.contains("due.md") && !pushed.output.contains("a.md"), "{}", pushed.output);
    assert!(work.join("deployed.txt").exists());
    assert_eq!(fs::read_to_string(work.join("content/posts/a.md")).unwrap(), "書きかけ\n");

    // 失敗した予約はもう実行しない
    fs::remove_file(work.join("deployed.txt")).unwrap();
    assert!(schedule::run_due(&r, &store, &opts, |_| {}).await.unwrap().is_empty());
    assert!(!work.join("deployed.txt").exists());
}
