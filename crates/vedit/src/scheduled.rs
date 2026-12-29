//! 予約投稿をアプリの外から動かす部分: launchd のエージェント、`--publish-due` での実行、通知。
//!
//! エージェントは 1 分ごとに `VEdit --publish-due` を起動する。予約の時刻を過ぎた下書きが無ければ、
//! Git にも触らずにすぐ終わる。アプリを開いている間はアプリの中でも同じことをするが、
//! ロックファイルで片方だけが実行する (vedit_core::schedule)。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use vedit_core::schedule::{self, Report};
use vedit_core::{DraftStore, Repo};

use crate::state::{Overrides, Settings, default_drafts_dir, support_dir};

pub const AGENT_LABEL: &str = "com.kustomape.vedit.scheduled";
/// エージェントがアプリを起動する間隔 (秒)
const INTERVAL: u32 = 60;

pub fn lock_path() -> PathBuf {
    support_dir().join("scheduled.lock")
}

fn log_path() -> PathBuf {
    support_dir().join("scheduled.log")
}

fn agent_path() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(format!("Library/LaunchAgents/{AGENT_LABEL}.plist"))
}

/// 予約投稿のログに 1 行書く (大きくなったら古いものを捨てる)。
pub fn log(line: &str) {
    let path = log_path();
    let _ = std::fs::create_dir_all(support_dir());
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1_000_000) {
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{} {line}", vedit_core::post::now_string());
    }
}

/// macOS の通知を出す。
pub fn notify(title: &str, body: &str) {
    let _ = Command::new("/usr/bin/osascript")
        .args(["-e", "on run argv", "-e", "display notification (item 2 of argv) with title (item 1 of argv)", "-e", "end run"])
        .args([title, body])
        .spawn();
}

/// 結果を通知の題と本文にする。何もしなかったら None。
pub fn summary(report: &Report) -> Option<(String, String)> {
    if report.is_empty() {
        return None;
    }
    let mut lines = vec![];
    for (title, _) in &report.published {
        lines.push(format!("「{title}」を公開しました"));
    }
    if let Some(e) = &report.step_error {
        lines.push(format!("ただし {e}。公開の画面から続きを実行してください。"));
    }
    for (title, why) in &report.failed {
        lines.push(format!("「{title}」は公開できませんでした: {why}"));
    }
    let failed = report.step_error.is_some() || !report.failed.is_empty();
    let title = if failed { "予約投稿に失敗しました" } else { "予約投稿" };
    Some((title.into(), lines.join("\n")))
}

/// 同じ失敗を 1 分ごとに通知しないよう、最後に通知してから 1 時間たったときだけ true。
fn should_notify_failure() -> bool {
    let mark = support_dir().join("scheduled-failure-notified");
    let recent = std::fs::metadata(&mark)
        .and_then(|m| m.modified())
        .is_ok_and(|t| SystemTime::now().duration_since(t).unwrap_or_default() < Duration::from_secs(3600));
    if !recent {
        let _ = std::fs::write(&mark, b"");
    }
    !recent
}

/// `VEdit --publish-due`: 予約の時刻を過ぎた下書きを公開して終わる (launchd から起動)。
/// 設定はアプリと同じものを使い、引数 (--repo など) があればそちらを優先する。
pub fn run_headless() -> i32 {
    let o = Overrides::from_args();
    let settings = Settings::load();
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let root = [o.repo.clone(), settings.repo_path.clone(), Some(home.join("dev/eisukenakanishi.com"))]
        .into_iter()
        .flatten()
        .find(|p| Repo::is_blog_root(p));
    let Some(root) = root else { return 0 };
    let dir = o.drafts_dir.clone().or(settings.drafts_dir.clone()).unwrap_or_else(default_drafts_dir);
    // フォルダが見えない (iCloud がまだ・外付けディスクを外した) ときは何もしない
    if !dir.is_dir() {
        return 0;
    }
    let store = DraftStore::new(dir);
    match schedule::has_due(&store) {
        Ok(true) => {}
        Ok(false) => return 0,
        Err(e) => {
            log(&format!("下書きを読めません: {e:#}"));
            return 1;
        }
    }
    let opts = schedule::Options {
        push: settings.push_on_publish,
        deploy: Some(o.deploy_command.clone().unwrap_or(settings.deploy_command.clone())),
        lock: lock_path(),
    };
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            log(&format!("実行できません: {e}"));
            return 1;
        }
    };
    let repo = Repo::new(root);
    log("予約の時刻を過ぎた下書きを公開します");
    match rt.block_on(schedule::run_due(&repo, &store, &opts, |l| log(&l))) {
        Ok(report) => {
            if let Some((title, body)) = summary(&report) {
                log(&body.replace('\n', " / "));
                notify(&title, &body);
            }
            if report.step_error.is_some() || !report.failed.is_empty() { 1 } else { 0 }
        }
        Err(e) => {
            let why = format!("{e:#}");
            log(&why);
            if should_notify_failure() {
                notify("予約投稿を待っています", &why);
            }
            1
        }
    }
}

/// エージェントを入れてよいか: /Applications などに置いた .app から起動していて、
/// 引数で別のフォルダやコマンドを指定していない (試しに動かしているだけ) とき。
pub fn agent_allowed(o: &Overrides) -> bool {
    let in_bundle = std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"));
    in_bundle && o.repo.is_none() && o.drafts_dir.is_none() && o.deploy_command.is_none()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn agent_plist(exe: &Path) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{AGENT_LABEL}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{}</string>
		<string>--publish-due</string>
	</array>
	<key>StartInterval</key>
	<integer>{INTERVAL}</integer>
	<key>RunAtLoad</key>
	<true/>
	<key>ProcessType</key>
	<string>Background</string>
</dict>
</plist>
"#,
        xml_escape(&exe.to_string_lossy())
    )
}

fn launchctl(args: &[&str]) -> bool {
    Command::new("/bin/launchctl").args(args).output().is_ok_and(|o| o.status.success())
}

fn gui_domain() -> String {
    let uid = Command::new("/usr/bin/id").arg("-u").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    format!("gui/{}", uid.unwrap_or_default())
}

/// エージェントを入れる (入っていて同じなら何もしない)。
pub fn install_agent() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let plist = agent_plist(&exe);
    let path = agent_path();
    let domain = gui_domain();
    let target = format!("{domain}/{AGENT_LABEL}");
    let same = std::fs::read_to_string(&path).is_ok_and(|t| t == plist);
    if same && launchctl(&["print", &target]) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    vedit_core::repo::write_atomic(&path, plist.as_bytes())?;
    launchctl(&["bootout", &target]);
    if !launchctl(&["bootstrap", &domain, &path.to_string_lossy()]) {
        anyhow::bail!("launchctl でバックグラウンドの予約投稿を登録できませんでした ({})", path.display());
    }
    Ok(())
}

/// エージェントを外す。
pub fn remove_agent() {
    let path = agent_path();
    if path.exists() {
        launchctl(&["bootout", &format!("{}/{AGENT_LABEL}", gui_domain())]);
        let _ = std::fs::remove_file(path);
    }
}
