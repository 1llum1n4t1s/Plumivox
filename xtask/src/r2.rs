use crate::{Result, root};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Seek, Write},
    path::Path,
    process::{Command, Stdio},
};

pub(crate) const MAX_FILE: usize = 256 * 1024 * 1024;
const MAX_MANIFEST: usize = 16 * 1024;
/// 一覧（ListObjectsV2 の XML）の上限。
const MAX_LISTING: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Identity {
    pub(crate) commit: String,
    pub(crate) run: String,
    pub(crate) attempt: String,
    pub(crate) target: String,
}
impl Identity {
    /// commit・run・attempt・targetの検証の正本。CIのStep Summaryへ書く値もこれで検証する（ci.rs）。
    pub(crate) fn validate(&self) -> Result {
        if self.commit.len() != 40
            || !self
                .commit
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err("commitは小文字40桁のGit SHAを指定してください".into());
        }
        for value in [&self.run, &self.attempt] {
            if value.is_empty()
                || value.len() > 20
                || value.starts_with('0')
                || !value.bytes().all(|b| b.is_ascii_digit())
            {
                return Err("run/attemptは正整数を指定してください".into());
            }
        }
        self.names()?;
        Ok(())
    }
    fn names(&self) -> Result<[&'static str; 2]> {
        Ok([
            match self.target.as_str() {
                "windows-x64" => "plumivox.exe",
                "macos-arm64" | "macos-universal" => "plumivox",
                _ => return Err("targetが許可された配布対象ではありません".into()),
            },
            "THIRD-PARTY-LICENSES.txt",
        ])
    }
    fn prefix(&self) -> String {
        format!(
            "plumivox/ci/{}/{}/{}/{}/",
            self.commit, self.run, self.attempt, self.target
        )
    }

    fn source(&self, repository: &Path, name: &str) -> std::path::PathBuf {
        repository.join("dist").join(name)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    size: u64,
    sha256: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    identity: Identity,
    files: Vec<Entry>,
}
fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
fn verify(entry: &Entry, bytes: &[u8]) -> Result {
    if bytes.len() as u64 != entry.size || digest(bytes) != entry.sha256 {
        return Err("成果物のサイズまたはSHA256が一致しません".into());
    }
    Ok(())
}
fn manifest(bytes: &[u8], identity: &Identity) -> Result<Manifest> {
    if bytes.len() > MAX_MANIFEST {
        return Err("manifestが上限を超えています".into());
    }
    let m: Manifest = serde_json::from_slice(bytes).map_err(|_| "manifestの形式が不正です")?;
    if m.schema != 1 || m.identity != *identity || m.files.len() != 2 {
        return Err("manifestのidentityまたはschemaが一致しません".into());
    }
    for (entry, name) in m.files.iter().zip(identity.names()?) {
        if entry.name != name
            || entry.size == 0
            || entry.size > MAX_FILE as u64
            || entry.sha256.len() != 64
            || !entry
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("manifestに未知または不正なファイルがあります".into());
        }
    }
    Ok(m)
}

