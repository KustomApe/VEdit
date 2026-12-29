//! アプリの状態と操作 (開く・保存・新規作成・サイトの生成)。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};
use vedit_core::post::now_string;
use vedit_core::shell::{self, Change, PullOutcome, shell_quote};
use vedit_core::post::{Schedule, Status, parse_date};
use vedit_core::schedule;

use crate::scheduled;
use vedit_core::{DraftStore, LocalDraft, PostDocument, PostKind, PostSummary, Repo, Saved, drafts};

// MARK: - 設定

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub repo_path: Option<PathBuf>,
    /// ローカルの下書きのフォルダ。None ならこの Mac の中 (default_drafts_dir)
    pub drafts_dir: Option<PathBuf>,
    pub deploy_command: String,
    pub dry_run_command: String,
    pub push_on_publish: bool,
    /// 起動時に GitHub から取り込む (git pull --ff-only)
    pub pull_on_start: bool,
    pub preview_mode: PreviewMode,
    pub show_preview: bool,
    /// プレビューを別のウインドウに出す
    pub preview_window: bool,
    /// 本文の欄とプレビューを並べたときの、本文の欄の幅の割合 (0〜1)
    pub editor_ratio: f64,
    pub show_inspector: bool,
    /// アプリを閉じていても予約投稿を実行する (launchd のエージェントを入れる)
    pub scheduled_in_background: bool,
}

impl Settings {
    pub const MIN_RATIO: f64 = 0.2;
    pub const MAX_RATIO: f64 = 0.8;

    pub fn clamp_ratio(r: f64) -> f64 {
        if r.is_finite() { r.clamp(Self::MIN_RATIO, Self::MAX_RATIO) } else { 0.5 }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            repo_path: None,
            drafts_dir: None,
            deploy_command: "make deploy".into(),
            dry_run_command: "make deploy-dry".into(),
            push_on_publish: true,
            pull_on_start: true,
            preview_mode: PreviewMode::Site,
            show_preview: true,
            preview_window: false,
            editor_ratio: 0.5,
            show_inspector: true,
            scheduled_in_background: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreviewMode {
    #[default]
    /// sitegen で生成した本物のページ (保存すると更新)
    Site,
    /// 打つたびに更新する簡易表示
    Quick,
}

pub fn support_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Application Support/com.kustomape.vedit")
}

pub fn default_drafts_dir() -> PathBuf {
    support_dir().join("drafts")
}

pub fn cache_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Caches/com.kustomape.vedit")
}

/// 起動時の引数による一時的な上書き (保存しない)。テストで別のフォルダを開くのに使う。
#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub repo: Option<PathBuf>,
    pub deploy_command: Option<String>,
    pub dry_run_command: Option<String>,
    /// ローカルの下書きのフォルダ
    pub drafts_dir: Option<PathBuf>,
    pub files: Vec<PathBuf>,
}

impl Overrides {
    pub fn from_args() -> Self {
        let mut o = Overrides::default();
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            match a.as_str() {
                "--repo" => o.repo = args.next().map(PathBuf::from),
                "--deploy-command" => o.deploy_command = args.next(),
                "--dry-run-command" => o.dry_run_command = args.next(),
                "--drafts-dir" => o.drafts_dir = args.next().map(PathBuf::from),
                s if s.ends_with(".md") => o.files.push(PathBuf::from(s)),
                _ => {}
            }
        }
        o
    }
}

impl Settings {
    fn file() -> PathBuf {
        support_dir().join("settings.json")
    }

    pub fn load() -> Settings {
        std::fs::read(Self::file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(support_dir());
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = vedit_core::repo::write_atomic(&Self::file(), &json);
        }
    }
}

// MARK: - プレビューの配信先 (URL スキームの処理から読む)

/// `vedit-site://` の処理が参照する場所。
#[derive(Debug, Default)]
pub struct ProtocolRoots {
    /// sitegen の出力先
    pub out_dir: Option<PathBuf>,
    /// ブログの static/ (生成前の画像を見るため)
    pub static_dir: Option<PathBuf>,
}

pub type SharedRoots = Arc<Mutex<ProtocolRoots>>;

// MARK: - 状態

/// 開いている記事の保存先。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// ブログのフォルダの記事ファイル
    File(PathBuf),
    /// ローカルの下書きの id (ファイル名から .md を除いたもの)
    Draft(String),
}

/// 左の一覧に出すもの。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListView {
    Files(PostKind),
    Drafts,
}

