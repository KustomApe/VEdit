//! eisukenakanishi.com のリポジトリ (site.toml と content/ のあるフォルダ) の操作。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Datelike, Local};
use serde::{Deserialize, Serialize};
use toml_edit::DocumentMut;

use crate::post::{PostDocument, Status, parse_date};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PostKind {
    Post,
    Page,
}

impl PostKind {
    pub const ALL: [PostKind; 2] = [PostKind::Post, PostKind::Page];

    pub fn label(self) -> &'static str {
        match self {
            PostKind::Post => "投稿",
            PostKind::Page => "固定ページ",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            PostKind::Post => "post",
            PostKind::Page => "page",
        }
    }

    pub(crate) fn dir(self) -> &'static str {
        match self {
            PostKind::Post => "content/posts",
            PostKind::Page => "content/pages",
        }
    }
}

/// 一覧に出す記事の要約。
#[derive(Debug, Clone, PartialEq)]
pub struct PostSummary {
    pub path: PathBuf,
    pub kind: PostKind,
    pub title: String,
    pub date: Option<DateTime<chrono::FixedOffset>>,
    pub status: Status,
    /// 読めなかったときの理由。
    pub error: Option<String>,
}

impl PostSummary {
    pub fn file_name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub root: PathBuf,
}

impl Repo {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Repo { root: root.into() }
    }

    pub fn is_blog_root(dir: &Path) -> bool {
        dir.join("site.toml").is_file() && dir.join("content").is_dir()
    }

    /// `file` を含むブログのフォルダを上にたどって探す。
    pub fn find_root(file: &Path) -> Option<PathBuf> {
        file.ancestors().skip(1).find(|d| Self::is_blog_root(d)).map(Path::to_path_buf)
    }

    pub fn static_dir(&self) -> PathBuf {
        self.root.join("static")
    }

    pub fn dir(&self, kind: PostKind) -> PathBuf {
        self.root.join(kind.dir())
    }

    pub fn kind_of(&self, path: &Path) -> PostKind {
        if path.parent() == Some(&self.dir(PostKind::Page)) { PostKind::Page } else { PostKind::Post }
    }

    /// サイトの本番 URL (site.toml の base_url)。
    pub fn base_url(&self) -> String {
        fs::read_to_string(self.root.join("site.toml"))
            .ok()
            .and_then(|t| t.parse::<DocumentMut>().ok())
            .and_then(|d| d.get("base_url").and_then(|v| v.as_str()).map(str::to_string))
            .unwrap_or_default()
    }

    pub fn list(&self, kind: PostKind) -> Vec<PostSummary> {
        let Ok(entries) = fs::read_dir(self.dir(kind)) else { return vec![] };
        let mut out: Vec<PostSummary> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "md"))
            .map(|path| match self.load(&path) {
                Ok(doc) => PostSummary {
                    kind,
                    title: doc.title.clone(),
                    date: parse_date(&doc.date),
                    status: doc.status(),
                    error: None,
                    path,
                },
                Err(e) => PostSummary {
                    kind,
                    title: path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                    date: None,
                    status: Status::Public,
                    error: Some(format!("{e:#}")),
                    path,
                },
            })
            .collect();
        out.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.path.cmp(&b.path)));
        out
    }

    pub fn load(&self, path: &Path) -> Result<PostDocument> {
        let text = fs::read_to_string(path).with_context(|| format!("{} を読めません", path.display()))?;
        PostDocument::parse(&text)
    }

    /// 記事のファイルをゴミ箱に移す (Finder の「戻す」で戻せる)。content/ の中のファイルだけを受け付ける。
    pub fn trash(&self, path: &Path) -> Result<()> {
        let content = self.root.join("content").canonicalize()?;
        let target = path.canonicalize().with_context(|| format!("{} がありません", path.display()))?;
        if !target.starts_with(&content) || target.extension().is_none_or(|e| e != "md") {
            bail!("{} は記事のファイルではありません", path.display());
        }
        trash_file(&target)
    }

    /// 書きかけで止まっても壊れないよう、別のファイルに書いてから置き換える。
    pub fn save(&self, doc: &PostDocument, path: &Path) -> Result<()> {
        write_atomic(path, doc.serialize().as_bytes())
    }

    /// 新しい記事のファイルを置けるか確かめて、その場所を返す。ファイル名はスラッグ。
    pub fn check_new(&self, kind: PostKind, slug: &str) -> Result<PathBuf> {
        if !slug_is_valid(slug) {
            bail!("スラッグには /、空白、先頭の . を使えません。");
        }
        let path = self.dir(kind).join(format!("{slug}.md"));
        if path.exists() {
            bail!("「{slug}.md」はもうあります。別のスラッグにしてください。");
        }
        if kind == PostKind::Post && self.list(kind).iter().any(|s| self.load(&s.path).is_ok_and(|d| d.slug == slug)) {
            bail!("スラッグ「{slug}」の記事はもうあります。");
        }
        Ok(path)
    }

    /// 記事のサイト内パス (sitegen と同じ決め方)。
    pub fn site_path(&self, doc: &PostDocument, kind: PostKind) -> String {
        if let Some(p) = doc.wp_permalink().map(permalink_path).filter(|p| p != "/") {
            return p;
        }
        match (kind, parse_date(&doc.date)) {
            (PostKind::Post, Some(d)) => format!("/{}/{}/", d.format("%Y/%m/%d"), doc.slug),
            _ => format!("/{}/", doc.slug),
        }
    }

    /// カテゴリ・タグの候補 (taxonomies.toml と全記事から)。
    pub fn known_terms(&self) -> (Vec<String>, Vec<String>) {
        let mut cats = BTreeSet::new();
        let mut tags = BTreeSet::new();
        if let Some(doc) = fs::read_to_string(self.root.join("content/taxonomies.toml"))
            .ok()
            .and_then(|t| t.parse::<DocumentMut>().ok())
        {
            for (key, set) in [("categories", &mut cats), ("tags", &mut tags)] {
                if let Some(t) = doc.get(key).and_then(|t| t.as_table_like()) {
                    set.extend(t.iter().map(|(k, _)| k.to_string()));
                }
            }
        }
        for kind in PostKind::ALL {
            for s in self.list(kind) {
                if let Ok(d) = self.load(&s.path) {
                    cats.extend(d.categories);
                    tags.extend(d.tags);
                }
            }
        }
        (cats.into_iter().collect(), tags.into_iter().collect())
    }

    /// 画像を static/images/年/月/ に置き、記事に書くパス (/images/...) を返す。
    pub fn import_image(&self, data: &[u8], file_name: &str) -> Result<String> {
        let now = Local::now();
        let sub = format!("images/{:04}/{:02}", now.year(), now.month());
        let dir = self.static_dir().join(&sub);
        fs::create_dir_all(&dir)?;

        let name = safe_file_name(file_name);
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), format!(".{e}")),
            None => (name.clone(), String::new()),
        };
        let mut candidate = name.clone();
        let mut n = 2;
        while dir.join(&candidate).exists() {
            if fs::read(dir.join(&candidate)).is_ok_and(|d| d == data) {
                return Ok(format!("/{sub}/{candidate}")); // 同じ画像はもう入っている
            }
            candidate = format!("{stem}-{n}{ext}");
            n += 1;
        }
        write_atomic(&dir.join(&candidate), data)?;
        Ok(format!("/{sub}/{candidate}"))
    }
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let name = path.file_name().context("ファイル名がありません")?.to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.vedit-tmp"));
    fs::write(&tmp, data).with_context(|| format!("{} に書けません", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("{} に書けません", path.display()))?;
    Ok(())
}

