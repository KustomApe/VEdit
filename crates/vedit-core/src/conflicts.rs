//! iCloud Drive で同時に変えられたファイルの、選ばれなかったほうの版を取り出す (NSFileVersion)。

use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use objc2_foundation::{NSFileVersion, NSString, NSURL};

/// 残っている版ごとに `keep` を呼び、うまくいったものだけを解決済みにする。
pub fn take(path: &Path, mut keep: impl FnMut(&[u8]) -> Result<()>) -> Result<usize> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let Some(versions) = NSFileVersion::unresolvedConflictVersionsOfItemAtURL(&url) else { return Ok(0) };
    let mut n = 0;
    for v in versions.iter() {
        let file = v.URL().path().context("競合した版の場所がわかりません")?.to_string();
        // まだこの Mac に届いていなければ、次に読み直すときに取り出す
        let Ok(data) = fs::read(&file) else { continue };
        keep(&data)?;
        v.setResolved(true);
        n += 1;
    }
    Ok(n)
}
