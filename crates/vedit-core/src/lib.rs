//! VEdit のアプリ以外の部分: 記事ファイルの読み書き、ブログのフォルダの操作、プレビュー、コマンド実行。

pub mod post;
pub mod preview;
pub mod repo;
pub mod shell;

pub use post::PostDocument;
pub use repo::{PostKind, PostSummary, Repo};