/// `from` を `to` から参照できるようにする。
pub(crate) fn symlink(from: &Path, to: &Path) -> Result<()> {
    std::os::unix::fs::symlink(from, to).with_context(|| format!("{} を作れません", to.display()))
}

/// `https://example.com/2023/10/30/%e3%83%86/` → `/2023/10/30/テ/` (sitegen と同じ)
pub fn permalink_path(link: &str) -> String {
    let after_scheme = link.split_once("://").map_or(link, |(_, r)| r);
    let path = after_scheme.find('/').map_or("/", |i| &after_scheme[i..]);
    let path = path.split(['?', '#']).next().unwrap_or("/");
    let mut p = percent_encoding::percent_decode_str(path).decode_utf8_lossy().into_owned();
    if !p.ends_with('/') {
        p.push('/');
    }
    p
}

/// ファイル名と URL に使えるか。日本語は使える (既存の記事にもある)。
pub fn slug_is_valid(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('.') && !s.chars().any(|c| "/\\?#%".contains(c) || c.is_whitespace())
}

/// タイトルから作るスラッグの候補。英数字だけの部分を - でつなぐ。何も残らなければ日時。
pub fn suggest_slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.len() >= 3 { out } else { format!("post-{}", Local::now().format("%Y%m%d-%H%M")) }
}

/// URL にそのまま使えるファイル名にする (英小文字・数字・-・_ 以外は -)。
pub fn safe_file_name(name: &str) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, e.to_ascii_lowercase()),
        _ => (name, String::new()),
    };
    let mut out = String::new();
    for c in stem.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let mut out = out.trim_matches('-').to_string();
    if out.is_empty() {
        out = "image".into();
    }
    let ext = if ext == "jpeg" { "jpg".to_string() } else { ext };
    if ext.is_empty() { out } else { format!("{out}.{ext}") }
}

#[cfg(target_os = "macos")]
pub(crate) fn trash_file(path: &Path) -> Result<()> {
    use trash::TrashContext;
    use trash::macos::{DeleteMethod, TrashContextExtMacos};
    let mut ctx = TrashContext::default();
    // Finder 経由だと自動操作の許可を求められるので、NSFileManager で移す
    ctx.set_delete_method(DeleteMethod::NsFileManager);
    ctx.delete(path).with_context(|| format!("{} をゴミ箱に移せません", path.display()))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn trash_file(path: &Path) -> Result<()> {
    trash::delete(path).with_context(|| format!("{} をゴミ箱に移せません", path.display()))
}