// curl設定の文字列としてのみ使用し、資格情報をargvやファイルへ出さない。
fn quote(value: &str) -> Result<String> {
    if value.chars().any(|c| c.is_control()) {
        return Err("R2設定に制御文字は使用できません".into());
    }
    Ok(format!(
        "\"{}\"",
        value.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}
pub(crate) struct Store {
    endpoint: String,
    user: String,
}
/// 公開バケットへの書き込み方（Velopack 配信用。`velopack.rs` の `velopack-publish` が使う）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PutMode {
    /// `If-None-Match: *` を付け、既存オブジェクトがあれば 412 で拒否させる（版付きの不変な成果物）。
    CreateOnly,
    /// 条件なしで置き換える（最新を指す固定名の Setup・`releases.<channel>.json` など）。
    Overwrite,
}

impl Store {
    fn from_env() -> Result<Self> {
        Self::from_env_prefix("PLUMIVOX_R2_")
    }
    /// 資格情報を `<prefix>ACCOUNT_ID`・`BUCKET`・`ACCESS_KEY_ID`・`SECRET_ACCESS_KEY` の環境変数から読む。
    /// CI 成果物用（`PLUMIVOX_R2_`）と Velopack 配信用（`PLUMIVOX_UPDATES_R2_`）で別の名前・別の鍵を使い、
    /// 非公開の成果物バケットと公開の配信バケットの権限を混ぜない。
    pub(crate) fn from_env_prefix(prefix: &str) -> Result<Self> {
        let get = |name: &str| {
            env::var(format!("{prefix}{name}")).map_err(|_| format!("{prefix}{name}が必要です"))
        };
        let account = get("ACCOUNT_ID")?;
        let bucket = get("BUCKET")?;
        let access = get("ACCESS_KEY_ID")?;
        let secret = get("SECRET_ACCESS_KEY")?;
        if account.len() != 32
            || !account.bytes().all(|b| b.is_ascii_hexdigit())
            || bucket.len() < 3
            || bucket.len() > 63
            || !bucket
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || bucket.starts_with('-')
            || bucket.ends_with('-')
        {
            return Err("R2 accountまたはbucketが不正です".into());
        }
        if access.is_empty() || secret.is_empty() || access.contains(':') {
            return Err("R2資格情報が不正です".into());
        }
        let user = format!("{access}:{secret}");
        quote(&user)?;
        Ok(Self {
            endpoint: format!("https://{account}.r2.cloudflarestorage.com/{bucket}/"),
            user,
        })
    }
    /// `--fail` を付けずに1回の要求を行い、HTTP status と本文（`limit` まで）を返す。
    /// 412（条件付き PUT の既存）や 404（未作成）を呼び出し側で区別するために使う。資格情報は
    /// [`Self::request`] と同じく curl の設定（標準入力）だけで渡し、argv・ログへ出さない。
    fn exchange(&self, key: &str, extra: &str, limit: usize) -> Result<(u16, Vec<u8>)> {
        let config = format!(
            "url = {}\nuser = {}\n{extra}",
            quote(&format!("{}{key}", self.endpoint))?,
            quote(&self.user)?
        );
        let protocol = if cfg!(test) && self.endpoint.starts_with("http://127.0.0.1:") {
            "=http"
        } else {
            "=https"
        };
        // 子プロセスのコンソール窓を出さない（CREATE_NO_WINDOW。xtask共通の quiet 経由）。
        let mut child = crate::quiet(Command::new("curl").args([
            "-q",
            "--config",
            "-",
            "--silent",
            "--proto",
            protocol,
            "--noproxy",
            "*",
            "--aws-sigv4",
            "aws:amz:auto:s3",
            "--connect-timeout",
            "20",
            "--max-time",
            "300",
            "--write-out",
            "\n%{http_code}",
        ]))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "curlを起動できません（AWS SigV4対応curlが必要です）")?;
        let write_result = child.stdin.take().unwrap().write_all(config.as_bytes());
        if write_result.is_err() {
            let _ = child.kill();
            child.wait().map_err(|_| "R2転送プロセスを回収できません")?;
            return Err("R2転送設定を渡せません".into());
        }
        let mut bytes = Vec::new();
        let read_result = child
            .stdout
            .take()
            .unwrap()
            .take(limit as u64 + 5)
            .read_to_end(&mut bytes);
        if read_result.is_err() || bytes.len() > limit + 4 {
            let _ = child.kill();
            child.wait().map_err(|_| "R2転送プロセスを回収できません")?;
            return Err(if read_result.is_err() {
                "R2応答を読み取れません"
            } else {
                "R2応答がサイズ上限を超えています"
            }
            .into());
        }
        let status = child
            .wait()
            .map_err(|_| "R2転送プロセスの完了を確認できません")?;
        if !status.success() || bytes.len() < 4 || bytes[bytes.len() - 4] != b'\n' {
            return Err("R2転送失敗（接続を確認してください）".into());
        }
        let code = std::str::from_utf8(&bytes[bytes.len() - 3..])
            .ok()
            .and_then(|text| text.parse::<u16>().ok())
            .ok_or("R2応答のstatusを読み取れません")?;
        bytes.truncate(bytes.len() - 4);
        Ok((code, bytes))
    }

    /// ファイルを1つ置く。`CreateOnly` で既存なら 412 を返す（呼び出し側が内容を照合する）。
    /// 成功（200・201・204）と 412 以外は失敗にする。
    pub(crate) fn put_object(
        &self,
        key: &str,
        path: &Path,
        mode: PutMode,
        content_type: &str,
        cache_control: &str,
    ) -> Result<u16> {
        let mut extra = format!(
            "upload-file = {}\nheader = {}\nheader = {}\n",
            quote(path.to_str().ok_or("成果物パスがUTF-8ではありません")?)?,
            quote(&format!("Content-Type: {content_type}"))?,
            quote(&format!("Cache-Control: {cache_control}"))?
        );
        if mode == PutMode::CreateOnly {
            extra.push_str("header = \"If-None-Match: *\"\n");
        }
        match self.exchange(key, &extra, MAX_MANIFEST)?.0 {
            code @ (200 | 201 | 204) => Ok(code),
            412 if mode == PutMode::CreateOnly => Ok(412),
            _ => Err("R2への保存に失敗しました（認証・権限・接続を確認してください）".into()),
        }
    }

    /// オブジェクトを取得する。無ければ None（404）。それ以外の失敗は Err。
    pub(crate) fn get_object(&self, key: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        match self.exchange(key, "", limit)? {
            (200, body) => Ok(Some(body)),
            (404, _) => Ok(None),
            _ => Err("R2からの取得に失敗しました（認証・権限・接続を確認してください）".into()),
        }
    }

    /// `prefix` 配下の一覧（S3 ListObjectsV2 の XML）を取得する。切り詰め・形式の判定は呼び出し側が行う。
    /// 問い合わせはキー名の昇順に並べ、値は事前にエンコードして、SigV4 の正規化と一致させる。
    pub(crate) fn list_objects(&self, prefix: &str) -> Result<String> {
        let query = format!("?list-type=2&prefix={}", prefix.replace('/', "%2F"));
        match self.exchange(&query, "", MAX_LISTING)? {
            (200, body) => Ok(String::from_utf8(body)?),
            _ => Err("R2の一覧取得に失敗しました（List権限・接続を確認してください）".into()),
        }
    }

    /// オブジェクトを1つ削除する。成功（200・204）以外は失敗にする。
    pub(crate) fn delete_object(&self, key: &str) -> Result {
        match self.exchange(key, "request = \"DELETE\"\n", 4096)?.0 {
            200 | 204 => Ok(()),
            _ => Err("R2からの削除に失敗しました（Delete権限・接続を確認してください）".into()),
        }
    }

    fn request(
        &self,
        key: &str,
        upload: Option<&Path>,
        body: Option<&[u8]>,
        limit: usize,
    ) -> Result<Vec<u8>> {
        let mut config = format!(
            "url = {}\nuser = {}\n",
            quote(&format!("{}{key}", self.endpoint))?,
            quote(&self.user)?
        );
        if let Some(path) = upload {
            config.push_str(&format!(
                "upload-file = {}\n",
                quote(path.to_str().ok_or("成果物パスがUTF-8ではありません")?)?
            ));
        }
        if let Some(body) = body {
            config.push_str(&format!(
                "request = \"PUT\"\ndata-binary = {}\n",
                quote(std::str::from_utf8(body)?)?
            ));
        }
        if upload.is_some() || body.is_some() {
            config.push_str("header = \"If-None-Match: *\"\n");
        }
        let protocol = if cfg!(test) && self.endpoint.starts_with("http://127.0.0.1:") {
            "=http"
        } else {
            "=https"
        };
        // 子プロセスのコンソール窓を出さない（CREATE_NO_WINDOW。xtask共通の quiet 経由）。
        let mut child = crate::quiet(Command::new("curl").args([
            "-q",
            "--config",
            "-",
            "--silent",
            "--fail",
            "--proto",
            protocol,
            "--noproxy",
            "*",
            "--aws-sigv4",
            "aws:amz:auto:s3",
            "--connect-timeout",
            "20",
            "--max-time",
            "300",
            "--write-out",
            "\n%{http_code}",
        ]))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "curlを起動できません（AWS SigV4対応curlが必要です）")?;
        let write_result = child.stdin.take().unwrap().write_all(config.as_bytes());
        if write_result.is_err() {
            let _ = child.kill();
            child.wait().map_err(|_| "R2転送プロセスを回収できません")?;
            return Err("R2転送設定を渡せません".into());
        }
        // 本文上限と末尾のHTTP status 4 byteに、超過検知用の1 byteだけを加える。
        // curlの版やContent-Lengthの有無によらず、Rust側でメモリ使用を制限する。
        let mut bytes = Vec::new();
        let read_result = child
            .stdout
            .take()
            .unwrap()
            .take(limit as u64 + 5)
            .read_to_end(&mut bytes);
        if read_result.is_err() || bytes.len() > limit + 4 {
            let _ = child.kill();
            child.wait().map_err(|_| "R2転送プロセスを回収できません")?;
            return Err(if read_result.is_err() {
                "R2応答を読み取れません"
            } else {
                "R2応答がサイズ上限を超えています"
            }
            .into());
        }
        let status = child
            .wait()
            .map_err(|_| "R2転送プロセスの完了を確認できません")?;
        let success =
            bytes.len() >= 4 && matches!(&bytes[bytes.len() - 4..], b"\n200" | b"\n201" | b"\n204");
        if !status.success() || !success {
            return Err("R2転送失敗（認証・権限・接続・objectの存在を確認してください）".into());
        }
        let bytes = bytes[..bytes.len() - 4].to_vec();
        if bytes.len() > limit {
            return Err("R2応答がサイズ上限を超えています".into());
        }
        Ok(bytes)
    }
}