impl ListView {
    pub const ALL: [ListView; 3] = [ListView::Files(PostKind::Post), ListView::Files(PostKind::Page), ListView::Drafts];

    pub fn label(self) -> &'static str {
        match self {
            ListView::Files(k) => k.label(),
            ListView::Drafts => "ローカル下書き",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenPost {
    pub source: Source,
    pub kind: PostKind,
    /// ディスクにある内容 (最後に読み込んだ・保存した内容)
    pub saved: PostDocument,
}

impl OpenPost {
    pub fn is_draft(&self) -> bool {
        matches!(self.source, Source::Draft(_))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum BuildState {
    Idle,
    Building,
    Ready,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Modal {
    None,
    NewPost,
    Publish,
    Settings,
    Delete,
}

#[derive(Clone, Copy)]
pub struct AppState {
    pub settings: Signal<Settings>,
    pub overrides: Signal<Overrides>,
    pub repo: Signal<Option<Repo>>,
    pub view: Signal<ListView>,
    pub summaries: Signal<Vec<PostSummary>>,
    pub drafts: Signal<Vec<LocalDraft>>,
    pub search: Signal<String>,
    pub open: Signal<Option<OpenPost>>,
    pub doc: Signal<Option<PostDocument>>,
    /// 本文の欄を作り直すための番号 (別の記事を開いた・外で書き換わったとき)
    pub editor_key: Signal<u64>,
    pub last_saved: Signal<Option<String>>,
    /// 起動時の GitHub からの取り込みの様子 (ツールバーに出す)
    pub sync_note: Signal<Option<String>>,
    pub error: Signal<Option<String>>,
    pub terms: Signal<(Vec<String>, Vec<String>)>,
    pub modal: Signal<Modal>,
    /// 集中モード (本文の欄だけを出す)。次に起動したときには持ち越さない
    pub zen: Signal<bool>,
    /// 集中モードに入るときにフルスクリーンにしたか (出るときに戻すため)
    pub zen_fullscreen: Signal<bool>,
    pub build_state: Signal<BuildState>,
    pub build_generation: Signal<u64>,
    build_running: Signal<bool>,
    build_again: Signal<bool>,
    edit_generation: Signal<u64>,
    pub roots: Signal<SharedRoots>,
    scheduled_running: Signal<bool>,
    /// 最後に出した予約投稿のエラー (同じものを 1 分ごとに出さないため)
    last_schedule_error: Signal<Option<String>>,
}

impl AppState {
    pub fn new(roots: SharedRoots) -> Self {
        let overrides = Overrides::from_args();
        let settings = Settings::load();
        let s = AppState {
            settings: Signal::new(settings),
            overrides: Signal::new(overrides),
            repo: Signal::new(None),
            view: Signal::new(ListView::Files(PostKind::Post)),
            summaries: Signal::new(vec![]),
            drafts: Signal::new(vec![]),
            search: Signal::new(String::new()),
            open: Signal::new(None),
            doc: Signal::new(None),
            editor_key: Signal::new(0),
            last_saved: Signal::new(None),
            sync_note: Signal::new(None),
            error: Signal::new(None),
            terms: Signal::new((vec![], vec![])),
            modal: Signal::new(Modal::None),
            zen: Signal::new(false),
            zen_fullscreen: Signal::new(false),
            build_state: Signal::new(BuildState::Idle),
            build_generation: Signal::new(0),
            build_running: Signal::new(false),
            build_again: Signal::new(false),
            edit_generation: Signal::new(0),
            roots: Signal::new(roots),
            scheduled_running: Signal::new(false),
            last_schedule_error: Signal::new(None),
        };
        s.roots.peek().lock().unwrap().out_dir = Some(Self::preview_out_dir());
        s
    }

    pub fn preview_out_dir() -> PathBuf {
        cache_dir().join("site-preview")
    }

    /// 起動時: 引数・設定・いつもの場所の順にブログのフォルダを探す。
    pub fn start(self) {
        let o = self.overrides.peek().clone();
        if o.drafts_dir.is_none() {
            // 0.2.5 では 1 つの JSON ファイルにまとめていた
            if let Err(e) = self.draft_store().import_json(&support_dir().join("drafts.json")) {
                let mut err = self.error;
                err.set(Some(format!("前の版の下書きを取り込めませんでした: {e:#}")));
            }
        }
        let candidates = [
            o.repo.clone(),
            o.files.first().and_then(|f| Repo::find_root(f)),
            self.settings.peek().repo_path.clone(),
            Some(PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("dev/eisukenakanishi.com")),
        ];
        if let Some(root) = candidates.into_iter().flatten().find(|p| Repo::is_blog_root(p)) {
            self.set_repo(&root, o.repo.is_none());
            if self.settings.peek().pull_on_start {
                self.pull();
            }
        }
        if let Some(f) = o.files.first() {
            self.open_file(f);
        }
    }

    /// ローカルの下書きを置くフォルダ。
    pub fn draft_store(&self) -> DraftStore {
        if let Some(dir) = self.overrides.peek().drafts_dir.clone().or_else(|| self.settings.peek().drafts_dir.clone()) {
            return DraftStore::new(dir);
        }
        let dir = default_drafts_dir();
        let _ = std::fs::create_dir_all(&dir);
        DraftStore::new(dir)
    }

    pub fn choose_drafts_dir(self) {
        spawn(async move {
            let icloud = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Mobile Documents/com~apple~CloudDocs");
            let mut dialog = rfd::AsyncFileDialog::new().set_title("下書きを置くフォルダを選んでください").set_can_create_directories(true);
            if self.settings.peek().drafts_dir.is_none() && icloud.is_dir() {
                dialog = dialog.set_directory(&icloud);
            } else {
                dialog = dialog.set_directory(self.draft_store().dir);
            }
            if let Some(dir) = dialog.pick_folder().await {
                self.set_drafts_dir(Some(dir.path().to_path_buf()));
            }
        });
    }

    /// 下書きのフォルダを変える。None なら元の場所 (この Mac の中) に戻す。
    /// この Mac の中にあった下書きは新しいフォルダへ移す。共有のフォルダから替えるときは、
    /// ほかの端末から消えないように、下書きを元のフォルダに残す。
    pub fn set_drafts_dir(mut self, dir: Option<PathBuf>) {
        if !self.save_if_needed() {
            return;
        }
        let dir = dir.filter(|d| d.canonicalize().ok() != default_drafts_dir().canonicalize().ok());
        if let Some(d) = &dir {
            if Repo::is_blog_root(d) || Repo::find_root(d).is_some() {
                self.error.set(Some("ブログのフォルダの中には置けません。別のフォルダを選んでください。".into()));
                return;
            }
            if self.settings.peek().drafts_dir.is_none()
                && let Err(e) = self.draft_store().move_to(&DraftStore::new(d))
            {
                self.error.set(Some(format!("下書きを移せませんでした: {e:#}")));
                return;
            }
        }
        self.settings.write().drafts_dir = dir;
        self.settings.peek().save();
        // 開いている下書きは前のフォルダのものなので閉じる
        if self.open.peek().as_ref().is_some_and(|o| o.is_draft()) {
            self.open.set(None);
            self.doc.set(None);
        }
        self.reload_list();
        self.build_site();
    }

    pub fn deploy_command(&self) -> String {
        self.overrides.peek().deploy_command.clone().unwrap_or_else(|| self.settings.peek().deploy_command.clone())
    }

    pub fn dry_run_command(&self) -> String {
        self.overrides.peek().dry_run_command.clone().unwrap_or_else(|| self.settings.peek().dry_run_command.clone())
    }

    pub fn is_dirty(&self) -> bool {
        match (&*self.open.read(), &*self.doc.read()) {
            (Some(o), Some(d)) => &o.saved != d,
            _ => false,
        }
    }

    // MARK: リポジトリ

    pub fn set_repo(mut self, root: &Path, remember: bool) {
        if !Repo::is_blog_root(root) {
            self.error.set(Some(format!("{} にはブログ (site.toml と content/) がありません。", root.display())));
            return;
        }
        self.save_if_needed();
        let repo = Repo::new(root);
        if remember {
            self.settings.write().repo_path = Some(root.to_path_buf());
            self.settings.peek().save();
        }
        self.roots.peek().lock().unwrap().static_dir = Some(repo.static_dir());
        self.repo.set(Some(repo));
        self.open.set(None);
        self.doc.set(None);
        self.build_generation.set(0);
        self.build_state.set(BuildState::Idle);
        self.reload_list();
        self.reload_terms();
        self.build_site();
    }

    /// GitHub から取り込む (fast-forward のみ)。別の Mac で書いて push した記事を読み込むため。
    /// 取り込めたら一覧と開いている記事を読み直す。書きかけの記事とぶつかるときは git が止める。
    pub fn pull(mut self) {
        let Some(repo) = self.repo.peek().clone() else { return };
        self.sync_note.set(Some("GitHub から取り込んでいます…".into()));
        spawn(async move {
            // ネットワークが止まっていても待ち続けないように (時間切れで git も止まる)
            let r = tokio::time::timeout(Duration::from_secs(60), shell::pull(&repo.root)).await;
            // 取り込んでいる間に別のフォルダを開いていたら、何もしない
            if self.repo.peek().as_ref().map(|r| &r.root) != Some(&repo.root) {
                self.sync_note.set(None);
                return;
            }
            let fail = |e: String| format!("GitHub から取り込めませんでした。手元の記事はそのままです。\n{e}");
            match r {
                Ok(Ok(PullOutcome::Updated(n))) => {
                    self.sync_note.set(Some(format!("GitHub から {n} 件の更新を取り込みました")));
                    self.refresh_from_disk();
                    self.reload_terms();
                }
                Ok(Ok(PullOutcome::UpToDate)) => self.sync_note.set(Some("GitHub と同じ状態です".into())),
                Ok(Ok(PullOutcome::NoUpstream)) => self.sync_note.set(None),
                Ok(Ok(PullOutcome::Failed(out))) => {
                    self.sync_note.set(None);
                    self.error.set(Some(fail(out)));
                }
                Ok(Err(e)) => {
                    self.sync_note.set(None);
                    self.error.set(Some(fail(format!("{e:#}"))));
                }
                Err(_) => {
                    self.sync_note.set(None);
                    self.error.set(Some(fail("60 秒たっても終わらないので中止しました (ネットワークを確認してください)。".into())));
                }
            }
        });
    }

    pub fn choose_repo(self) {
        spawn(async move {
            let mut dialog = rfd::AsyncFileDialog::new().set_title("ブログのフォルダ (site.toml のあるフォルダ) を選んでください");
            if let Some(r) = self.repo.peek().as_ref() {
                dialog = dialog.set_directory(&r.root);
            }
            if let Some(dir) = dialog.pick_folder().await {
                self.set_repo(dir.path(), true);
            }
        });
    }

    pub fn reload_list(mut self) {
        let list = match (&*self.repo.peek(), *self.view.peek()) {
            (Some(r), ListView::Files(kind)) => r.list(kind),
            _ => vec![],
        };
        self.summaries.set(list);
        self.reload_drafts();
    }

    fn reload_drafts(mut self) {
        match self.draft_store().list() {
            Ok(d) => self.drafts.set(d),
            Err(e) => self.error.set(Some(format!("{e:#}"))),
        }
    }

    pub fn set_view(mut self, view: ListView) {
        if *self.view.peek() != view {
            self.view.set(view);
            self.reload_list();
        }
    }

    fn reload_terms(mut self) {
        let Some(repo) = self.repo.peek().clone() else { return };
        spawn_forever(async move {
            let terms = tokio::task::spawn_blocking(move || repo.known_terms()).await.unwrap_or_default();
            self.terms.set(terms);
        });
    }

    /// アプリに戻ってきたとき、ほかで書き換えられたファイルを読み直す。
    pub fn refresh_from_disk(mut self) {
        match self.draft_store().recover_conflicts() {
            Ok(0) => {}
            Ok(n) => self.error.set(Some(format!(
                "ほかの端末と同時に変更された下書きがありました。両方を残したので、一覧で見比べてください ({n} 件を追加)。"
            ))),
            Err(e) => self.error.set(Some(format!("{e:#}"))),
        }
        self.reload_list();
        self.build_site();
        if self.is_dirty() {
            return;
        }
        let (Some(open), Some(repo)) = (self.open.peek().clone(), self.repo.peek().clone()) else { return };
        // 読めないだけのときは開いたままにし、無くなっていたら閉じる
        let fresh = match &open.source {
            Source::File(path) if !path.exists() => None,
            Source::File(path) => Some(repo.load(path)),
            Source::Draft(id) => match self.draft_store().list() {
                Ok(list) => list.iter().find(|d| &d.id == id).map(LocalDraft::document),
                Err(_) => return,
            },
        };
        let Some(fresh) = fresh else {
            self.open.set(None);
            self.doc.set(None);
            return;
        };
        if let Ok(fresh) = fresh {
            // 画面に出ない項目 ([extra] など) だけの変更も読み直す (古い前付けで書き戻さないように)
            if fresh.serialize() != open.saved.serialize() {
                self.open.set(Some(OpenPost { saved: fresh.clone(), ..open }));
                self.doc.set(Some(fresh));
                *self.editor_key.write() += 1;
            }
        }
    }

    // MARK: 開く・保存

    pub fn select(mut self, source: &Source) {
        if self.open.peek().as_ref().is_some_and(|o| &o.source == source) {
            return;
        }
        if !self.save_if_needed() {
            return; // 保存できていない変更を捨てない (理由は save が出す)
        }
        let Some(repo) = self.repo.peek().clone() else { return };
        let loaded = match source {
            Source::File(path) => repo.load(path).map(|doc| (repo.kind_of(path), doc)),
            Source::Draft(id) => self.draft_store().get(id).and_then(|d| Ok((d.kind, d.document()?))),
        };
        match loaded {
            Ok((kind, doc)) => {
                self.open.set(Some(OpenPost { source: source.clone(), kind, saved: doc.clone() }));
                self.doc.set(Some(doc));
                *self.editor_key.write() += 1;
            }
            Err(e) => self.error.set(Some(format!("{e:#}"))),
        }
    }

    /// Finder などから渡された記事ファイルを開く。
    pub fn open_file(self, path: &Path) {
        let Some(root) = Repo::find_root(path) else {
            let mut err = self.error;
            err.set(Some(format!("{} はブログのフォルダの中にありません。", path.display())));
            return;
        };
        if self.repo.peek().as_ref().map(|r| &r.root) != Some(&root) {
            self.set_repo(&root, true);
        }
        let kind = Repo::new(&root).kind_of(path);
        self.set_view(ListView::Files(kind));
        self.select(&Source::File(path.to_path_buf()));
    }

    /// 編集されたら少し待ってから保存する。
    pub fn schedule_autosave(mut self) {
        let generation = {
            let mut g = self.edit_generation.write();
            *g += 1;
            *g
        };
        spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            if *self.edit_generation.peek() == generation {
                self.save();
            }
        });
    }

    /// 保存していない変更が残らなければ true。
    pub fn save_if_needed(self) -> bool {
        let dirty = || matches!((&*self.open.peek(), &*self.doc.peek()), (Some(o), Some(d)) if &o.saved != d);
        if dirty() {
            self.save();
        }
        !dirty()
    }

    pub fn save(mut self) {
        let (Some(repo), Some(mut open), Some(mut doc)) =
            (self.repo.peek().clone(), self.open.peek().clone(), self.doc.peek().clone())
        else {
            return;
        };
        if open.saved == doc {
            return;
        }
        // 公開済みの記事の中身を変えたら、更新日時を付ける
        if doc.status().is_live() && open.saved.status().is_live() && (doc.body != open.saved.body || doc.title != open.saved.title) {
            doc.updated = Some(now_string());
        }
        let result = match &open.source {
            Source::File(path) => repo.save(&doc, path).map(|()| Saved::Done),
            Source::Draft(id) => self.draft_store().save(id, &open.saved, &doc),
        };
        // ほかの端末で変わっていたら、こちらの変更を書いた新しい下書きに切り替える
        let (id, why) = match result {
            Ok(Saved::Done) => (None, ""),
            Ok(Saved::Changed(id)) => (Some(id), "この下書きは、ほかの端末かアプリでも変更されていました。両方を残しています"),
            Ok(Saved::Gone(id)) => (Some(id), "この下書きは、ほかで公開されたか削除されていました"),
            Err(e) => {
                self.error.set(Some(format!("保存できませんでした: {e:#}")));
                return;
            }
        };
        if let Some(id) = id {
            self.error.set(Some(format!("{why}。ここでの変更は「{id}.md」に保存しました。")));
            open.source = Source::Draft(id);
        }
        self.open.set(Some(OpenPost { saved: doc.clone(), ..open.clone() }));
        if self.doc.peek().as_ref() != Some(&doc) {
            self.doc.set(Some(doc.clone()));
        }
        self.last_saved.set(Some(chrono_now_hm()));
        match &open.source {
            Source::File(path) => {
                if let Some(s) = self.summaries.write().iter_mut().find(|s| &s.path == path) {
                    s.title = doc.title.clone();
                    s.status = doc.status();
                    s.date = vedit_core::post::parse_date(&doc.date);
                }
            }
            Source::Draft(_) => self.reload_drafts(),
        }
        self.build_site();
    }

    /// 新しい記事をローカルの下書きとして作って開く。
    pub fn create_post(mut self, kind: PostKind, title: &str, slug: &str) -> bool {
        let Some(repo) = self.repo.peek().clone() else { return false };
        if !self.save_if_needed() {
            return false;
        }
        match self.draft_store().create(&repo, kind, title, slug) {
            Ok(draft) => {
                self.view.set(ListView::Drafts);
                self.reload_list();
                self.select(&Source::Draft(draft.id));
                self.build_site();
                true
            }
            Err(e) => {
                self.error.set(Some(format!("{e:#}")));
                false
            }
        }
    }

    /// 開いている下書きをこのまま公開できるか確かめる。できなければ理由を出す。
    pub fn can_publish_draft(mut self, status: Status) -> bool {
        let before = self.open.peek().as_ref().map(|o| o.source.clone());
        // ほかでも変わっていて両方を残したときは、見比べてもらうために止める (理由は save が出す)
        if !self.save_if_needed() || self.open.peek().as_ref().map(|o| o.source.clone()) != before {
            return false;
        }
        let (Some(repo), Some(open)) = (self.repo.peek().clone(), self.open.peek().clone()) else { return false };
        let Source::Draft(id) = &open.source else { return false };
        match self.draft_store().check_publish(&repo, id, &open.saved, status) {
            Ok(_) => true,
            Err(e) => {
                self.error.set(Some(format!("この下書きは公開できません: {e:#}")));
                self.refresh_from_disk();
                false
            }
        }
    }

    /// 開いている下書きをブログの記事ファイルにして、そのファイルを開き直す。
    /// 戻り値はブログのフォルダからのパス (コミットの対象)。
    pub fn publish_open_draft(mut self, status: Status) -> Option<String> {
        if !self.can_publish_draft(status) {
            return None;
        }
        let (repo, open) = (self.repo.peek().clone()?, self.open.peek().clone()?);
        let Source::Draft(id) = &open.source else { return None };
        match self.draft_store().publish(&repo, id, &open.saved, status) {
            Ok(path) => {
                self.view.set(ListView::Files(open.kind));
                self.reload_list();
                self.select(&Source::File(path.clone()));
                self.reload_terms();
                self.build_site();
                Some(path.strip_prefix(&repo.root).unwrap_or(&path).to_string_lossy().into_owned())
            }
            Err(e) => {
                self.error.set(Some(format!("下書きを記事にできませんでした: {e:#}")));
                None
            }
        }
    }

    // MARK: 予約投稿

    /// 開いている下書きを、`at` (RFC 3339) に `status` で公開するよう予約する。公開日時も `at` にする。
    pub fn schedule_open_draft(mut self, at: &str, status: Status) -> bool {
        let now = parse_date(&now_string());
        if parse_date(at).is_none_or(|t| Some(t) <= now) {
            self.error.set(Some("予約の日時は、いまより後にしてください。".into()));
            return false;
        }
        // 公開できる下書きか (タイトル・スラッグの重なり) を、いま確かめておく
        if !self.can_publish_draft(status) {
            return false;
        }
        let Some(mut doc) = self.doc.peek().clone() else { return false };
        doc.date = at.to_string();
        doc.schedule = Some(Schedule::new(at, status));
        self.doc.set(Some(doc));
        self.save();
        if self.is_dirty() {
            return false;
        }
        self.sync_agent();
        true
    }

    /// 開いている下書きの予約を取り消す (公開日時はそのまま)。
    pub fn cancel_schedule(mut self) {
        let Some(mut doc) = self.doc.peek().clone() else { return };
        doc.schedule = None;
        self.doc.set(Some(doc));
        self.save();
    }

    /// 設定に合わせて、アプリを閉じていても予約投稿をするエージェントを入れる・外す。
    /// 入れるのは、予約した下書きがあるときだけ。
    pub fn sync_agent(mut self) {
        if !self.settings.peek().scheduled_in_background {
            scheduled::remove_agent();
            return;
        }
        if !scheduled::agent_allowed(&self.overrides.peek()) {
            return;
        }
        let any = self.drafts.peek().iter().any(|d| d.document().is_ok_and(|x| x.schedule.is_some_and(|s| s.error.is_none())));
        if any && let Err(e) = scheduled::install_agent() {
            self.error.set(Some(format!("{e:#}")));
        }
    }

    /// 予約の時刻を過ぎた下書きを公開する (開いている間、1 分ごとに呼ぶ)。
    pub fn run_scheduled(mut self) {
        if *self.scheduled_running.peek() || *self.modal.peek() == Modal::Publish {
            return;
        }
        let Some(repo) = self.repo.peek().clone() else { return };
        let store = self.draft_store();
        if !store.dir.is_dir() || !schedule::has_due(&store).unwrap_or(false) {
            return;
        }
        // 書きかけを先に保存して、保存した内容で公開する
        if self.open.peek().as_ref().is_some_and(|o| o.is_draft()) && !self.save_if_needed() {
            return;
        }
        let opts = schedule::Options {
            push: self.settings.peek().push_on_publish,
            deploy: Some(self.deploy_command()),
            lock: scheduled::lock_path(),
        };
        self.scheduled_running.set(true);
        self.sync_note.set(Some("予約投稿を公開しています…".into()));
        spawn_forever(async move {
            let result = schedule::run_due(&repo, &store, &opts, |l| scheduled::log(&l)).await;
            self.scheduled_running.set(false);
            self.sync_note.set(None);
            match result {
                Ok(report) => {
                    if let Some((title, body)) = scheduled::summary(&report) {
                        scheduled::notify(&title, &body);
                        if report.step_error.is_some() || !report.failed.is_empty() {
                            self.error.set(Some(format!("{title}。{}", body.replace('\n', " "))));
                        } else {
                            // ツールバーは「保存しました」を先に出すので、公開したことが見えるように消す
                            self.last_saved.set(None);
                            self.sync_note.set(Some(body.replace('\n', " ")));
                        }
                    }
                    self.last_schedule_error.set(None);
                    if !report.is_empty() {
                        self.refresh_from_disk();
                        self.reload_terms();
                    }
                }
                Err(e) => {
                    let why = format!("予約投稿を待っています: {e:#}");
                    scheduled::log(&why);
                    if self.last_schedule_error.peek().as_deref() != Some(why.as_str()) {
                        self.error.set(Some(why.clone()));
                        self.last_schedule_error.set(Some(why));
                    }
                }
            }
        });
    }

    /// 開いている記事をゴミ箱に移す。書きかけの変更は保存しない。
    pub fn delete_open(mut self) {
        let (Some(repo), Some(open)) = (self.repo.peek().clone(), self.open.peek().clone()) else { return };
        // 待っている自動保存を止める (消したファイルを書き戻さないように)
        *self.edit_generation.write() += 1;
        let result = match &open.source {
            Source::File(path) => repo.trash(path),
            Source::Draft(id) => self.draft_store().trash(id),
        };
        if let Err(e) = result {
            self.error.set(Some(format!("{e:#}")));
            return;
        }
        self.open.set(None);
        self.doc.set(None);
        self.reload_list();
        self.reload_terms();
        self.build_site();
    }

    pub fn live_url(&self) -> Option<String> {
        let repo = self.repo.read().clone()?;
        let open = self.open.read().clone()?;
        let doc = self.doc.read().clone()?;
        if !doc.status().is_live() {
            return None;
        }
        let path = repo.site_path(&doc, open.kind);
        let encoded = percent_encoding::utf8_percent_encode(&path, PATH_SET).to_string();
        Some(format!("{}{encoded}", repo.base_url()))
    }

    // MARK: 画像

    /// 画像をブログの static/ に取り込んで、本文に書く Markdown を返す。
    pub fn import_image(mut self, name: &str, data: &[u8]) -> Option<String> {
        let repo = self.repo.peek().clone()?;
        match repo.import_image(data, name) {
            Ok(path) => {
                let alt = Path::new(name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let alt = if alt.starts_with("image-") || alt == "image" { String::new() } else { alt };
                Some(format!("![{alt}]({path})"))
            }
            Err(e) => {
                self.error.set(Some(format!("{name} を取り込めません: {e:#}")));
                None
            }
        }
    }

    // MARK: サイトの生成 (プレビュー用)

    pub fn build_site(mut self) {
        if *self.build_running.peek() {
            self.build_again.set(true);
            return;
        }
        self.build_running.set(true);
        // シートの中から呼ばれても、シートを閉じたときに止まらないようにする
        // (止まると build_running が立ったままになり、以後プレビューが更新されない)
        spawn_forever(async move {
            loop {
                self.build_again.set(false);
                let Some(repo) = self.repo.peek().clone() else { break };
                if *self.build_generation.peek() == 0 {
                    self.build_state.set(BuildState::Building);
                }
                let out = Self::preview_out_dir();
                let _ = std::fs::create_dir_all(&out);
                // ローカルの下書きがあれば、ブログに重ねたフォルダから生成する
                let local = self.drafts.peek().clone();
                let mut root = repo.root.clone();
                if !local.is_empty() {
                    root = cache_dir().join("site-root");
                    if let Err(e) = drafts::overlay(&repo, &local, &root) {
                        self.build_state.set(BuildState::Failed(format!("{e:#}")));
                        break;
                    }
                }
                let cmd = format!(
                    "cargo run -q --release -p sitegen -- --root {} build --drafts --out {}",
                    shell_quote(&root.to_string_lossy()),
                    shell_quote(&out.to_string_lossy())
                );
                match shell::run(&cmd, &repo.root, |_| {}).await {
                    Ok(r) if r.ok() => {
                        *self.build_generation.write() += 1;
                        self.build_state.set(BuildState::Ready);
                    }
                    Ok(r) => self.build_state.set(BuildState::Failed(r.output.trim().to_string())),
                    Err(e) => self.build_state.set(BuildState::Failed(format!("{e:#}"))),
                }
                if !*self.build_again.peek() {
                    break;
                }
            }
            self.build_running.set(false);
        });
    }
}

const PATH_SET: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

pub fn encode_path(path: &str) -> String {
    percent_encoding::utf8_percent_encode(path, PATH_SET).to_string()
}

/// いまの時刻 (時:分)。vedit-core の now_string は 2026-12-26T18:00:00+09:00 の形。
fn chrono_now_hm() -> String {
    let s = now_string();
    s.get(11..16).unwrap_or("").to_string()
}

// MARK: - 公開

#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    Idle,
    Running(String),
    Succeeded,
    Failed(String),
}

#[derive(Clone, Copy)]
pub struct Publisher {
    pub changes: Signal<Vec<Change>>,
    pub selected: Signal<HashSet<String>>,
    pub message: Signal<String>,
    pub commit: Signal<bool>,
    pub push: Signal<bool>,
    pub deploy: Signal<bool>,
    pub branch: Signal<String>,
    pub log: Signal<Vec<String>>,
    pub phase: Signal<Phase>,
    pub task: Signal<Option<dioxus::core::Task>>,
}

impl Publisher {
    pub fn is_running(&self) -> bool {
        matches!(*self.phase.read(), Phase::Running(_))
    }

    pub async fn refresh(mut self, root: PathBuf) {
        let status = shell::run(shell::STATUS_COMMAND, &root, |_| {}).await;
        let changes = status.map(|s| shell::parse_status(&s.output)).unwrap_or_default();
        self.selected.set(changes.iter().map(|c| c.path.clone()).collect());
        self.changes.set(changes);
        if let Ok(b) = shell::run("git rev-parse --abbrev-ref HEAD", &root, |_| {}).await {
            self.branch.set(b.output.trim().to_string());
        }
    }

    /// 手順を順に実行する。`done` は成否にかかわらず、終わったあとに呼ぶ。
    pub fn run_steps(mut self, root: PathBuf, steps: Vec<shell::Step>, done: impl FnOnce() + 'static) {
        self.log.set(vec![]);
        let task = spawn(async move {
            let mut failed = None;
            for step in steps {
                self.phase.set(Phase::Running(step.title.clone()));
                self.log.write().push(format!("$ {}", step.command));
                let mut log = self.log;
                match shell::run(&step.command, &root, move |l| log.write().push(l)).await {
                    Ok(r) if r.ok() => {}
                    Ok(r) => {
                        failed = Some(format!("「{}」で失敗しました (終了コード {})", step.title, r.status));
                        break;
                    }
                    Err(e) => {
                        failed = Some(format!("{e:#}"));
                        break;
                    }
                }
            }
            match failed {
                None => {
                    self.log.write().push("✓ 完了しました".into());
                    self.phase.set(Phase::Succeeded);
                }
                Some(m) => {
                    self.log.write().push(format!("✗ {m}"));
                    self.phase.set(Phase::Failed(m));
                }
            }
            self.task.set(None);
            done();
            self.refresh(root).await;
        });
        self.task.set(Some(task));
    }

    pub fn cancel(mut self) {
        if let Some(t) = self.task.take() {
            t.cancel(); // 実行中のコマンドも止まる (kill_on_drop)
            self.log.write().push("✗ 中止しました".into());
            self.phase.set(Phase::Failed("中止しました".into()));
        }
    }
}
