//! ローカルの下書き。1 件を 1 つの .md にして専用のフォルダに置き、公開するまでブログのフォルダには入れない。
//!
//! フォルダは iCloud Drive などに置いて、ほかの端末と共有できる。そのため、読み込んだあとに
//! ほかで変わったファイルは上書きせず、こちらの変更を別のファイルに残す。
//! 投稿か固定ページかと、作った日時は前付けの `[vedit]` に書き、公開するときに外す。

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, FixedOffset, Local};
use serde::Deserialize;

use crate::post::{PostDocument, Status, now_string, parse_date};
use crate::repo::{PostKind, Repo, symlink, trash_file, write_atomic};

/// 下書き 1 件。
#[derive(Debug, Clone, PartialEq)]
pub struct LocalDraft {
    /// ファイル名から .md を除いたもの。スラッグを変えても変わらない。
    pub id: String,
    pub kind: PostKind,
    /// ファイルを最後に変えた日時。
    pub modified: DateTime<Local>,
    /// 読めなければ理由。
    doc: Result<PostDocument, String>,
}

impl LocalDraft {
    pub fn document(&self) -> Result<PostDocument> {
        self.doc.clone().map_err(|e| anyhow!(e))
    }
}

/// 保存した結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    Done,
    /// ほかで変わっていたので上書きせず、この id の新しい下書きに書いた。
    Changed(String),
    /// ほかで公開・削除されていたので、この id の新しい下書きに書いた。
    Gone(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftStore {
    pub dir: PathBuf,
}

impl DraftStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        DraftStore { dir: dir.into() }
    }

    pub fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.md"))
    }

    /// 下書きのファイルの id。書きかけのファイル (先頭が .) は除く。
    fn ids(&self) -> Result<Vec<String>> {
        // フォルダは勝手に作らない (iCloud や外付けディスクが見えないだけのときに、別の場所へ書かないように)
        let entries = fs::read_dir(&self.dir).with_context(|| format!("下書きのフォルダ {} を開けません", self.dir.display()))?;
        let mut out = vec![];
        for e in entries {
            let name = e?.file_name().to_string_lossy().into_owned();
            if let Some(id) = name.strip_suffix(".md").filter(|id| !id.is_empty() && !id.starts_with('.')) {
                out.push(id.to_string());
            }
        }
        Ok(out)
    }

    fn load(&self, id: &str) -> LocalDraft {
        let path = self.path(id);
        let modified = fs::metadata(&path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        let doc = fs::read_to_string(&path).map_err(anyhow::Error::from).and_then(|t| PostDocument::parse(&t));
        let kind = match doc.as_ref().ok().and_then(|d| d.draft_info("kind")) {
            Some("page") => PostKind::Page,
            _ => PostKind::Post,
        };
        LocalDraft { id: id.into(), kind, modified: modified.into(), doc: doc.map_err(|e| format!("{e:#}")) }
    }

    /// 最後に保存したものから順に返す。読めないファイルも、理由を付けて返す。
    pub fn list(&self) -> Result<Vec<LocalDraft>> {
        let mut drafts: Vec<_> = self.ids()?.iter().map(|id| self.load(id)).collect();
        drafts.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.id.cmp(&b.id)));
        Ok(drafts)
    }

    pub fn get(&self, id: &str) -> Result<LocalDraft> {
        if !self.path(id).exists() {
            bail!("この下書きはもうありません");
        }
        Ok(self.load(id))
    }

    /// ほかと重ならないファイル名で書いて、その id を返す。
    fn write_new(&self, name: &str, data: &[u8]) -> Result<String> {
        let name: String = name.chars().map(|c| if c == '/' || c == ':' || c.is_control() { '-' } else { c }).take(60).collect();
        let name = match name.trim_start_matches('.') {
            "" => "draft",
            n => n,
        };
        let id = (1..)
            .map(|n| if n == 1 { name.to_string() } else { format!("{name}-{n}") })
            .find(|id| !self.path(id).exists())
            .unwrap();
        write_atomic(&self.path(&id), data)?;
        Ok(id)
    }

    /// 新しい下書きを作る。スラッグはブログの記事とも、ほかの下書きとも重ならないようにする。
    pub fn create(&self, repo: &Repo, kind: PostKind, title: &str, slug: &str) -> Result<LocalDraft> {
        let slug = slug.trim();
        repo.check_new(kind, slug)?;
        if self.list()?.iter().any(|d| d.kind == kind && d.document().is_ok_and(|x| x.slug == slug)) {
            bail!("スラッグ「{slug}」の下書きはもうあります。");
        }
        let now = now_string();
        let mut doc = PostDocument::new(title, &now, slug);
        doc.set_draft_info("kind", kind.key());
        doc.set_draft_info("created", &now);
        let id = self.write_new(slug, doc.serialize().as_bytes())?;
        self.get(&id)
    }

    /// 保存する。`base` は読み込んだとき (か最後に保存したとき) の内容で、ファイルがそれと違えば上書きしない。
    pub fn save(&self, id: &str, base: &PostDocument, doc: &PostDocument) -> Result<Saved> {
        let path = self.path(id);
        let text = doc.serialize();
        match fs::read_to_string(&path) {
            Ok(disk) if disk == text => Ok(Saved::Done),
            Ok(disk) if is_same(&disk, base) => write_atomic(&path, text.as_bytes()).map(|()| Saved::Done),
            Ok(_) => self.write_new(id, text.as_bytes()).map(Saved::Changed),
            // フォルダごと見えないときは、次の書き込みがエラーになる
            Err(e) if e.kind() == ErrorKind::NotFound => self.write_new(id, text.as_bytes()).map(Saved::Gone),
            Err(e) => Err(e).with_context(|| format!("{} を読めません", path.display())),
        }
    }

    /// 下書きのファイルをゴミ箱に移す。
    pub fn trash(&self, id: &str) -> Result<()> {
        trash_file(&self.path(id))
    }

    /// 公開できるか確かめて、書き出す記事と置き場所を返す。
    /// `base` は画面に出ている内容。ほかで変わっていれば、見ていない内容を公開しないように断る。
    pub fn check_publish(&self, repo: &Repo, id: &str, base: &PostDocument, status: Status) -> Result<(PostDocument, PathBuf)> {
        let d = self.get(id)?;
        let mut doc = d.document()?;
        if doc.serialize() != base.serialize() {
            bail!("ほかの端末かアプリで変更されています。内容を確かめてから、もう一度公開してください。");
        }
        if doc.title.trim().is_empty() {
            bail!("タイトルを入れてください。");
        }
        let path = repo.check_new(d.kind, &doc.slug)?;
        doc.set_status(status);
        // 作ったときの日時のままなら、公開した日時にする
        if doc.draft_info("created") == Some(doc.date.as_str()) {
            doc.date = now_string();
        }
        doc.clear_draft_info();
        Ok((doc, path))
    }

    /// 下書きをブログの記事ファイルにして、下書きの一覧から外す。
    /// 先に記事を書くので、途中で止まっても内容は失われない。
    pub fn publish(&self, repo: &Repo, id: &str, base: &PostDocument, status: Status) -> Result<PathBuf> {
        let (doc, path) = self.check_publish(repo, id, base, status)?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        repo.save(&doc, &path)?;
        if let Err(e) = fs::remove_file(self.path(id)) {
            // 記事と下書きの両方に残さない
            let _ = fs::remove_file(&path);
            return Err(e).with_context(|| format!("{} を消せません", self.path(id).display()));
        }
        Ok(path)
    }

    /// 予約の時刻を過ぎた下書き (古い予約から順)。読めない下書きと、前回失敗したものは除く。
    pub fn due(&self, now: DateTime<FixedOffset>) -> Result<Vec<(LocalDraft, PostDocument)>> {
        let mut out: Vec<_> = self
            .list()?
            .into_iter()
            .filter_map(|d| {
                let doc = d.document().ok()?;
                doc.schedule.as_ref().is_some_and(|s| s.is_due(now)).then_some((d, doc))
            })
            .collect();
        out.sort_by_key(|(_, doc)| doc.schedule.as_ref().and_then(|s| parse_date(&s.at)));
        Ok(out)
    }

    /// 予約投稿に失敗した理由を下書きに書く。予約し直すまで、もう実行しない。
    pub fn mark_failed(&self, id: &str, base: &PostDocument, why: &str) -> Result<()> {
        let mut doc = base.clone();
        if let Some(s) = doc.schedule.as_mut() {
            s.error = Some(why.to_string());
        }
        self.save(id, base, &doc).map(|_| ())
    }

    /// 同じ内容のファイルがもうあれば何もしない (途中で止まった移動をやり直しても増えないように)。
    fn add(&self, name: &str, data: &[u8], modified: Option<SystemTime>) -> Result<()> {
        for id in self.ids()? {
            if fs::read(self.path(&id)).is_ok_and(|d| d == data) {
                return Ok(());
            }
        }
        let id = self.write_new(name, data)?;
        if let Some(t) = modified {
            // 並び順のためだけなので、できなくてもかまわない
            let _ = fs::File::options().write(true).open(self.path(&id)).and_then(|f| f.set_modified(t));
        }
        Ok(())
    }

    /// すべての下書きを別のフォルダへ移す。全部を書き終えてから元を消す。
    pub fn move_to(&self, to: &DraftStore) -> Result<usize> {
        if self.dir.canonicalize()? == to.dir.canonicalize()? {
            return Ok(0);
        }
        let ids = self.ids()?;
        for id in &ids {
            let path = self.path(id);
            let data = fs::read(&path).with_context(|| format!("{} を読めません", path.display()))?;
            to.add(id, &data, fs::metadata(&path)?.modified().ok())?;
        }
        for id in &ids {
            fs::remove_file(self.path(id))?;
        }
        Ok(ids.len())
    }

    /// 0.2.5 の下書き (1 つの JSON ファイル) を取り込む。元のファイルは名前を変えて残す。
    pub fn import_json(&self, file: &Path) -> Result<usize> {
        #[derive(Deserialize)]
        struct Old {
            version: u32,
            drafts: Vec<OldDraft>,
        }
        #[derive(Deserialize)]
        struct OldDraft {
            id: String,
            kind: PostKind,
            created: String,
            modified: String,
            text: String,
        }
        let data = match fs::read(file) {
            Ok(d) => d,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e).with_context(|| format!("{} を読めません", file.display())),
        };
        let old: Old = serde_json::from_slice(&data).with_context(|| format!("前の版の下書き {} が読めません", file.display()))?;
        if old.version != 1 {
            bail!("前の版の下書き {} は読めません (version {})", file.display(), old.version);
        }
        // 古いものから書いて、日時を設定できなくても順番が保たれるようにする
        let mut drafts = old.drafts;
        drafts.sort_by(|a, b| a.modified.cmp(&b.modified));
        for d in &drafts {
            let (name, text) = match PostDocument::parse(&d.text) {
                Ok(mut doc) => {
                    doc.set_draft_info("kind", d.kind.key());
                    doc.set_draft_info("created", &d.created);
                    (doc.slug.clone(), doc.serialize())
                }
                Err(_) => (d.id.clone(), d.text.clone()),
            };
            self.add(&name, text.as_bytes(), parse_date(&d.modified).map(Into::into))?;
        }
        let backup = (1..)
            .map(|n| file.with_extension(if n == 1 { "json.bak".into() } else { format!("json.bak{n}") }))
            .find(|p| !p.exists())
            .unwrap();
        fs::rename(file, &backup)?;
        Ok(drafts.len())
    }

    /// 2 台が同時に変えて iCloud が片方を選んだとき、選ばれなかったほうを別の下書きとして取り出す。
    /// 戻り値は取り出した数。
    pub fn recover_conflicts(&self) -> Result<usize> {
        let mut n = 0;
        #[cfg(target_os = "macos")]
        for id in self.ids()? {
            n += crate::conflicts::take(&self.path(&id), |data| self.add(&id, data, None))?;
        }
        Ok(n)
    }
}

