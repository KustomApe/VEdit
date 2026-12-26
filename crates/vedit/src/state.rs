//! アプリの状態と操作 (開く・保存・新規作成・サイトの生成)。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dioxus::prelude::*;
use serde::{Deserialize, Serialize};
use vedit_core::post::now_string;
use vedit_core::shell::{self, Change, shell_quote};
use vedit_core::{PostDocument, PostKind, PostSummary, Repo};

// MARK: - 設定

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub repo_path: Option<PathBuf>,
    pub deploy_command: String,
    pub dry_run_command: String,
    pub push_on_publish: bool,
    pub preview_mode: PreviewMode,
    pub show_preview: bool,
    pub show_inspector: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            repo_path: None,
            deploy_command: "make deploy".into(),
            dry_run_command: "make deploy-dry".into(),
            push_on_publish: true,
            preview_mode: PreviewMode::Site,
            show_preview: true,
            show_inspector: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreviewMode {
    /// sitegen で生成した本物のページ (保存すると更新)
    Site,
    /// 打つたびに更新する簡易表示
    Quick,
}

pub fn support_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Application Support/com.kustomape.vedit")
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

#[derive(Debug, Clone, PartialEq)]
pub struct OpenPost {
    pub path: PathBuf,
    pub kind: PostKind,
    /// ディスクにある内容 (最後に読み込んだ・保存した内容)
    pub saved: PostDocument,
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
    pub kind: Signal<PostKind>,
    pub summaries: Signal<Vec<PostSummary>>,
    pub search: Signal<String>,
    pub open: Signal<Option<OpenPost>>,
    pub doc: Signal<Option<PostDocument>>,
    /// 本文の欄を作り直すための番号 (別の記事を開いた・外で書き換わったとき)
    pub editor_key: Signal<u64>,
    pub last_saved: Signal<Option<String>>,
    pub error: Signal<Option<String>>,
    pub terms: Signal<(Vec<String>, Vec<String>)>,
    pub modal: Signal<Modal>,
    pub build_state: Signal<BuildState>,
    pub build_generation: Signal<u64>,
    build_running: Signal<bool>,
    build_again: Signal<bool>,
    edit_generation: Signal<u64>,
    pub roots: Signal<SharedRoots>,
}

