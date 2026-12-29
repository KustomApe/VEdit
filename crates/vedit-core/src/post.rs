//! 記事ファイル 1 つ分 (`+++` で囲んだ TOML の前付け + Markdown の本文)。
//!
//! 前付けは toml_edit で読み、編集した項目だけを書き換える。`[extra]` やコメント、
//! 書き方 (引用符の種類・空白) は元のまま残るので、開いて保存しただけでは差分が出ない。

use anyhow::{Context, Result, bail};
use chrono::{DateTime, FixedOffset, Local, NaiveDateTime, TimeZone};
use toml_edit::{Array, DocumentMut, Item, Table, value};

/// 公開範囲 (前付けの `visibility`)。書かなければ公開。sitegen の Visibility と同じ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Visibility {
    #[default]
    Public,
    /// ページは作るが、一覧・フィード・検索・サイトマップに載せない (noindex)。
    Unlisted,
    /// サイトに出さない (プレビューにだけ出る)。
    Private,
}

impl Visibility {
    fn key(self) -> Option<&'static str> {
        match self {
            Visibility::Public => None,
            Visibility::Unlisted => Some("unlisted"),
            Visibility::Private => Some("private"),
        }
    }
}

/// 画面で選ぶ記事の状態。下書き (`draft`) と公開範囲 (`visibility`) をまとめて 1 つにしたもの。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Public,
    Unlisted,
    Private,
    Draft,
}

impl Status {
    pub const ALL: [Status; 4] = [Status::Public, Status::Unlisted, Status::Private, Status::Draft];

    pub fn label(self) -> &'static str {
        match self {
            Status::Public => "公開",
            Status::Unlisted => "限定公開",
            Status::Private => "非公開",
            Status::Draft => "下書き",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Status::Public => "サイトに出ます。一覧・フィード・検索にも載ります。",
            Status::Unlisted => "URL を知っている人だけが読めます。一覧・フィード・検索・サイトマップには載らず、検索エンジンにも登録されません。",
            Status::Private => "サイトに出しません。公開をやめた記事を残しておくときに使います。",
            Status::Draft => "書きかけ。サイトに出しません。",
        }
    }

    /// サイトに出る (URL で読める) か。
    pub fn is_live(self) -> bool {
        matches!(self, Status::Public | Status::Unlisted)
    }
}

/// ローカルの下書きの予約投稿 (前付けの `[vedit]` の `publish_at`・`publish_status`・`publish_error`)。
/// 記事にするときに `[vedit]` ごと外すので、ブログの記事ファイルには残らない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    /// 公開する日時 (RFC 3339)
    pub at: String,
    /// 公開したときの状態 (公開か限定公開)
    pub status: Status,
    /// 予約の時刻に公開できなかった理由。あれば、予約し直すまで実行しない。
    pub error: Option<String>,
}

impl Schedule {
    pub fn new(at: &str, status: Status) -> Self {
        Schedule { at: at.into(), status, error: None }
    }

    /// 時刻を過ぎていて、実行してよいか。
    pub fn is_due(&self, now: DateTime<FixedOffset>) -> bool {
        self.error.is_none() && parse_date(&self.at).is_some_and(|at| at <= now)
    }
}

#[derive(Debug, Clone)]
pub struct PostDocument {
    pub title: String,
    pub date: String,
    pub updated: Option<String>,
    pub slug: String,
    pub draft: bool,
    pub visibility: Visibility,
    pub description: Option<String>,
    pub categories: Vec<String>,
    pub tags: Vec<String>,
    pub body: String,
    /// 予約投稿 (ローカルの下書きだけ)
    pub schedule: Option<Schedule>,
    /// 読み込んだときの前付け。書き出すときはこれに変更を当てる。
    front: DocumentMut,
}

/// 編集できる項目と本文が同じなら等しい (前付けの書き方の違いは見ない)。
impl PartialEq for PostDocument {
    fn eq(&self, o: &Self) -> bool {
        self.title == o.title
            && self.date == o.date
            && self.updated == o.updated
            && self.slug == o.slug
            && self.draft == o.draft
            && self.visibility == o.visibility
            && self.description == o.description
            && self.categories == o.categories
            && self.tags == o.tags
            && self.body == o.body
            && self.schedule == o.schedule
    }
}

impl PostDocument {
    /// 新しい記事 (下書き)。
    pub fn new(title: &str, date: &str, slug: &str) -> Self {
        PostDocument {
            title: title.into(),
            date: date.into(),
            updated: None,
            slug: slug.into(),
            draft: true,
            visibility: Visibility::Public,
            description: None,
            categories: vec![],
            tags: vec![],
            body: "\n".into(),
            schedule: None,
            front: DocumentMut::new(),
        }
    }