fn is_same(text: &str, doc: &PostDocument) -> bool {
    PostDocument::parse(text).is_ok_and(|d| d.serialize() == doc.serialize())
}

/// プレビュー用に、ブログのフォルダに下書きを重ねたフォルダを `dir` に作る (元のファイルはリンクで参照する)。
/// `dir` は作り直すので、VEdit のキャッシュの中を渡す。
pub fn overlay(repo: &Repo, drafts: &[LocalDraft], dir: &Path) -> Result<()> {
    if dir.exists() {
        // リンクは外すだけで、リンク先のファイルは消えない
        fs::remove_dir_all(dir).with_context(|| format!("{} を消せません", dir.display()))?;
    }
    fs::create_dir_all(dir.join("content"))?;
    for name in ["site.toml", "templates", "static"] {
        let from = repo.root.join(name);
        if from.exists() {
            symlink(&from, &dir.join(name))?;
        }
    }
    for e in fs::read_dir(repo.root.join("content"))? {
        let e = e?;
        if e.path().is_file() {
            symlink(&e.path(), &dir.join("content").join(e.file_name()))?;
        }
    }
    // sitegen は同じ URL の記事が 2 つあると止まるので、先にあるほう (下書きどうしなら新しいほう) だけを出す
    let mut urls: HashSet<String> = PostKind::ALL
        .into_iter()
        .flat_map(|k| repo.list(k))
        .filter_map(|s| repo.load(&s.path).ok().map(|d| repo.site_path(&d, s.kind)))
        .collect();
    for kind in PostKind::ALL {
        let to = dir.join(kind.dir());
        fs::create_dir_all(&to)?;
        if let Ok(entries) = fs::read_dir(repo.dir(kind)) {
            for e in entries {
                let e = e?;
                symlink(&e.path(), &to.join(e.file_name()))?;
            }
        }
        for d in drafts.iter().filter(|d| d.kind == kind) {
            // 読めない下書きは飛ばす (1 件のためにプレビュー全体を止めない)
            let Ok(mut doc) = d.document() else { continue };
            if urls.insert(repo.site_path(&doc, kind)) {
                doc.clear_draft_info();
                fs::write(to.join(format!("vedit-draft-{}.md", d.id)), doc.serialize())?;
            }
        }
    }
    Ok(())
}
