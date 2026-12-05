//! Windows の実行ファイルにアプリアイコンを埋め込む。他の OS では何もしない。

fn main() {
    println!("cargo:rerun-if-changed=assets/icon/plumivox.ico");
    println!("cargo:rerun-if-changed=assets/icon/plumivox.rc");
    #[cfg(windows)]
    embed_resource::compile("assets/icon/plumivox.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