    pub fn parse(text: &str) -> Result<Self> {
        let text = text.replace("\r\n", "\n");
        let Some(rest) = text.strip_prefix("+++\n") else {
            bail!("先頭に +++ で囲んだ前付けがありません");
        };
        let (front, body) = if let Some(b) = rest.strip_prefix("+++\n") {
            ("", b)
        } else if let Some((f, b)) = rest.split_once("\n+++\n") {
            (f, b)
        } else if let Some(f) = rest.strip_suffix("\n+++") {
            (f, "")
        } else {
            bail!("前付けの終わりの +++ がありません");
        };
        let front: DocumentMut = front.parse().context("前付けの TOML が読めません")?;

        let string = |key: &str| -> Result<Option<String>> {
            match front.get(key) {
                None => Ok(None),
                Some(item) => match item.as_str() {
                    Some(s) => Ok(Some(s.to_string())),
                    None => bail!("{key} は文字列にしてください"),
                },
            }
        };
        let required = |key: &str| -> Result<String> {
            string(key)?.with_context(|| format!("前付けに {key} がありません"))
        };
        let draft = match front.get("draft") {
            None => false,
            Some(i) => i.as_bool().context("draft は true か false にしてください")?,
        };
        let visibility = match front.get("visibility").map(|i| i.as_str()) {
            None => Visibility::Public,
            Some(Some("public")) => Visibility::Public,
            Some(Some("unlisted")) => Visibility::Unlisted,
            Some(Some("private")) => Visibility::Private,
            Some(_) => bail!("visibility は \"public\"、\"unlisted\"、\"private\" のどれかにしてください"),
        };
        let terms = |key: &str| -> Result<Vec<String>> {
            let Some(item) = front.get("taxonomies").and_then(|t| t.get(key)) else {
                return Ok(vec![]);
            };
            let arr = item.as_array().with_context(|| format!("{key} は文字列の配列にしてください"))?;
            arr.iter()
                .map(|v| v.as_str().map(str::to_string).with_context(|| format!("{key} には文字列だけを書けます")))
                .collect()
        };

        let info = |key: &str| front.get("vedit").and_then(|t| t.get(key)).and_then(Item::as_str);
        let schedule = match info("publish_at") {
            None => None,
            Some(at) => {
                if parse_date(at).is_none() {
                    bail!("[vedit] の publish_at は日時 (例: 2026-12-30T09:00:00+09:00) にしてください");
                }
                let status = match info("publish_status") {
                    None | Some("public") => Status::Public,
                    Some("unlisted") => Status::Unlisted,
                    Some(_) => bail!("[vedit] の publish_status は \"public\" か \"unlisted\" にしてください"),
                };
                Some(Schedule { at: at.into(), status, error: info("publish_error").map(str::to_string) })
            }
        };

        Ok(PostDocument {
            title: required("title")?,
            date: required("date")?,
            updated: string("updated")?,
            slug: required("slug")?,
            draft,
            visibility,
            description: string("description")?,
            categories: terms("categories")?,
            tags: terms("tags")?,
            body: body.to_string(),
            schedule,
            front,
        })
    }

    pub fn status(&self) -> Status {
        if self.draft {
            return Status::Draft;
        }
        match self.visibility {
            Visibility::Public => Status::Public,
            Visibility::Unlisted => Status::Unlisted,
            Visibility::Private => Status::Private,
        }
    }

    pub fn set_status(&mut self, s: Status) {
        self.draft = s == Status::Draft;
        self.visibility = match s {
            Status::Unlisted => Visibility::Unlisted,
            Status::Private => Visibility::Private,
            Status::Public | Status::Draft => Visibility::Public,
        };
    }

    /// WordPress から移した記事なら、その時の URL。
    pub fn wp_permalink(&self) -> Option<&str> {
        self.front.get("extra")?.get("wp_permalink")?.as_str()
    }

    /// ローカルの下書きの情報 (前付けの `[vedit]`) の値。
    pub(crate) fn draft_info(&self, key: &str) -> Option<&str> {
        self.front.get("vedit")?.get(key)?.as_str()
    }

    pub(crate) fn set_draft_info(&mut self, key: &str, v: &str) {
        if self.front.get("vedit").is_none_or(|t| !t.is_table_like()) {
            self.front["vedit"] = Item::Table(Table::new());
        }
        self.front["vedit"][key] = value(v);
    }

    /// 記事にするときに `[vedit]` を外す。
    pub(crate) fn clear_draft_info(&mut self) {
        self.front.remove("vedit");
        self.schedule = None;
    }

