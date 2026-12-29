//! 予約投稿。予約の時刻を過ぎたローカルの下書きを記事にして、コミット → push → 転送する。
//!
//! アプリの中 (開いている間) と、launchd から起動したアプリ (`--publish-due`、閉じている間) の
//! 両方から呼ぶ。同時に動かないように、ロックファイルを取れたほうだけが実行する。

use std::fs::{File, TryLockError};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use chrono::Local;

use crate::shell::{self, PullOutcome};
use crate::{DraftStore, Repo};

pub struct Options {
    /// GitHub に push する
    pub push: bool,
    /// サーバーへ転送するコマンド (make deploy)。None なら転送しない
    pub deploy: Option<String>,
    /// 同時に動かないためのロックファイル
    pub lock: PathBuf,
}

/// 実行した結果。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// 記事にした下書き (題, ブログのフォルダからのパス)
    pub published: Vec<(String, String)>,
    /// 記事にできなかった下書き (題, 理由)。下書きに理由を書いたので、もう実行しない
    pub failed: Vec<(String, String)>,
    /// 記事にしたあとのコミット・push・転送で失敗したときの理由
    pub step_error: Option<String>,
}

impl Report {
    pub fn is_empty(&self) -> bool {
        self.published.is_empty() && self.failed.is_empty() && self.step_error.is_none()
    }
}

/// 予約の時刻を過ぎた下書きがあるか (ロックも Git も触らない、軽い確認)。
pub fn has_due(store: &DraftStore) -> Result<bool> {
    Ok(!store.due(Local::now().fixed_offset())?.is_empty())
}

/// 予約の時刻を過ぎた下書きを公開する。何もなければ空の Report を返す。
/// GitHub から取り込めないとき (オフラインなど) はエラーにして、下書きは次の機会に回す。
pub async fn run_due(repo: &Repo, store: &DraftStore, opts: &Options, mut log: impl FnMut(String)) -> Result<Report> {
    let mut report = Report::default();
    if !has_due(store)? {
        return Ok(report);
    }
    if let Some(dir) = opts.lock.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let lock = File::create(&opts.lock).with_context(|| format!("{} を作れません", opts.lock.display()))?;
    match lock.try_lock() {
        Ok(()) => {}
        // ほかで実行中
        Err(TryLockError::WouldBlock) => return Ok(report),
        Err(TryLockError::Error(e)) => return Err(e).context("予約投稿のロックを取れません"),
    }

    // ほかの Mac が先に公開していれば、ここで取り込んで同じ記事を 2 度出さないようにする
    log("$ git pull --ff-only".into());
    match shell::pull(&repo.root).await? {
        PullOutcome::Failed(out) => bail!("GitHub から取り込めませんでした。あとでもう一度試します。\n{out}"),
        PullOutcome::NoUpstream | PullOutcome::UpToDate | PullOutcome::Updated(_) => {}
    }

    let mut paths = vec![];
    for (draft, doc) in store.due(Local::now().fixed_offset())? {
        let status = doc.schedule.as_ref().map(|s| s.status).unwrap_or(crate::post::Status::Public);
        match store.publish(repo, &draft.id, &doc, status) {
            Ok(path) => {
                let rel = path.strip_prefix(&repo.root).unwrap_or(&path).to_string_lossy().into_owned();
                log(format!("記事にしました: {rel}"));
                paths.push(rel.clone());
                report.published.push((doc.title.clone(), rel));
            }
            Err(e) => {
                let why = format!("{e:#}");
                log(format!("「{}」を記事にできません: {why}", doc.title));
                if let Err(e) = store.mark_failed(&draft.id, &doc, &why) {
                    log(format!("失敗したことを下書きに書けません: {e:#}"));
                }
                report.failed.push((doc.title.clone(), why));
            }
        }
    }
    if paths.is_empty() {
        return Ok(report);
    }

    let message = match report.published.as_slice() {
        [(title, _)] => format!("予約投稿: 記事「{title}」を公開"),
        list => format!("予約投稿: {} 件の記事を公開", list.len()),
    };
    for step in shell::publish_steps(&paths, &message, true, opts.push, shell::thumbnail_command(&repo.root), opts.deploy.as_deref()) {
        log(format!("$ {}", step.command));
        let r = shell::run(&step.command, &repo.root, &mut log).await;
        let failed = match r {
            Ok(r) if r.ok() => None,
            Ok(r) => Some(format!("「{}」で失敗しました (終了コード {})", step.title, r.status)),
            Err(e) => Some(format!("{e:#}")),
        };
        if let Some(why) = failed {
            log(format!("✗ {why}"));
            report.step_error = Some(why);
            break;
        }
    }
    Ok(report)
}
