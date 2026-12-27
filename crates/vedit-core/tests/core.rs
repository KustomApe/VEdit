use std::fs;
use std::path::PathBuf;

use vedit_core::post::{PostDocument, Status, Visibility};
use vedit_core::repo::{self, PostKind, Repo};
use vedit_core::{DraftStore, drafts, preview, shell};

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
    for s in shell::publish_steps(&paths, "記事「it's」を更新", true, true, Some("echo ok > deployed.txt")) {
        let r = shell::run(&s.command, &work, |_| {}).await.unwrap();
        assert!(r.ok(), "{}\n{}", s.command, r.output);
    }
    let log = shell::run(&format!("git --git-dir={} log -1 --name-only --format=%s main", q(&remote)), &work, |_| {}).await.unwrap();
    assert!(log.output.contains("記事「it's」を更新"), "{}", log.output);
    assert!(log.output.contains("x.png") && !log.output.contains("a.md"), "{}", log.output);
    assert!(work.join("deployed.txt").exists());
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

#[test]
fn local_drafts_stay_out_of_blog_until_published() {
    let (t, r) = temp_repo();
    let store = DraftStore::new(t.path().join("support/drafts.json"));
    assert!(store.list().unwrap().is_empty());
    let a = store.create(&r, PostKind::Post, "一つ目", "first").unwrap();
    let b = store.create(&r, PostKind::Page, "二つ目", "second").unwrap();
    assert!(store.create(&r, PostKind::Post, "重複", "first").is_err());
    assert_eq!(store.list().unwrap().len(), 2);
    assert!(r.list(PostKind::Post).is_empty() && r.list(PostKind::Page).is_empty());

    let mut doc = a.document().unwrap();
    doc.body = "\n本文 \"引用\"\n".into();
    doc.tags = vec!["Rust".into()];
    store.save(&a.id, &doc).unwrap();
    assert_eq!(store.get(&a.id).unwrap().document().unwrap(), doc);
    assert_eq!(store.get(&b.id).unwrap(), b);

    let path = store.publish(&r, &a.id, Status::Unlisted).unwrap();
    assert_eq!(path, r.dir(PostKind::Post).join("first.md"));
    let published = r.load(&path).unwrap();
    assert_eq!(published.status(), Status::Unlisted);
    assert_eq!((&published.body, &published.tags), (&doc.body, &doc.tags));
    let left = store.list().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, b.id);
    let page = store.publish(&r, &b.id, Status::Public).unwrap();
    assert_eq!(page, r.dir(PostKind::Page).join("second.md"));
}

#[test]
fn publishing_draft_sets_date_and_refuses_conflicts() {
    let (t, r) = temp_repo();
    let store = DraftStore::new(t.path().join("drafts.json"));
    let old = "2020-01-01T00:00:00+09:00";
    // 作ったままの日時なら、公開したときの日時になる
    let a = store.create(&r, PostKind::Post, "a", "aaa").unwrap();
    let text = fs::read_to_string(&store.path).unwrap().replace(&a.created, old);
    fs::write(&store.path, text).unwrap();
    assert_ne!(store.check_publish(&r, &a.id, Status::Public).unwrap().0.date, old);
    // 自分で決めた日時は残す
    let mut doc = store.get(&a.id).unwrap().document().unwrap();
    doc.date = "2021-02-03T04:05:00+09:00".into();
    store.save(&a.id, &doc).unwrap();
    assert_eq!(store.check_publish(&r, &a.id, Status::Public).unwrap().0.date, doc.date);

    // 同じ名前の記事があれば上書きせず、下書きも残す
    let existing = r.dir(PostKind::Post).join("aaa.md");
    fs::write(&existing, SAMPLE).unwrap();
    assert!(store.publish(&r, &a.id, Status::Public).is_err());
    assert_eq!(fs::read_to_string(&existing).unwrap(), SAMPLE);
    assert_eq!(store.list().unwrap().len(), 1);
}

#[test]
fn unreadable_draft_file_is_not_overwritten() {
    let (t, r) = temp_repo();
    let store = DraftStore::new(t.path().join("drafts.json"));
    for bad in ["{ broken", r#"{"version": 99, "drafts": []}"#] {
        fs::write(&store.path, bad).unwrap();
        assert!(store.list().is_err());
        assert!(store.create(&r, PostKind::Post, "a", "aaa").is_err());
        assert_eq!(fs::read_to_string(&store.path).unwrap(), bad);
    }
}

#[test]
fn overlay_adds_drafts_without_touching_blog() {
    let (t, r) = temp_repo();
    fs::write(t.path().join("content/posts/a.md"), SAMPLE).unwrap();
    fs::write(t.path().join("content/taxonomies.toml"), "").unwrap();
    fs::create_dir_all(t.path().join("static/images")).unwrap();
    fs::write(t.path().join("static/images/x.png"), [1]).unwrap();
    let store = DraftStore::new(t.path().join("drafts.json"));
    store.create(&r, PostKind::Post, "下書き", "draft").unwrap();
    let dir = t.path().join("cache/root");
    // 2 回目は作り直す。元のファイルは消えない
    for _ in 0..2 {
        drafts::overlay(&r, &store.list().unwrap(), &dir).unwrap();
    }
    assert_eq!(Repo::new(&dir).list(PostKind::Post).len(), 2);
    assert!(dir.join("static/images/x.png").exists() && dir.join("content/taxonomies.toml").exists());
    assert_eq!(r.list(PostKind::Post).len(), 1);
    assert!(t.path().join("static/images/x.png").exists());
}

/// ゴミ箱にファイルが残るので、ふだんは走らせない。
#[test]
#[ignore]
fn trash_removes_only_that_draft() {
    let (t, r) = temp_repo();
    let store = DraftStore::new(t.path().join("drafts.json"));
    let a = store.create(&r, PostKind::Post, "消す", "vedit-trash-draft").unwrap();
    store.create(&r, PostKind::Post, "残す", "keep").unwrap();
    store.trash(&a.id).unwrap();
    assert_eq!(store.list().unwrap().len(), 1);
}
