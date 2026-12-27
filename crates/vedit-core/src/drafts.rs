//! ローカルの下書き。この Mac の 1 つのファイル (drafts.json) にまとめて置き、公開するまでブログのフォルダには入れない。
//!
//! 操作のたびにファイルを読み直してから書くので、ほかのウインドウで足した下書きを消さない。
//! 読めないファイルは上書きしない (壊れていても中身を失わないように)。

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::post::{PostDocument, Status, now_string};
use crate::repo::{PostKind, Repo, symlink, trash_file, write_atomic};

const VERSION: u32 = 1;

/// 下書き 1 件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalDraft {
    pub id: String,
    pub kind: PostKind,
    /// 作ったときの日時。公開日時をこのまま変えていなければ、公開するときに今の日時にする。
    pub created: String,
    /// 最後に保存した日時。
    pub modified: String,
    /// 記事ファイルと同じ形 (前付け + 本文)。
    pub text: String,
}

impl LocalDraft {
    pub fn document(&self) -> Result<PostDocument> {
        PostDocument::parse(&self.text)
    }
}

#[derive(Serialize, Deserialize)]
struct DraftFile {
    version: u32,
    drafts: Vec<LocalDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftStore {
    pub path: PathBuf,
}

impl DraftStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        DraftStore { path: path.into() }
    }

    /// 最後に保存したものから順に返す。ファイルが無ければ空。
    pub fn list(&self) -> Result<Vec<LocalDraft>> {
        let data = match fs::read(&self.path) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e).with_context(|| format!("{} を読めません", self.path.display())),
        };
        let mut file: DraftFile =
            serde_json::from_slice(&data).with_context(|| format!("下書きのファイル {} が読めません", self.path.display()))?;
        if file.version != VERSION {
            bail!("下書きのファイル {} は、この版の VEdit では読めません (version {})", self.path.display(), file.version);
        }
        file.drafts.sort_by(|a, b| b.modified.cmp(&a.modified));
        Ok(file.drafts)
    }

    pub fn get(&self, id: &str) -> Result<LocalDraft> {
        self.list()?.into_iter().find(|d| d.id == id).context("この下書きはもうありません")
    }

    fn write(&self, drafts: Vec<LocalDraft>) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        write_atomic(&self.path, &serde_json::to_vec_pretty(&DraftFile { version: VERSION, drafts })?)
    }

    /// 新しい下書きを作る。スラッグはブログの記事とも、ほかの下書きとも重ならないようにする。
    pub fn create(&self, repo: &Repo, kind: PostKind, title: &str, slug: &str) -> Result<LocalDraft> {
        let slug = slug.trim();
        repo.check_new(kind, slug)?;
        let mut drafts = self.list()?;
        if drafts.iter().any(|d| d.kind == kind && d.document().is_ok_and(|x| x.slug == slug)) {
            bail!("スラッグ「{slug}」の下書きはもうあります。");
        }
        let now = now_string();
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
        let draft = LocalDraft {
            id: format!("{nanos:x}"),
            kind,
            created: now.clone(),
            modified: now.clone(),
            text: PostDocument::new(title, &now, slug).serialize(),
        };
        drafts.push(draft.clone());
        self.write(drafts)?;
        Ok(draft)
    }

    pub fn save(&self, id: &str, doc: &PostDocument) -> Result<()> {
        let mut drafts = self.list()?;
        let d = drafts.iter_mut().find(|d| d.id == id).context("この下書きはもうありません")?;
        d.text = doc.serialize();
        d.modified = now_string();
        self.write(drafts)
    }

    fn remove(&self, id: &str) -> Result<()> {
        let mut drafts = self.list()?;
        drafts.retain(|d| d.id != id);
        self.write(drafts)
    }

    /// 下書きを消す。中身は .md のファイルにしてゴミ箱に入れるので、あとから取り出せる。
    pub fn trash(&self, id: &str) -> Result<()> {
        let d = self.get(id)?;
        let slug = d.document().map(|x| x.slug).unwrap_or_default();
        let name: String = slug.chars().map(|c| if c == '/' || c == ':' || c.is_control() { '-' } else { c }).take(60).collect();
        let file = self.path.with_file_name(format!("下書き-{name}-{id}.md"));
        fs::write(&file, &d.text).with_context(|| format!("{} に書けません", file.display()))?;
        if let Err(e) = trash_file(&file) {
            let _ = fs::remove_file(&file);
            return Err(e);
        }
        self.remove(id)
    }

    /// 公開できるか確かめて、書き出す記事と置き場所を返す。
    pub fn check_publish(&self, repo: &Repo, id: &str, status: Status) -> Result<(PostDocument, PathBuf)> {
        let d = self.get(id)?;
        let mut doc = d.document()?;
        if doc.title.trim().is_empty() {
            bail!("タイトルを入れてください。");
        }
        let path = repo.check_new(d.kind, &doc.slug)?;
        doc.set_status(status);
        if doc.date == d.created {
            doc.date = now_string();
        }
        Ok((doc, path))
    }

    /// 下書きをブログの記事ファイルにして、下書きの一覧から外す。
    /// 先に記事を書くので、途中で止まっても内容は失われない。
    pub fn publish(&self, repo: &Repo, id: &str, status: Status) -> Result<PathBuf> {
        let (doc, path) = self.check_publish(repo, id, status)?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        repo.save(&doc, &path)?;
        if let Err(e) = self.remove(id) {
            // 記事と下書きの両方に残さない
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        Ok(path)
    }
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
            fs::write(to.join(format!("vedit-draft-{}.md", d.id)), &d.text)?;
        }
    }
    Ok(())
}