pub fn execute(args: &[String]) -> Result {
    let download = args[0] == "artifact-download";
    let mut options = std::collections::BTreeMap::new();
    for pair in args[1..].chunks(2) {
        if pair.len() != 2
            || !matches!(
                pair[0].as_str(),
                "--commit" | "--run" | "--attempt" | "--target" | "--output"
            )
            || options.insert(pair[0].as_str(), pair[1].as_str()).is_some()
        {
            return Err("成果物コマンドの引数が不正です".into());
        }
    }
    let get = |key| {
        options
            .get(key)
            .map(|s| s.to_string())
            .ok_or_else(|| format!("{key}が必要です"))
    };
    let identity = Identity {
        commit: get("--commit")?,
        run: get("--run")?,
        attempt: get("--attempt")?,
        target: get("--target")?,
    };
    identity.validate()?;
    if download != options.contains_key("--output") {
        return Err("downloadだけに--output（新規フォルダー）を指定してください".into());
    }
    let store = Store::from_env()?;
    transfer(
        &identity,
        &store,
        download
            .then(|| get("--output"))
            .transpose()?
            .as_deref()
            .map(Path::new),
    )
}

fn transfer(identity: &Identity, store: &Store, output: Option<&Path>) -> Result {
    transfer_from(identity, store, output, &root())
}

fn create_output(output: &Path) -> Result<(std::path::PathBuf, Vec<fs::File>)> {
    let absolute = if output.is_absolute() {
        output.to_path_buf()
    } else {
        env::current_dir()?.join(output)
    };
    if absolute
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err("出力先に親参照は使用できません".into());
    }
    let mut leases = Vec::new();
    #[cfg(unix)]
    let uid: u32 = {
        let output = Command::new("id")
            .arg("-u")
            .output()
            .map_err(|_| "出力先所有者の確認にidコマンドが必要です")?;
        if !output.status.success() {
            return Err("本人のuidを確認できません".into());
        }
        std::str::from_utf8(&output.stdout)?.trim().parse()?
    };
    // 本人が管理する親階層を前提とする。同じuidで動く別プロセスによる変更までは防がない。
    for ancestor in absolute
        .ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let metadata = fs::symlink_metadata(ancestor)?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err("出力先の親はリンクでない既存ディレクトリが必要です".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let mode = metadata.mode();
            if (metadata.uid() != uid && metadata.uid() != 0)
                || (mode & 0o022 != 0 && mode & 0o1000 == 0)
            {
                return Err(
                    "出力先の親は本人またはroot所有で、他者が置換できない必要があります".into(),
                );
            }
        }
        #[cfg(windows)]
        leases.push(lease_directory(ancestor)?);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder
            .create(&absolute)
            .map_err(|_| "出力先は未存在で、親フォルダーが存在する必要があります")?;
    }
    #[cfg(windows)]
    {
        windows_private::create(&absolute)?;
        let lease = lease_directory(&absolute)?;
        windows_private::validate(&lease, true)?;
        if fs::read_dir(&absolute)?.next().is_some() {
            return Err("新規出力先が空ではありません".into());
        }
        leases.push(lease);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::symlink_metadata(&absolute)?;
        if !metadata.is_dir()
            || metadata.file_type().is_symlink()
            || metadata.uid() != uid
            || metadata.mode() & 0o077 != 0
        {
            return Err("出力先の所有者または専用権限を確認できません".into());
        }
        leases.push(fs::File::open(&absolute)?);
    }
    Ok((absolute, leases))
}

#[cfg(windows)]
fn lease_directory(path: &Path) -> Result<fs::File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    // READ/WRITE共有だけを許可し、親から順に保持してrenameとreparse差替を防ぐ。
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .custom_flags(0x02000000 | 0x00200000)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
        return Err("出力先のreparse pointは使用できません".into());
    }
    Ok(file)
}

fn write_artifact(directory: &Path, name: &str, data: &[u8]) -> Result {
    #[cfg(windows)]
    let mut file = windows_private::create_file(&directory.join(name))?;
    #[cfg(not(windows))]
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(directory.join(name))?;
    file.write_all(data)?;
    file.flush()?;
    #[cfg(windows)]
    windows_private::validate(&file, true)?;
    #[cfg(unix)]
    if name == "plumivox" {
        set_executable(&file)?;
    }
    file.rewind()?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 8192];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    if file.metadata()?.len() != data.len() as u64
        || hash.finalize().as_slice() != Sha256::digest(data).as_slice()
    {
        return Err("保存後の成果物が一致しません".into());
    }
    Ok(())
}

#[cfg(windows)]
mod windows_private {
    use super::*;
    use std::{
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle},
        },
        ptr::null_mut,
    };
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
        },
        Security::{Authorization::*, *},
        Storage::FileSystem::{
            CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    struct Token(HANDLE);
    impl Drop for Token {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    struct Allocation(*mut core::ffi::c_void);
    impl Drop for Allocation {
        fn drop(&mut self) {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
    fn user() -> Result<Vec<usize>> {
        unsafe {
            let mut token = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err("本人のWindows tokenを確認できません".into());
            }
            let token = Token(token);
            let mut size = 0;
            GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut size);
            if size == 0 || size > 65536 {
                return Err("本人のWindows SIDを確認できません".into());
            }
            let mut buffer = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
            if GetTokenInformation(
                token.0,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                size,
                &mut size,
            ) == 0
            {
                return Err("本人のWindows SIDを読み取れません".into());
            }
            Ok(buffer)
        }
    }
    pub(super) fn create(path: &Path) -> Result {
        create_with_acl(path, false)
    }
    fn create_with_acl(path: &Path, shared: bool) -> Result {
        let wide = path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let descriptor = descriptor(shared)?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        // 親ACLを継承しない新規作成だけを許可し、既存の所有者・ACLを修復しない。
        if unsafe { CreateDirectoryW(wide.as_ptr(), &attributes) } == 0 {
            return Err("本人限定の新規出力先を作成できません（既存先は使用できません）".into());
        }
        Ok(())
    }
    pub(super) fn create_file(path: &Path) -> Result<fs::File> {
        let wide = path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let descriptor = descriptor(false)?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ,
                &attributes,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(
                "本人限定の新規成果物を作成できません（既存ファイルは使用できません）".into(),
            );
        }
        // 成功したhandleの所有権をFileへ一度だけ移し、以降の失敗時もRAIIで回収する。
        Ok(unsafe { fs::File::from_raw_handle(handle) })
    }
    fn descriptor(shared: bool) -> Result<Allocation> {
        let user = user()?;
        unsafe {
            let sid = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
            let mut text = null_mut();
            if ConvertSidToStringSidW(sid, &mut text) == 0 {
                return Err("本人SIDを変換できません".into());
            }
            let _text = Allocation(text.cast());
            let mut length = 0;
            while *text.add(length) != 0 {
                length += 1;
            }
            let text = String::from_utf16(std::slice::from_raw_parts(text, length))?;
            let extra = if shared { "(A;OICI;FA;;;WD)" } else { "" };
            let sddl = format!("O:{text}D:P(A;OICI;FA;;;{text}){extra}")
                .encode_utf16()
                .chain(Some(0))
                .collect::<Vec<_>>();
            let mut descriptor = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                null_mut(),
            ) == 0
            {
                return Err("本人限定DACLを構築できません".into());
            }
            Ok(Allocation(descriptor))
        }
    }
    pub(super) fn validate(file: &fs::File, protected: bool) -> Result {
        let user = user()?;
        unsafe {
            let sid = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
            let mut owner = null_mut();
            let mut dacl = null_mut();
            let mut descriptor = null_mut();
            if GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut descriptor,
            ) != 0
            {
                return Err("出力先の所有者・DACLを確認できません".into());
            }
            let _descriptor = Allocation(descriptor);
            if owner.is_null()
                || EqualSid(owner, sid) == 0
                || dacl.is_null()
                || (*dacl).AceCount != 1
            {
                return Err("出力先は本人所有・本人限定DACLである必要があります".into());
            }
            let mut control = 0;
            let mut revision = 0;
            if GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) == 0
                || (protected && control & SE_DACL_PROTECTED == 0)
            {
                return Err("出力先DACLの継承保護を確認できません".into());
            }
            let mut ace = null_mut();
            if GetAce(dacl, 0, &mut ace) == 0 || (*ace.cast::<ACE_HEADER>()).AceType != 0 {
                return Err("出力先DACLの許可項目が不正です".into());
            }
            let allowed = &*ace.cast::<ACCESS_ALLOWED_ACE>();
            let principal = (&allowed.SidStart as *const u32).cast_mut().cast();
            if EqualSid(principal, sid) == 0 || allowed.Mask != 0x001f01ff {
                return Err("出力先DACLは本人だけのfull accessである必要があります".into());
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn shared_parent(path: &Path) -> Result {
        create_with_acl(path, true)
    }

    #[cfg(test)]
    pub(super) fn security_text(file: &fs::File) -> Result<String> {
        unsafe {
            let mut descriptor = null_mut();
            let flags = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
            if GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                flags,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            ) != 0
            {
                return Err("fixture DACL inspection failed".into());
            }
            let _descriptor = Allocation(descriptor);
            let mut text = null_mut();
            if ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                1,
                flags,
                &mut text,
                null_mut(),
            ) == 0
            {
                return Err("fixture DACL conversion failed".into());
            }
            let _text = Allocation(text.cast());
            let mut length = 0;
            while *text.add(length) != 0 {
                length += 1;
            }
            Ok(String::from_utf16(std::slice::from_raw_parts(
                text, length,
            ))?)
        }
    }
}

