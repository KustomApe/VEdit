//! VEdit のアプリ以外の部分: 記事ファイルの読み書き、ブログのフォルダの操作、プレビュー、コマンド実行。

#[cfg(target_os = "macos")]
mod conflicts;
pub mod drafts;
pub mod post;
pub mod preview;
pub mod repo;
pub mod schedule;
pub mod shell;

pub use drafts::{DraftStore, LocalDraft, Saved};
pub use post::PostDocument;
pub use repo::{PostKind, PostSummary, Repo};