    pub fn serialize(&self) -> String {
        let mut doc = self.front.clone();
        set_str(&mut doc, "title", Some(&self.title));
        set_str(&mut doc, "date", Some(&self.date));
        set_str(&mut doc, "updated", self.updated.as_deref().filter(|s| !s.is_empty()));
        set_str(&mut doc, "slug", Some(&self.slug));
        if doc.get("draft").and_then(Item::as_bool) != Some(self.draft) {
            doc["draft"] = value(self.draft);
        }
        // "public" と書いてあれば残す (書き方を保つ)。公開以外は必ず書く。
        let written = match doc.get("visibility").and_then(Item::as_str) {
            Some("public") | None => Visibility::Public,
            Some("unlisted") => Visibility::Unlisted,
            Some("private") => Visibility::Private,
            Some(_) => Visibility::Public,
        };
        if written != self.visibility {
            set_str(&mut doc, "visibility", self.visibility.key());
        }
        set_str(&mut doc, "description", self.description.as_deref().filter(|s| !s.trim().is_empty()));
        set_terms(&mut doc, "categories", &self.categories);
        set_terms(&mut doc, "tags", &self.tags);
        set_schedule(&mut doc, self.schedule.as_ref());

        let mut front = doc.to_string();
        // 新しく作った前付けは末尾に改行が付くので、区切りの +++ の前の改行と重ねない
        while front.ends_with('\n') {
            front.pop();
        }
        if front.is_empty() {
            format!("+++\n+++\n{}", self.body)
        } else {
            format!("+++\n{front}\n+++\n{}", self.body)
        }
    }
}

/// 値が変わったときだけ書き換える (書き方を保つため)。None なら消す。
fn set_str(doc: &mut DocumentMut, key: &str, new: Option<&str>) {
    let current = doc.get(key).and_then(Item::as_str);
    match new {
        Some(v) if current != Some(v) => doc[key] = value(v),
        None if doc.contains_key(key) => {
            doc.remove(key);
        }
        _ => {}
    }
}

fn set_schedule(doc: &mut DocumentMut, schedule: Option<&Schedule>) {
    let has_table = doc.get("vedit").is_some_and(Item::is_table_like);
    let Some(s) = schedule else {
        if has_table {
            let t = doc["vedit"].as_table_like_mut().unwrap();
            for key in ["publish_at", "publish_status", "publish_error"] {
                t.remove(key);
            }
        }
        return;
    };
    if !has_table {
        doc["vedit"] = Item::Table(Table::new());
    }
    let t = doc["vedit"].as_table_like_mut().unwrap();
    let mut put = |key: &str, v: Option<&str>| match v {
        Some(v) if t.get(key).and_then(Item::as_str) != Some(v) => {
            t.insert(key, value(v));
        }
        None => {
            t.remove(key);
        }
        _ => {}
    };
    put("publish_at", Some(&s.at));
    put("publish_status", Some(if s.status == Status::Unlisted { "unlisted" } else { "public" }));
    put("publish_error", s.error.as_deref());
}

fn set_terms(doc: &mut DocumentMut, key: &str, new: &[String]) {
    let current: Option<Vec<&str>> = doc
        .get("taxonomies")
        .and_then(|t| t.get(key))
        .and_then(Item::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect());
    match current {
        Some(c) if c == new => return,
        None if new.is_empty() => return, // 無かった項目に空の配列を書き足さない
        _ => {}
    }
    if !doc.contains_key("taxonomies") {
        doc["taxonomies"] = Item::Table(Table::new());
    }
    let mut arr = Array::new();
    for t in new {
        arr.push(t.as_str());
    }
    doc["taxonomies"][key] = value(arr);
}

/// sitegen が読める RFC 3339 の形 (例: 2026-12-26T18:00:00+09:00)。
pub fn now_string() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// 画面の日時の欄 (2026-12-30T09:00) を、この Mac の時間帯の RFC 3339 にする。
pub fn from_local_input(v: &str) -> Option<String> {
    let naive = NaiveDateTime::parse_from_str(v.get(..16)?, "%Y-%m-%dT%H:%M").ok()?;
    let local = Local.from_local_datetime(&naive).earliest()?;
    Some(local.format("%Y-%m-%dT%H:%M:%S%:z").to_string())
}

/// 予約の日時の欄の初めの値 (2026-12-30T09:00)。公開日時が先なら、それ。でなければ 2 時間後の正時。
pub fn suggest_schedule_input(date: &str) -> String {
    let now = Local::now();
    if let Some(d) = parse_date(date).filter(|d| *d > now) {
        return d.with_timezone(&Local).format("%Y-%m-%dT%H:%M").to_string();
    }
    let next = now + chrono::Duration::hours(2);
    next.format("%Y-%m-%dT%H:00").to_string()
}

/// 画面で見せる日時 (2026年12月30日 9:00)。
pub fn display_date_time(s: &str) -> String {
    parse_date(s).map_or_else(|| s.to_string(), |d| d.format("%Y年%-m月%-d日 %-H:%M").to_string())
}

pub fn parse_date(s: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(s.trim()).ok()
}

/// サイトでの日付の書き方 (2026年12月26日)。
pub fn display_date(s: &str) -> String {
    parse_date(s).map_or_else(|| s.to_string(), |d| d.format("%Y年%-m月%-d日").to_string())
}