#[cfg(unix)]
fn set_executable(file: &fs::File) -> Result {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    file.set_permissions(fs::Permissions::from_mode(0o755))?;
    if file.metadata()?.mode() & 0o777 != 0o755 {
        return Err("実行権限の適用を確認できません".into());
    }
    Ok(())
}

fn transfer_from(
    identity: &Identity,
    store: &Store,
    output: Option<&Path>,
    repository: &Path,
) -> Result {
    if output.is_none() && identity.target == "macos-universal" {
        return Err("旧macOS universal成果物は読取り専用です".into());
    }
    let prefix = identity.prefix();
    if let Some(output) = output {
        let bytes = store.request(&format!("{prefix}manifest.json"), None, None, MAX_MANIFEST)?;
        let m = manifest(&bytes, identity)?;
        // 全ファイルを検証してから、新規出力先へ保存する。
        let files = m
            .files
            .iter()
            .map(|entry| {
                let data = store.request(
                    &format!("{prefix}{}", entry.name),
                    None,
                    None,
                    entry.size as usize,
                )?;
                verify(entry, &data)?;
                Ok(data)
            })
            .collect::<Result<Vec<_>>>()?;
        let (absolute, _directory_leases) = create_output(output)?;
        for (entry, data) in m.files.iter().zip(files) {
            write_artifact(&absolute, &entry.name, &data)?;
        }
        write_artifact(&absolute, "manifest.json", &bytes)?;
    } else {
        let mut m = Manifest {
            schema: 1,
            identity: identity.clone(),
            files: Vec::new(),
        };
        for name in identity.names()? {
            let path = identity.source(repository, name);
            let meta = fs::symlink_metadata(&path)?;
            if !meta.file_type().is_file() || meta.len() == 0 || meta.len() > MAX_FILE as u64 {
                return Err("配布成果物が通常ファイルではないかサイズが不正です".into());
            }
            let data = fs::read(&path)?;
            m.files.push(Entry {
                name: name.into(),
                size: data.len() as u64,
                sha256: digest(&data),
            });
        }
        for entry in &m.files {
            let key = format!("{prefix}{}", entry.name);
            store.request(
                &key,
                Some(&identity.source(repository, &entry.name)),
                None,
                MAX_MANIFEST,
            )?;
            verify(
                entry,
                &store.request(&key, None, None, entry.size as usize)?,
            )?;
        }
        let bytes = serde_json::to_vec(&m)?;
        let key = format!("{prefix}manifest.json");
        store.request(&key, None, Some(&bytes), MAX_MANIFEST)?;
        if store.request(&key, None, None, MAX_MANIFEST)? != bytes {
            return Err("保存したmanifestが一致しません".into());
        }
    }
    println!(
        "R2 CI成果物の{}が完了しました: {prefix}",
        if output.is_some() {
            "取得・検証"
        } else {
            "保存・再読検証"
        }
    );
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{
        io::Read,
        net::TcpListener,
        thread,
        time::{Duration, Instant},
    };

    fn identity() -> Identity {
        Identity {
            commit: "a".repeat(40),
            run: "123".into(),
            attempt: "1".into(),
            target: "windows-x64".into(),
        }
    }
    fn fixture() -> (Identity, Vec<u8>, Vec<Vec<u8>>) {
        fixture_for("windows-x64")
    }
    fn fixture_for(target: &str) -> (Identity, Vec<u8>, Vec<Vec<u8>>) {
        let mut id = identity();
        id.target = target.into();
        let files = vec![
            b"native binary fixture".to_vec(),
            b"license fixture".to_vec(),
        ];
        let m = Manifest {
            schema: 1,
            identity: id.clone(),
            files: id
                .names()
                .unwrap()
                .into_iter()
                .zip(&files)
                .map(|(name, bytes)| Entry {
                    name: name.into(),
                    size: bytes.len() as u64,
                    sha256: digest(bytes),
                })
                .collect(),
        };
        (id, serde_json::to_vec(&m).unwrap(), files)
    }
    // 実curlを別プロセスで動かし、署名付き要求と実際の転送内容を確認する。
    pub(crate) fn server(
        responses: Vec<(&'static str, Vec<u8>)>,
    ) -> (Store, thread::JoinHandle<Vec<Vec<u8>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let mut requests = Vec::new();
            for (status, body) in responses {
                let start = Instant::now();
                let (mut socket, _) = loop {
                    match listener.accept() {
                        Ok(socket) => break socket,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && start.elapsed() < Duration::from_secs(10) =>
                        {
                            thread::sleep(Duration::from_millis(10))
                        }
                        Err(e) => panic!("fixture accept: {e}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                loop {
                    let mut b = [0; 1];
                    socket.read_exact(&mut b).unwrap();
                    request.push(b[0]);
                    if request.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                let headers = String::from_utf8(request.clone()).unwrap().to_lowercase();
                assert!(
                    headers.contains("authorization: aws4-hmac-sha256 credential=fake-access/")
                );
                assert!(headers.contains("/auto/s3/aws4_request"));
                assert!(!headers.contains("fake-secret"));
                if headers.contains("expect: 100-continue") {
                    socket.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap();
                }
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .map(|s| s.trim().parse::<usize>().unwrap())
                    .unwrap_or(0);
                let mut payload = vec![0; length];
                socket.read_exact(&mut payload).unwrap();
                request.extend(payload);
                socket
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .unwrap();
                socket.write_all(&body).unwrap();
                requests.push(request);
            }
            requests
        });
        (
            Store {
                endpoint,
                user: "fake-access:fake-secret".into(),
            },
            handle,
        )
    }
    /// テスト用の一時ディレクトリ。破棄時に中身ごと削除する。
    /// 以前は `r2-<pid>-<name>` を作って残していたため、`cargo xtask check` のたびに
    /// 一時領域へ蓄積し（自前runnerでは消えない）、PID再利用時は create_dir が失敗していた。
    /// 名前に時刻と連番を加えて衝突を避け、Windowsのlease等のハンドルは呼出し側の変数が
    /// 先に破棄される（宣言の逆順）ため、削除はハンドル解放後に行われる。
    /// ACLで削除できない場合も検証結果に影響させないよう、削除失敗は無視する。
    struct TempRoot(std::path::PathBuf);
    impl std::ops::Deref for TempRoot {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }
    impl AsRef<Path> for TempRoot {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn directory(name: &str) -> TempRoot {
        static SEQUENCE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let temporary = env::temp_dir();
        #[cfg(unix)]
        let temporary = fs::canonicalize(temporary).unwrap();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = temporary.join(format!(
            "r2-{}-{nanos}-{sequence}-{name}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        TempRoot(root)
    }
    #[test]
    fn legacy_macos_upload_is_rejected_before_store_access() {
        let (id, _, _) = fixture_for("macos-universal");
        let store = Store {
            endpoint: "http://127.0.0.1:9".into(),
            user: "fake-access:fake-secret".into(),
        };
        assert_eq!(
            error_text(transfer(&id, &store, None)),
            "旧macOS universal成果物は読取り専用です"
        );
    }

    fn error_text<T: std::fmt::Debug>(result: Result<T>) -> String {
        result.unwrap_err().to_string()
    }

    fn put_source_files(id: &Identity, files: &[Vec<u8>], name: &str) -> TempRoot {
        let dist = directory(name);
        fs::create_dir(dist.join("dist")).unwrap();
        for (name, data) in id.names().unwrap().iter().zip(files) {
            fs::write(id.source(&dist, name), data).unwrap();
        }
        dist
    }

    mod identity_names_and_sources {
        use super::*;

        #[test]
        fn windows_x64_names_an_exe_and_the_license() {
            let id = fixture_for("windows-x64").0;
            assert_eq!(
                id.names().unwrap(),
                ["plumivox.exe", "THIRD-PARTY-LICENSES.txt"]
            );
        }

        #[test]
        fn macos_arm64_names_a_bare_binary_and_the_license() {
            let id = fixture_for("macos-arm64").0;
            assert_eq!(
                id.names().unwrap(),
                ["plumivox", "THIRD-PARTY-LICENSES.txt"]
            );
        }

        #[test]
        fn legacy_macos_universal_names_a_bare_binary_and_the_license() {
            let id = fixture_for("macos-universal").0;
            assert_eq!(
                id.names().unwrap(),
                ["plumivox", "THIRD-PARTY-LICENSES.txt"]
            );
        }

        #[test]
        fn an_unknown_target_has_no_names() {
            let mut id = identity();
            id.target = "linux-x64".into();
            assert_eq!(
                error_text(id.names()),
                "targetが許可された配布対象ではありません"
            );
        }

        #[test]
        fn sources_always_come_from_the_dist_folder() {
            let id = fixture_for("macos-universal").0;
            let repository = Path::new("repository");
            assert_eq!(
                id.source(repository, "plumivox"),
                repository.join("dist/plumivox")
            );
        }

        #[test]
        fn the_prefix_is_built_from_the_whole_identity() {
            assert_eq!(
                identity().prefix(),
                format!("plumivox/ci/{}/123/1/windows-x64/", "a".repeat(40))
            );
        }
    }

    /// 対象ごとの取得・検証・保存の往復。成果物・manifest・権限・最初の要求を確かめる。
    fn assert_download_round_trip(target: &str, binary: &str) {
        let (id, m, files) = fixture_for(target);
        let temporary = directory(&format!("all-targets-{target}"));
        let output = temporary.join("new");
        let (store, handle) = server(vec![
            ("200 OK", m.clone()),
            ("200 OK", files[0].clone()),
            ("200 OK", files[1].clone()),
        ]);
        transfer(&id, &store, Some(&output)).unwrap();
        assert_eq!(fs::read(output.join(binary)).unwrap(), files[0]);
        assert_eq!(
            fs::read(output.join("THIRD-PARTY-LICENSES.txt")).unwrap(),
            files[1]
        );
        assert_eq!(fs::read(output.join("manifest.json")).unwrap(), m);
        #[cfg(unix)]
        if target != "windows-x64" {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(output.join(binary))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o755
            );
        }
        let requests = handle.join().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(
            String::from_utf8_lossy(&requests[0])
                .starts_with(&format!("GET /{}manifest.json ", id.prefix()))
        );
    }

    #[test]
    fn windows_x64_download_saves_both_files_and_the_manifest() {
        assert_download_round_trip("windows-x64", "plumivox.exe");
    }

    #[test]
    fn macos_arm64_download_saves_both_files_and_the_manifest() {
        assert_download_round_trip("macos-arm64", "plumivox");
    }

    #[test]
    fn legacy_macos_universal_download_saves_both_files_and_the_manifest() {
        assert_download_round_trip("macos-universal", "plumivox");
    }

    #[test]
    fn native_curl_upload_is_conditional_and_preserves_bytes() {
        let temporary = directory("upload");
        let path = temporary.join("binary with spaces");
        let data = b"\0native\xff\r\n";
        fs::write(&path, data).unwrap();
        let (store, handle) = server(vec![("200 OK", vec![]), ("200 OK", data.to_vec())]);
        store
            .request("object", Some(&path), None, MAX_MANIFEST)
            .unwrap();
        assert_eq!(store.request("object", None, None, MAX_FILE).unwrap(), data);
        let requests = handle.join().unwrap();
        let request = &requests[0];
        assert!(request.ends_with(data));
        assert!(
            String::from_utf8_lossy(request)
                .to_lowercase()
                .contains("if-none-match: *")
        );
    }
    #[test]
    fn upload_publishes_manifest_only_after_both_files_are_verified() {
        let (id, m, files) = fixture();
        let dist = put_source_files(&id, &files, "publish");
        let (store, handle) = server(vec![
            ("200 OK", vec![]),
            ("200 OK", files[0].clone()),
            ("200 OK", vec![]),
            ("200 OK", files[1].clone()),
            ("200 OK", vec![]),
            ("200 OK", m.clone()),
        ]);
        transfer_from(&id, &store, None, &dist).unwrap();
        let requests = handle.join().unwrap();
        assert!(
            String::from_utf8_lossy(&requests[4])
                .starts_with(&format!("PUT /{}manifest.json ", id.prefix()))
        );
        assert!(requests[4].ends_with(&m));
    }
    #[test]
    fn failed_upload_does_not_publish_manifest() {
        let (id, _, files) = fixture();
        let dist = put_source_files(&id, &files, "failed-publish");
        let (store, handle) = server(vec![("200 OK", vec![]), ("200 OK", b"bad".to_vec())]);
        assert_eq!(
            error_text(transfer_from(&id, &store, None, &dist)),
            "成果物のサイズまたはSHA256が一致しません"
        );
        let requests = handle.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(
            !requests
                .iter()
                .any(|r| String::from_utf8_lossy(r).contains("manifest.json"))
        );
    }

    #[test]
    fn upload_fails_when_the_published_manifest_reads_back_differently() {
        let (id, _, files) = fixture();
        let dist = put_source_files(&id, &files, "manifest-readback");
        let (store, handle) = server(vec![
            ("200 OK", vec![]),
            ("200 OK", files[0].clone()),
            ("200 OK", vec![]),
            ("200 OK", files[1].clone()),
            ("200 OK", vec![]),
            ("200 OK", b"tampered".to_vec()),
        ]);
        assert_eq!(
            error_text(transfer_from(&id, &store, None, &dist)),
            "保存したmanifestが一致しません"
        );
        handle.join().unwrap();
    }

    #[test]
    fn upload_rejects_an_empty_source_file_before_store_access() {
        let (id, _, files) = fixture();
        let dist = put_source_files(&id, &files, "empty-source");
        fs::write(id.source(&dist, "plumivox.exe"), b"").unwrap();
        let store = Store {
            endpoint: "http://127.0.0.1:9/".into(),
            user: "fake-access:fake-secret".into(),
        };
        assert_eq!(
            error_text(transfer_from(&id, &store, None, &dist)),
            "配布成果物が通常ファイルではないかサイズが不正です"
        );
    }

    #[test]
    fn upload_rejects_a_source_that_is_a_directory() {
        let (id, _, files) = fixture();
        let dist = put_source_files(&id, &files, "directory-source");
        fs::remove_file(id.source(&dist, "plumivox.exe")).unwrap();
        fs::create_dir(id.source(&dist, "plumivox.exe")).unwrap();
        let store = Store {
            endpoint: "http://127.0.0.1:9/".into(),
            user: "fake-access:fake-secret".into(),
        };
        assert_eq!(
            error_text(transfer_from(&id, &store, None, &dist)),
            "配布成果物が通常ファイルではないかサイズが不正です"
        );
    }

    #[test]
    fn download_rejects_a_file_whose_size_differs_from_the_manifest() {
        let (id, m, files) = fixture();
        let (store, handle) = server(vec![
            ("200 OK", m),
            ("200 OK", files[0].clone()),
            ("200 OK", b"short".to_vec()),
        ]);
        let temporary = directory("size-mismatch");
        assert_eq!(
            error_text(transfer(&id, &store, Some(&temporary.join("new")))),
            "成果物のサイズまたはSHA256が一致しません"
        );
        handle.join().unwrap();
    }
    #[test]
    fn corrupted_download_never_creates_output() {
        let (id, m, _) = fixture();
        let (store, handle) = server(vec![("200 OK", m), ("200 OK", b"corruption".to_vec())]);
        let temporary = directory("corrupt");
        let output = temporary.join("new");
        assert_eq!(
            error_text(transfer(&id, &store, Some(&output))),
            "成果物のサイズまたはSHA256が一致しません"
        );
        assert!(!output.exists());
        handle.join().unwrap();
    }
    mod manifest_of {
        use super::*;

        const BAD_FILE: &str = "manifestに未知または不正なファイルがあります";
        const BAD_IDENTITY: &str = "manifestのidentityまたはschemaが一致しません";
        const BAD_FORM: &str = "manifestの形式が不正です";

        fn value() -> serde_json::Value {
            serde_json::from_slice(&fixture().1).unwrap()
        }
        fn check(value: &serde_json::Value) -> Result<Manifest> {
            manifest(&serde_json::to_vec(value).unwrap(), &identity())
        }

        #[test]
        fn a_valid_manifest_keeps_both_entries() {
            let (id, m, files) = fixture();
            let parsed = manifest(&m, &id).unwrap();
            assert_eq!(
                parsed
                    .files
                    .iter()
                    .map(|entry| (entry.name.as_str(), entry.size))
                    .collect::<Vec<_>>(),
                [
                    ("plumivox.exe", files[0].len() as u64),
                    ("THIRD-PARTY-LICENSES.txt", files[1].len() as u64)
                ]
            );
        }

        #[test]
        fn a_parent_reference_name_is_rejected() {
            let mut v = value();
            v["files"][0]["name"] = "../plumivox.exe".into();
            assert_eq!(error_text(check(&v)), BAD_FILE);
        }

        #[test]
        fn an_absolute_name_is_rejected() {
            let mut v = value();
            v["files"][0]["name"] = "/plumivox.exe".into();
            assert_eq!(error_text(check(&v)), BAD_FILE);
        }

        #[test]
        fn a_duplicated_license_entry_is_rejected() {
            let mut v = value();
            v["files"][0]["name"] = "THIRD-PARTY-LICENSES.txt".into();
            assert_eq!(error_text(check(&v)), BAD_FILE);
        }

        #[test]
        fn a_zero_size_is_rejected() {
            let mut v = value();
            v["files"][0]["size"] = 0.into();
            assert_eq!(error_text(check(&v)), BAD_FILE);
        }

        #[test]
        fn a_size_over_the_file_limit_is_rejected() {
            let mut v = value();
            v["files"][0]["size"] = (MAX_FILE as u64 + 1).into();
            assert_eq!(error_text(check(&v)), BAD_FILE);
        }

        #[test]
        fn a_short_sha256_is_rejected() {
            let mut v = value();
            v["files"][0]["sha256"] = "ab".into();
            assert_eq!(error_text(check(&v)), BAD_FILE);
        }

        #[test]
        fn an_uppercase_sha256_is_rejected() {
            let mut v = value();
            v["files"][0]["sha256"] = "A".repeat(64).into();
            assert_eq!(error_text(check(&v)), BAD_FILE);
        }

        #[test]
        fn another_run_is_rejected() {
            let (_, m, _) = fixture();
            let mut other = identity();
            other.run = "456".into();
            assert_eq!(error_text(manifest(&m, &other)), BAD_IDENTITY);
        }

        #[test]
        fn another_schema_is_rejected() {
            let mut v = value();
            v["schema"] = 2.into();
            assert_eq!(error_text(check(&v)), BAD_IDENTITY);
        }

        #[test]
        fn a_single_entry_is_rejected() {
            let mut v = value();
            v["files"].as_array_mut().unwrap().pop();
            assert_eq!(error_text(check(&v)), BAD_IDENTITY);
        }

        #[test]
        fn an_empty_object_is_rejected() {
            assert_eq!(error_text(manifest(b"{}", &identity())), BAD_FORM);
        }

        #[test]
        fn an_unknown_field_is_rejected() {
            let mut v = value();
            v["extra"] = true.into();
            assert_eq!(error_text(check(&v)), BAD_FORM);
        }

        #[test]
        fn a_body_over_the_limit_is_rejected() {
            assert_eq!(
                error_text(manifest(&vec![b' '; MAX_MANIFEST + 1], &identity())),
                "manifestが上限を超えています"
            );
        }
    }

    mod request_to {
        use super::*;

        #[test]
        fn a_redirect_is_rejected() {
            let (store, handle) = server(vec![("302 Found", vec![])]);
            assert_eq!(
                error_text(store.request("manifest.json", None, None, MAX_MANIFEST)),
                "R2転送失敗（認証・権限・接続・objectの存在を確認してください）"
            );
            handle.join().unwrap();
        }

        #[test]
        fn a_missing_object_is_rejected() {
            let (store, handle) = server(vec![("404 Not Found", vec![])]);
            assert_eq!(
                error_text(store.request("manifest.json", None, None, MAX_MANIFEST)),
                "R2転送失敗（認証・権限・接続・objectの存在を確認してください）"
            );
            handle.join().unwrap();
        }

        #[test]
        fn a_created_status_counts_as_success() {
            let (store, handle) = server(vec![("201 Created", b"ok".to_vec())]);
            assert_eq!(
                store.request("object", None, None, MAX_MANIFEST).unwrap(),
                b"ok"
            );
            handle.join().unwrap();
        }

        #[test]
        fn a_body_is_sent_with_put_and_a_conditional_header() {
            let (store, handle) = server(vec![("200 OK", vec![])]);
            store
                .request("object", None, Some(b"payload"), MAX_MANIFEST)
                .unwrap();
            let requests = handle.join().unwrap();
            let text = String::from_utf8_lossy(&requests[0]).to_lowercase();
            assert!(text.starts_with("put /object ") && text.contains("if-none-match: *"));
            assert!(requests[0].ends_with(b"payload"));
        }

        #[test]
        fn a_body_that_is_not_utf8_is_rejected_before_any_connection() {
            let store = Store {
                endpoint: "http://127.0.0.1:9/".into(),
                user: "fake-access:fake-secret".into(),
            };
            assert_eq!(
                error_text(store.request("object", None, Some(b"\xff"), MAX_MANIFEST)),
                "invalid utf-8 sequence of 1 bytes from index 0"
            );
        }

        #[test]
        fn a_response_over_the_limit_is_rejected() {
            let (store, handle) = server(vec![("200 OK", vec![b'x'; 64])]);
            assert_eq!(
                error_text(store.request("object", None, None, 8)),
                "R2応答がサイズ上限を超えています"
            );
            let _ = handle.join();
        }
    }

    mod exchange_with {
        use super::*;

        #[test]
        fn a_missing_object_returns_its_status_and_body() {
            let (store, handle) = server(vec![("404 Not Found", b"gone".to_vec())]);
            assert_eq!(
                store.exchange("object", "", MAX_MANIFEST).unwrap(),
                (404, b"gone".to_vec())
            );
            handle.join().unwrap();
        }

        #[test]
        fn an_unreachable_endpoint_is_a_transfer_failure() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let store = Store {
                endpoint: format!("http://{}/", listener.local_addr().unwrap()),
                user: "fake-access:fake-secret".into(),
            };
            drop(listener);
            assert_eq!(
                error_text(store.exchange("object", "", MAX_MANIFEST)),
                "R2転送失敗（接続を確認してください）"
            );
        }

        #[test]
        fn extra_config_lines_are_passed_to_curl() {
            let (store, handle) = server(vec![("200 OK", vec![])]);
            store
                .exchange("object", "header = \"X-Probe: 1\"\n", MAX_MANIFEST)
                .unwrap();
            let requests = handle.join().unwrap();
            assert!(
                String::from_utf8_lossy(&requests[0])
                    .to_lowercase()
                    .contains("x-probe: 1")
            );
        }
    }

    mod quote_of {
        use super::*;

        #[test]
        fn backslashes_and_quotes_are_escaped() {
            assert_eq!(quote("a\\b\"c").unwrap(), "\"a\\\\b\\\"c\"");
        }

        #[test]
        fn a_newline_is_rejected() {
            assert_eq!(
                error_text(quote("secret\nurl=evil")),
                "R2設定に制御文字は使用できません"
            );
        }
    }

    mod identity_validate {
        use super::*;

        fn error_for(edit: impl FnOnce(&mut Identity)) -> String {
            let mut id = identity();
            edit(&mut id);
            error_text(id.validate())
        }

        const BAD_COMMIT: &str = "commitは小文字40桁のGit SHAを指定してください";
        const BAD_NUMBER: &str = "run/attemptは正整数を指定してください";

        #[test]
        fn a_valid_identity_passes() {
            assert_eq!(identity().validate().ok(), Some(()));
        }

        #[test]
        fn a_path_like_commit_is_rejected() {
            assert_eq!(error_for(|id| id.commit = "../evil".into()), BAD_COMMIT);
        }

        #[test]
        fn a_commit_of_the_wrong_length_is_rejected() {
            assert_eq!(error_for(|id| id.commit = "a".repeat(39)), BAD_COMMIT);
        }

        #[test]
        fn an_uppercase_commit_is_rejected() {
            assert_eq!(error_for(|id| id.commit = "A".repeat(40)), BAD_COMMIT);
        }

        #[test]
        fn a_non_hex_commit_is_rejected() {
            assert_eq!(error_for(|id| id.commit = "g".repeat(40)), BAD_COMMIT);
        }

        #[test]
        fn a_zero_attempt_is_rejected() {
            assert_eq!(error_for(|id| id.attempt = "0".into()), BAD_NUMBER);
        }

        #[test]
        fn a_run_with_a_leading_zero_is_rejected() {
            assert_eq!(error_for(|id| id.run = "012".into()), BAD_NUMBER);
        }

        #[test]
        fn an_empty_run_is_rejected() {
            assert_eq!(error_for(|id| id.run = String::new()), BAD_NUMBER);
        }

        #[test]
        fn a_run_longer_than_20_digits_is_rejected() {
            assert_eq!(error_for(|id| id.run = "1".repeat(21)), BAD_NUMBER);
        }

        #[test]
        fn a_run_with_a_sign_is_rejected() {
            assert_eq!(error_for(|id| id.run = "+1".into()), BAD_NUMBER);
        }

        #[test]
        fn an_unknown_target_is_rejected() {
            assert_eq!(
                error_for(|id| id.target = "linux-x64".into()),
                "targetが許可された配布対象ではありません"
            );
        }
    }

    mod create_output_of {
        use super::*;

        #[test]
        fn a_new_folder_under_an_existing_parent_is_created() {
            let parent = directory("create-new");
            let (output, _leases) = create_output(&parent.join("new")).unwrap();
            assert_eq!(output, parent.join("new"));
        }

        #[test]
        fn an_existing_output_is_rejected() {
            let parent = directory("create-existing");
            let (output, _leases) = create_output(&parent.join("new")).unwrap();
            assert!(create_output(&output).is_err());
        }

        #[test]
        fn a_parent_reference_is_rejected() {
            let parent = directory("create-parent-ref");
            assert_eq!(
                error_text(create_output(&parent.join("a/../new"))),
                "出力先に親参照は使用できません"
            );
        }

        #[test]
        fn a_missing_parent_is_rejected() {
            let parent = directory("create-missing-parent");
            let error = create_output(&parent.join("absent/new")).unwrap_err();
            assert_eq!(
                error.downcast_ref::<std::io::Error>().map(|e| e.kind()),
                Some(std::io::ErrorKind::NotFound)
            );
        }

        #[test]
        fn a_parent_that_is_a_file_is_rejected() {
            let parent = directory("create-file-parent");
            fs::write(parent.join("file"), b"x").unwrap();
            assert_eq!(
                error_text(create_output(&parent.join("file/new"))),
                "出力先の親はリンクでない既存ディレクトリが必要です"
            );
        }
    }

    mod write_artifact_of {
        use super::*;

        #[test]
        fn the_bytes_are_saved() {
            let parent = directory("write-saved");
            write_artifact(&parent, "plumivox.exe", b"original").unwrap();
            assert_eq!(fs::read(parent.join("plumivox.exe")).unwrap(), b"original");
        }

        #[test]
        fn an_existing_file_is_rejected() {
            let parent = directory("write-existing");
            write_artifact(&parent, "plumivox.exe", b"original").unwrap();
            let error = write_artifact(&parent, "plumivox.exe", b"replacement").unwrap_err();
            #[cfg(windows)]
            assert_eq!(
                error.to_string(),
                "本人限定の新規成果物を作成できません（既存ファイルは使用できません）"
            );
            #[cfg(not(windows))]
            assert_eq!(
                error.downcast_ref::<std::io::Error>().map(|e| e.kind()),
                Some(std::io::ErrorKind::AlreadyExists)
            );
        }

        #[test]
        fn an_existing_file_keeps_its_bytes() {
            let parent = directory("write-keeps");
            write_artifact(&parent, "plumivox.exe", b"original").unwrap();
            let _ = write_artifact(&parent, "plumivox.exe", b"replacement");
            assert_eq!(fs::read(parent.join("plumivox.exe")).unwrap(), b"original");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_output_and_parent_are_held_against_rename() {
        let parent = directory("directory-lease");
        let (output, leases) = create_output(&parent.join("new")).unwrap();
        assert!(fs::rename(&output, parent.join("moved")).is_err());
        assert!(fs::rename(&parent, parent.with_extension("moved")).is_err());
        drop(leases);
        fs::rename(&output, parent.join("moved")).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_shared_parent_stays_unchanged_and_artifacts_are_private() {
        let root = directory("shared-acl");
        let parent = root.join("shared");
        windows_private::shared_parent(&parent).unwrap();
        let parent_handle = lease_directory(&parent).unwrap();
        let before = windows_private::security_text(&parent_handle).unwrap();
        assert!(before.contains("WD"), "fixture must grant Everyone access");
        let (output, leases) = create_output(&parent.join("private")).unwrap();
        let output_handle = leases.last().unwrap();
        windows_private::validate(output_handle, true).unwrap();
        assert!(
            !windows_private::security_text(output_handle)
                .unwrap()
                .contains("WD")
        );
        let data = b"verified artifact bytes";
        write_artifact(&output, "plumivox.exe", data).unwrap();
        let file = fs::File::open(output.join("plumivox.exe")).unwrap();
        // 作成時の本人限定・継承保護ACLに、共有親のEveryone許可が入らないことを確認する。
        windows_private::validate(&file, true).unwrap();
        assert!(
            !windows_private::security_text(&file)
                .unwrap()
                .contains("WD")
        );
        assert_eq!(
            digest(&fs::read(output.join("plumivox.exe")).unwrap()),
            digest(data)
        );
        assert_eq!(
            windows_private::security_text(&parent_handle).unwrap(),
            before
        );
        // 拒否時も既存dirのACLを修復・変更しない。
        assert!(create_output(&parent).is_err());
        assert_eq!(
            windows_private::security_text(&parent_handle).unwrap(),
            before
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_private_directory_and_fd_permissions_reject_link_substitution() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let parent = directory("unix-output");
        let (output, _leases) = create_output(&parent.join("new")).unwrap();
        assert_eq!(fs::metadata(&output).unwrap().mode() & 0o777, 0o700);
        symlink(&output, parent.join("linked")).unwrap();
        assert!(create_output(&parent.join("linked/child")).is_err());
        let victim = parent.join("victim");
        fs::write(&victim, b"keep private").unwrap();
        fs::set_permissions(&victim, fs::Permissions::from_mode(0o600)).unwrap();
        let original = output.join("plumivox");
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&original)
            .unwrap();
        let moved = output.join("held-file");
        fs::rename(&original, &moved).unwrap();
        symlink(&victim, &original).unwrap();
        set_executable(&file).unwrap();
        assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o755);
        assert_eq!(fs::metadata(&victim).unwrap().mode() & 0o777, 0o600);
    }

    #[test]
    fn chunked_response_is_bounded_and_curl_is_reaped() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let store = Store {
            endpoint: format!("http://{}/", listener.local_addr().unwrap()),
            user: "fake-access:fake-secret".into(),
        };
        let server = thread::spawn(move || {
            let start = Instant::now();
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < Duration::from_secs(10) =>
                    {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(e) => panic!("fixture accept: {e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut headers = Vec::new();
            while !headers.ends_with(b"\r\n\r\n") {
                let mut b = [0];
                socket.read_exact(&mut b).unwrap();
                headers.push(b[0]);
            }
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
            // 終端chunkを送らず、curl終了によって接続が閉じることを確認する。
            socket.write_all(b"10000\r\n").unwrap();
            let _ = socket.write_all(&[b'x'; 65536]);
            let _ = socket.write_all(b"\r\n");
            let mut byte = [0];
            match socket.read(&mut byte) {
                Ok(0) => (),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
                    ) => {}
                other => panic!("curl connection was not closed: {other:?}"),
            }
        });
        let start = Instant::now();
        let error = store.request("chunked", None, None, 32).unwrap_err();
        assert_eq!(error.to_string(), "R2応答がサイズ上限を超えています");
        assert!(start.elapsed() < Duration::from_secs(10));
        server.join().unwrap();
    }
}
