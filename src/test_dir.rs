//! 単体テスト用の一時フォルダー。作ると同時に作成し、落とすと（テストが途中で失敗しても）中身ごと消す。

use std::{
    fs,
    ops::Deref,
    path::{Path, PathBuf},
};

pub(crate) struct TestDir(PathBuf);

impl TestDir {
    /// `label` を名前に含む新しい空のフォルダーを OS の一時置き場に作る。
    pub(crate) fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "plumivox-{label}-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
