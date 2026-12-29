//! コマンドの実行と、Git・公開の手順。

use std::path::Path;
use std::process::Stdio;

use anyhow::{Context, Result};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct ShellOutput {
    pub status: i32,
    pub output: String,
}

impl ShellOutput {
    pub fn ok(&self) -> bool {
        self.status == 0
    }
}

/// Finder から起動したアプリは PATH が最小限なので、Homebrew と cargo の場所を足す。
pub fn path_env() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let current = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/usr/sbin:/sbin".into());
    format!("/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin:{home}/.cargo/bin:{current}")
}

/// `command` を `dir` でログインシェル (zsh -l) から実行する。
/// 標準出力と標準エラーは混ぜて、1 行ずつ `on_line` に渡す。
/// 戻り値の Future を捨てると (中止すると) プロセスも止める。
pub async fn run(command: &str, dir: &Path, mut on_line: impl FnMut(String)) -> Result<ShellOutput> {
    let mut child = Command::new("/bin/zsh")
        .args(["-l", "-c", command])
        .current_dir(dir)
        .env("PATH", path_env())
        // 端末が無いので、パスワードなどを聞かれたら止まらずに失敗させる
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LANG", std::env::var("LANG").unwrap_or_else(|_| "ja_JP.UTF-8".into()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("{command} を実行できません"))?;

    let (tx, mut rx) = mpsc::unbounded_channel();
    forward(child.stdout.take(), tx.clone());
    forward(child.stderr.take(), tx);
    let mut output = String::new();
    while let Some(line) = rx.recv().await {
        output.push_str(&line);
        output.push('\n');
        on_line(line);
    }
    let status = child.wait().await?;
    Ok(ShellOutput { status: status.code().unwrap_or(-1), output })
}

/// 出力を最後まで読み、1 行ずつ送る。
/// UTF-8 でない行があっても読むのをやめない。やめるとパイプが閉じて、書いている側
/// (macOS の rsync は日本語のファイル名を `\#ooo` で一部だけエスケープして出す) が途中で止まる。
fn forward(r: Option<impl AsyncRead + Unpin + Send + 'static>, tx: mpsc::UnboundedSender<String>) {
    let Some(r) = r else { return };
    tokio::spawn(async move {
        let mut reader = BufReader::new(r);
        let mut buf = vec![];
        let mut receiver_alive = true;
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            // 受け取る側がいなくなっても、プロセスが止まらないように読み捨て続ける
            if receiver_alive && tx.send(decode_line(&buf)).is_err() {
                receiver_alive = false;
            }
        }
    });
}