impl AppState {
    pub fn new(roots: SharedRoots) -> Self {
        let overrides = Overrides::from_args();
        let settings = Settings::load();
        let s = AppState {
            settings: Signal::new(settings),
            overrides: Signal::new(overrides),
            repo: Signal::new(None),
            kind: Signal::new(PostKind::Post),
            summaries: Signal::new(vec![]),
            search: Signal::new(String::new()),
            open: Signal::new(None),
            doc: Signal::new(None),
            editor_key: Signal::new(0),
            last_saved: Signal::new(None),
            error: Signal::new(None),
            terms: Signal::new((vec![], vec![])),
            modal: Signal::new(Modal::None),
            build_state: Signal::new(BuildState::Idle),
            build_generation: Signal::new(0),
            build_running: Signal::new(false),
            build_again: Signal::new(false),
            edit_generation: Signal::new(0),
            roots: Signal::new(roots),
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
        let candidates = [
            o.repo.clone(),
            o.files.first().and_then(|f| Repo::find_root(f)),
            self.settings.peek().repo_path.clone(),
            Some(PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("dev/eisukenakanishi.com")),
        ];
        if let Some(root) = candidates.into_iter().flatten().find(|p| Repo::is_blog_root(p)) {
            self.set_repo(&root, o.repo.is_none());
        }
        if let Some(f) = o.files.first() {
            self.open_file(f);
        }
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
        let list = match &*self.repo.peek() {
            Some(r) => r.list(*self.kind.peek()),
            None => vec![],
        };
        self.summaries.set(list);
    }

    pub fn set_kind(mut self, kind: PostKind) {
        if *self.kind.peek() != kind {
            self.kind.set(kind);
            self.reload_list();
        }
    }

    fn reload_terms(mut self) {
        let Some(repo) = self.repo.peek().clone() else { return };
        spawn(async move {
            let terms = tokio::task::spawn_blocking(move || repo.known_terms()).await.unwrap_or_default();
            self.terms.set(terms);
        });
    }

    /// アプリに戻ってきたとき、ほかで書き換えられたファイルを読み直す。
    pub fn refresh_from_disk(mut self) {
        self.reload_list();
        self.build_site();
        if self.is_dirty() {
            return;
        }
        let (Some(open), Some(repo)) = (self.open.peek().clone(), self.repo.peek().clone()) else { return };
        if !open.path.exists() {
            self.open.set(None);
            self.doc.set(None);
            return;
        }
        if let Ok(fresh) = repo.load(&open.path) {
            if fresh != open.saved {
                self.open.set(Some(OpenPost { saved: fresh.clone(), ..open }));
                self.doc.set(Some(fresh));
                *self.editor_key.write() += 1;
            }
        }
    }

    // MARK: 開く・保存

    pub fn select(mut self, path: &Path) {
        if self.open.peek().as_ref().is_some_and(|o| o.path == path) {
            return;
        }
        self.save_if_needed();
        let Some(repo) = self.repo.peek().clone() else { return };
        match repo.load(path) {
            Ok(doc) => {
                let kind = repo.kind_of(path);
                self.open.set(Some(OpenPost { path: path.to_path_buf(), kind, saved: doc.clone() }));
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
        self.set_kind(kind);
        self.select(path);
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

    pub fn save_if_needed(self) {
        let dirty = matches!((&*self.open.peek(), &*self.doc.peek()), (Some(o), Some(d)) if &o.saved != d);
        if dirty {
            self.save();
        }
    }

    pub fn save(mut self) {
        let (Some(repo), Some(open), Some(mut doc)) =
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
        if let Err(e) = repo.save(&doc, &open.path) {
            self.error.set(Some(format!("保存できませんでした: {e:#}")));
            return;
        }
        self.open.set(Some(OpenPost { saved: doc.clone(), ..open.clone() }));
        if self.doc.peek().as_ref() != Some(&doc) {
            self.doc.set(Some(doc.clone()));
        }
        self.last_saved.set(Some(chrono_now_hm()));
        if let Some(s) = self.summaries.write().iter_mut().find(|s| s.path == open.path) {
            s.title = doc.title.clone();
            s.status = doc.status();
            s.date = vedit_core::post::parse_date(&doc.date);
        }
        self.build_site();
    }

    pub fn create_post(mut self, kind: PostKind, title: &str, slug: &str) -> bool {
        let Some(repo) = self.repo.peek().clone() else { return false };
        self.save_if_needed();
        match repo.create(kind, title, slug) {
            Ok(path) => {
                if *self.kind.peek() != kind {
                    self.kind.set(kind);
                }
                self.reload_list();
                self.select(&path);
                self.build_site();
                true
            }
            Err(e) => {
                self.error.set(Some(format!("{e:#}")));
                false
            }
        }
    }

    /// 開いている記事をゴミ箱に移す。書きかけの変更は保存しない。
    pub fn delete_open(mut self) {
        let (Some(repo), Some(open)) = (self.repo.peek().clone(), self.open.peek().clone()) else { return };
        // 待っている自動保存を止める (消したファイルを書き戻さないように)
        *self.edit_generation.write() += 1;
        if let Err(e) = repo.trash(&open.path) {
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
        spawn(async move {
            loop {
                self.build_again.set(false);
                let Some(repo) = self.repo.peek().clone() else { break };
                if *self.build_generation.peek() == 0 {
                    self.build_state.set(BuildState::Building);
                }
                let out = Self::preview_out_dir();
                let _ = std::fs::create_dir_all(&out);
                let cmd = format!(
                    "cargo run -q --release -p sitegen -- build --drafts --out {}",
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

    pub fn run_steps(mut self, root: PathBuf, steps: Vec<shell::Step>) {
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