/// 出力の 1 行を文字列にする。末尾の改行を外し、rsync の `\#ooo` (8 進数のバイト) を元に戻す。
/// UTF-8 として読めないところは � にする。
pub fn decode_line(line: &[u8]) -> String {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let mut bytes = Vec::with_capacity(line.len());
    let mut i = 0;
    while i < line.len() {
        if let [b'\\', b'#', a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', ..] = line[i..] {
            bytes.push((a - b'0') << 6 | (b - b'0') << 3 | (c - b'0'));
            i += 5;
        } else {
            bytes.push(line[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// シェルに渡す文字列を単一引用符で囲む。
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// `git status --porcelain=v1 -z` の 1 件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// リポジトリのルートからのパス。
    pub path: String,
    /// 2 文字の状態 (例: " M", "??")。
    pub code: String,
}

impl Change {
    pub fn label(&self) -> &str {
        match self.code.trim() {
            "??" | "A" => "新規",
            "M" | "MM" | "AM" => "変更",
            "D" => "削除",
            c if c.starts_with('R') => "名前変更",
            _ => self.code.trim(),
        }
    }
}

pub fn parse_status(porcelain_z: &str) -> Vec<Change> {
    let mut out = vec![];
    let mut fields = porcelain_z.split('\0').filter(|f| !f.is_empty());
    while let Some(f) = fields.next() {
        if f.len() <= 3 {
            continue;
        }
        let code = f[..2].to_string();
        if code.starts_with('R') || code.starts_with('C') {
            fields.next(); // 元の名前
        }
        out.push(Change { path: f[3..].to_string(), code });
    }
    out
}

/// コミットの対象を調べるコマンド。
pub const STATUS_COMMAND: &str = "git status --porcelain=v1 -z -uall -- content static";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub title: String,
    pub command: String,
}

/// ブログが自動で作るサムネイルの置き場所 (eisukenakanishi.com の design/thumbnail/make.py)。
pub const THUMBNAIL_DIR: &str = "static/uploads/thumbnails";

/// サムネイルを作るコマンド。ブログの Makefile に `thumbnails` があり、置き場所もあるときだけ返す。
/// `make deploy` も作るが、それではコミットのあとになり、作った画像と記事の `thumbnail` が Git に入らない。
/// 作れなくても公開は止めない (予約投稿では、記事にしたあとで止まると、次の回にも拾われずに残ってしまう)。
/// その場合は `make deploy` がもう一度作る。
pub fn thumbnail_command(root: &Path) -> Option<&'static str> {
    let makefile = std::fs::read_to_string(root.join("Makefile")).ok()?;
    let has_target = makefile.lines().any(|l| l.starts_with("thumbnails:"));
    (has_target && root.join(THUMBNAIL_DIR).is_dir()).then_some(THUMBNAIL_COMMAND)
}

const THUMBNAIL_COMMAND: &str = "make thumbnails || echo '⚠︎ サムネイルを作れませんでした。転送のときにもう一度作ります'";

/// 公開の手順: (サムネイルを作る →) 選んだファイルをコミット → push → 転送。
/// `thumbnails` を渡すと、コミットの前に実行し、作った画像 (THUMBNAIL_DIR) もコミットに含める。
pub fn publish_steps(
    paths: &[String],
    message: &str,
    commit: bool,
    push: bool,
    thumbnails: Option<&str>,
    deploy: Option<&str>,
) -> Vec<Step> {
    let mut steps = vec![];
    if commit && !paths.is_empty() {
        let mut paths = paths.to_vec();
        if let Some(cmd) = thumbnails {
            steps.push(Step { title: "サムネイルを作っています".into(), command: cmd.into() });
            if !paths.iter().any(|p| p == THUMBNAIL_DIR) {
                paths.push(THUMBNAIL_DIR.into());
            }
        }
        let quoted: Vec<String> = paths.iter().map(|p| shell_quote(p)).collect();
        let quoted = quoted.join(" ");
        let msg = if message.trim().is_empty() { "記事を更新" } else { message };
        steps.push(Step {
            title: "コミットしています".into(),
            command: format!("git add -A -- {quoted} && git commit -m {} -- {quoted}", shell_quote(msg)),
        });
    }
    if push {
        steps.push(Step { title: "push しています".into(), command: "git push origin HEAD".into() });
    }
    if let Some(cmd) = deploy.filter(|c| !c.trim().is_empty()) {
        steps.push(Step { title: "サーバーへ転送しています".into(), command: cmd.into() });
    }
    steps
}

/// 起動時に GitHub から取り込んだ結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullOutcome {
    /// 追跡するリモートのブランチが無い (push 先が決まっていない)
    NoUpstream,
    /// 取り込むものが無かった
    UpToDate,
    /// 取り込んだコミットの数
    Updated(usize),
    /// 取り込めなかった (ネットワーク・認証・手元の変更とぶつかる・分岐しているなど)。git の出力
    Failed(String),
}

/// 追跡しているブランチから fast-forward でだけ取り込む。マージコミットは作らず、
/// 手元の変更を上書きしそうなときは git が止めるので、書きかけの記事は消えない。
pub async fn pull(dir: &Path) -> Result<PullOutcome> {
    if !run("git rev-parse --abbrev-ref --symbolic-full-name @{u}", dir, |_| {}).await?.ok() {
        return Ok(PullOutcome::NoUpstream);
    }
    let before = run("git rev-parse HEAD", dir, |_| {}).await?.output.trim().to_string();
    let r = run("git pull --ff-only --no-rebase", dir, |_| {}).await?;
    if !r.ok() {
        return Ok(PullOutcome::Failed(r.output.trim().to_string()));
    }
    let count = run(&format!("git rev-list --count {}..HEAD", shell_quote(&before)), dir, |_| {}).await?;
    Ok(match count.output.trim().parse::<usize>().unwrap_or(0) {
        0 => PullOutcome::UpToDate,
        n => PullOutcome::Updated(n),
    })
}
