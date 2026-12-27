#[path = "windows_junction.rs"]
mod windows_junction;
use super::*;
use std::{
    io::{Read, Write},
    os::windows::io::{AsRawHandle, BorrowedHandle},
    sync::mpsc,
    time::Instant,
};
use windows_junction::directory_junction;

fn acl(path: &Path, broad: bool) -> Result<()> {
    use std::{
        os::windows::ffi::OsStrExt,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree},
        Security::{Authorization::*, *},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    ensure!(
        !fs::symlink_metadata(path)?.file_type().is_symlink(),
        "ACL fixture must not follow links"
    );
    let directory = fs::metadata(path)?.is_dir();
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let mut token = null_mut();
        ensure!(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) != 0);
        let mut required = 0;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut required);
        let mut user = vec![0u8; required as usize];
        let result = GetTokenInformation(
            token,
            TokenUser,
            user.as_mut_ptr().cast(),
            required,
            &mut required,
        );
        CloseHandle(token);
        ensure!(result != 0);
        let sid = (*(user.as_ptr().cast::<TOKEN_USER>())).User.Sid;
        let mut owner = null_mut();
        let mut original = null_mut();
        ensure!(
            GetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut original
            ) == 0
        );
        let owned = EqualSid(owner, sid) != 0;
        LocalFree(original);
        ensure!(owned, "ACL fixture must belong to current user");
        let mut sid_text = null_mut();
        ensure!(ConvertSidToStringSidW(sid, &mut sid_text) != 0);
        let mut len = 0;
        while *sid_text.add(len) != 0 {
            len += 1;
        }
        let sid_string = String::from_utf16(std::slice::from_raw_parts(sid_text, len))?;
        LocalFree(sid_text.cast());
        let sddl = format!(
            "D:P(A;OICI;FA;;;{sid_string}){}",
            if broad {
                if directory {
                    "(A;OICI;FR;;;WD)"
                } else {
                    "(A;;FR;;;WD)"
                }
            } else {
                ""
            }
        );
        let sddl: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
        let mut descriptor = null_mut();
        ensure!(
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                null_mut()
            ) != 0
        );
        let mut present = 0;
        let mut defaulted = 0;
        let mut dacl = null_mut();
        let got = GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted);
        let status = if got != 0 && present != 0 {
            SetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                dacl,
                null(),
            )
        } else {
            1
        };
        LocalFree(descriptor);
        ensure!(status == 0, "Cannot set fixture ACL");
    }
    Ok(())
}
fn write_private(path: &Path, value: &Value) -> Result<()> {
    fs::write(path, serde_json::to_vec(value)?)?;
    acl(path, false)
}
fn assert_inherited_public_read(path: &Path) -> Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{Authorization::*, *},
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let mut descriptor = null_mut();
        let mut dacl = null_mut();
        ensure!(
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut descriptor
            ) == 0
        );
        let mut everyone = null_mut();
        let text: Vec<u16> = "S-1-1-0".encode_utf16().chain([0]).collect();
        if ConvertStringSidToSidW(text.as_ptr(), &mut everyone) == 0 {
            LocalFree(descriptor);
            anyhow::bail!("Cannot construct Everyone SID");
        }
        let found = if dacl.is_null() {
            false
        } else {
            (0..(*dacl).AceCount).any(|index| {
                let mut raw = null_mut();
                if GetAce(dacl, index as u32, &mut raw) == 0 {
                    return false;
                }
                let ace = &*(raw.cast::<ACCESS_ALLOWED_ACE>());
                ace.Header.AceType == 0
                    && ace.Header.AceFlags & 0x10 != 0
                    && ace.Mask & 1 != 0
                    && EqualSid((&ace.SidStart as *const u32).cast_mut().cast(), everyone) != 0
            })
        };
        LocalFree(everyone);
        LocalFree(descriptor);
        ensure!(
            found,
            "Fixture child must actually inherit Everyone read access"
        );
    }
    Ok(())
}
fn assert_private_acl(path: &Path) -> Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree},
        Security::{Authorization::*, *},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let mut token = null_mut();
        ensure!(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) != 0);
        let mut required = 0;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut required);
        let mut user = vec![0u8; required as usize];
        let result = GetTokenInformation(
            token,
            TokenUser,
            user.as_mut_ptr().cast(),
            required,
            &mut required,
        );
        CloseHandle(token);
        ensure!(result != 0);
        let sid = (*(user.as_ptr().cast::<TOKEN_USER>())).User.Sid;
        let mut owner = null_mut();
        let mut dacl = null_mut();
        let mut descriptor = null_mut();
        ensure!(
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut descriptor
            ) == 0
        );
        // 設定関数は呼ばず、製品が作った実ACLを独立に読む。
        let valid = (|| -> bool {
            if EqualSid(owner, sid) == 0 || dacl.is_null() || (*dacl).AceCount != 1 {
                return false;
            }
            let mut control = 0;
            let mut revision = 0;
            if GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) == 0
                || control & SE_DACL_PROTECTED == 0
            {
                return false;
            }
            let mut ace = null_mut();
            if GetAce(dacl, 0, &mut ace) == 0 {
                return false;
            }
            let allowed = &*(ace.cast::<ACCESS_ALLOWED_ACE>());
            allowed.Header.AceType == 0
                && allowed.Header.AceFlags & 0x10 == 0
                && allowed.Mask & 0x1f01ff == 0x1f01ff
                && EqualSid((&allowed.SidStart as *const u32).cast_mut().cast(), sid) != 0
        })();
        LocalFree(descriptor);
        ensure!(
            valid,
            "Generated path is not protected with a single explicit current-user full-access ACE: {}",
            path.display()
        );
    }
    Ok(())
}

// 専用fixtureだけがコンソールを割り当てる。本番の端末入力を差し替えない。
#[repr(C)]
struct KeyEvent {
    down: i32,
    repeat: u16,
    virtual_key: u16,
    scan: u16,
    unicode: u16,
    control: u32,
}
#[repr(C)]
struct InputRecord {
    kind: u16,
    padding: u16,
    event: KeyEvent,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Coord {
    x: i16,
    y: i16,
}
#[repr(C)]
#[derive(Default)]
struct ConsoleInfo {
    size: Coord,
    cursor: Coord,
    attributes: u16,
    window: [i16; 4],
    maximum: Coord,
}
#[repr(C)]
#[derive(Default)]
struct JobBasic {
    process_time: i64,
    job_time: i64,
    flags: u32,
    minimum: usize,
    maximum: usize,
    active: u32,
    affinity: usize,
    priority: u32,
    scheduling: u32,
}
#[repr(C)]
#[derive(Default)]
struct JobLimits {
    basic: JobBasic,
    io: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peak_process: usize,
    peak_job: usize,
}
struct FixtureJob(*mut std::ffi::c_void);
impl Drop for FixtureJob {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
struct ConsoleCodePage(u32);
impl Drop for ConsoleCodePage {
    fn drop(&mut self) {
        unsafe {
            SetConsoleOutputCP(self.0);
        }
    }
}
// 専用コンソールが窓を持たないことを確かめるために使う（入力は WriteConsoleInputW で窓に依存せず与える）。
#[link(name = "user32")]
unsafe extern "system" {
    fn IsWindowVisible(window: *mut std::ffi::c_void) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetConsoleWindow() -> *mut std::ffi::c_void;
    fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
    fn GetStdHandle(kind: u32) -> *mut std::ffi::c_void;
    fn GetConsoleOutputCP() -> u32;
    fn SetConsoleOutputCP(code_page: u32) -> i32;
    fn MultiByteToWideChar(
        code_page: u32,
        flags: u32,
        input: *const u8,
        input_length: i32,
        output: *mut u16,
        output_length: i32,
    ) -> i32;
    fn GetShortPathNameW(long: *const u16, short: *mut u16, length: u32) -> u32;
    fn GetConsoleMode(handle: *mut std::ffi::c_void, mode: *mut u32) -> i32;
    fn GetConsoleScreenBufferInfo(handle: *mut std::ffi::c_void, info: *mut ConsoleInfo) -> i32;
    fn ReadConsoleOutputCharacterW(
        handle: *mut std::ffi::c_void,
        buffer: *mut u16,
        length: u32,
        origin: Coord,
        read: *mut u32,
    ) -> i32;
    fn CreateJobObjectW(
        attributes: *const std::ffi::c_void,
        name: *const u16,
    ) -> *mut std::ffi::c_void;
    fn SetInformationJobObject(
        job: *mut std::ffi::c_void,
        class: i32,
        info: *const std::ffi::c_void,
        length: u32,
    ) -> i32;
    fn AssignProcessToJobObject(job: *mut std::ffi::c_void, process: *mut std::ffi::c_void) -> i32;
    fn WriteConsoleInputW(
        handle: *mut std::ffi::c_void,
        records: *const InputRecord,
        length: u32,
        written: *mut u32,
    ) -> i32;
    fn SetConsoleCtrlHandler(
        handler: Option<unsafe extern "system" fn(u32) -> i32>,
        add: i32,
    ) -> i32;
}
unsafe extern "system" fn fixture_ctrl_handler(event: u32) -> i32 {
    i32::from(event == 0)
}
struct FixtureCtrlHandler;
impl Drop for FixtureCtrlHandler {
    fn drop(&mut self) {
        unsafe {
            SetConsoleCtrlHandler(Some(fixture_ctrl_handler), 0);
        }
    }
}

fn fixture_job(process: *mut std::ffi::c_void) -> Result<FixtureJob> {
    let job = FixtureJob(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) });
    ensure!(!job.0.is_null(), "Cannot create fixture process job");
    let mut limits = JobLimits::default();
    limits.basic.flags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    ensure!(
        unsafe {
            SetInformationJobObject(
                job.0,
                9,
                (&limits as *const JobLimits).cast(),
                std::mem::size_of::<JobLimits>() as u32,
            )
        } != 0,
        "Cannot configure fixture process cleanup"
    );
    ensure!(
        unsafe { AssignProcessToJobObject(job.0, process) } != 0,
        "Cannot assign fixture process job"
    );
    Ok(job)
}

struct SetupChild(std::process::Child);
impl Drop for SetupChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn wait_until(
    child: &mut std::process::Child,
    deadline: Instant,
) -> Result<std::process::ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        ensure!(
            Instant::now() < deadline,
            "Setup process did not exit before deadline"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn bounded_output(command: &mut std::process::Command) -> Result<std::process::Output> {
    let mut child = SetupChild(
        command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?,
    );
    let status = wait_until(&mut child.0, Instant::now() + Duration::from_secs(5))?;
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    child.0.stdout.take().unwrap().read_to_end(&mut stdout)?;
    child.0.stderr.take().unwrap().read_to_end(&mut stderr)?;
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

fn console_input() -> Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    Ok(fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(3)
        .open("CONIN$")?)
}
fn utf8_interpreted_as_cp932(value: &str) -> Option<String> {
    let length = unsafe {
        MultiByteToWideChar(
            932,
            0,
            value.as_ptr(),
            value.len() as i32,
            std::ptr::null_mut(),
            0,
        )
    };
    if length <= 0 {
        return None;
    }
    let mut output = vec![0u16; length as usize];
    if unsafe {
        MultiByteToWideChar(
            932,
            0,
            value.as_ptr(),
            value.len() as i32,
            output.as_mut_ptr(),
            length,
        )
    } != length
    {
        return None;
    }
    String::from_utf16(&output).ok()
}
fn console_text(console: &fs::File) -> Result<String> {
    let mut info = ConsoleInfo::default();
    ensure!(
        unsafe { GetConsoleScreenBufferInfo(console.as_raw_handle(), &mut info) } != 0,
        "Cannot inspect fixture console output"
    );
    let length = (i32::from(info.cursor.y) * i32::from(info.size.x) + i32::from(info.cursor.x))
        .max(0) as u32;
    ensure!(
        length <= 1024 * 1024,
        "Fixture console output exceeded limit"
    );
    if length == 0 {
        return Ok(String::new());
    }
    let mut buffer = vec![0u16; length as usize];
    let mut read = 0;
    ensure!(
        unsafe {
            ReadConsoleOutputCharacterW(
                console.as_raw_handle(),
                buffer.as_mut_ptr(),
                length,
                Coord::default(),
                &mut read,
            )
        } != 0,
        "Cannot read fixture console output"
    );
    Ok(String::from_utf16_lossy(&buffer[..read as usize]))
}
fn send_console(console: &fs::File, value: &str, secret: bool, submit: bool) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut mode = 0;
        ensure!(unsafe { GetConsoleMode(console.as_raw_handle(), &mut mode) } != 0);
        if (mode & 4 == 0) == secret {
            break;
        }
        ensure!(
            Instant::now() < deadline,
            "Console echo mode did not match input secrecy"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let records: Vec<_> = value
        .encode_utf16()
        .chain(submit.then_some(13))
        .map(|unicode| InputRecord {
            kind: 1,
            padding: 0,
            event: KeyEvent {
                down: 1,
                repeat: 1,
                virtual_key: if unicode == 13 { 13 } else { 0 },
                scan: 0,
                unicode,
                control: 0,
            },
        })
        .collect();
    let mut written = 0;
    ensure!(
        unsafe {
            WriteConsoleInputW(
                console.as_raw_handle(),
                records.as_ptr(),
                records.len() as u32,
                &mut written,
            )
        } != 0
            && written as usize == records.len()
    );
    Ok(())
}

/// fixture が持つコンソールが「窓を持たない専用コンソール」であることを確かめる。
/// `terminal()` は fixture を CREATE_NO_WINDOW で起動するため、fixture は窓の無い専用コンソールを
/// 持つ前提になる（ここで AllocConsole で見えるコンソールを作ってはならない。作成直後に窓が一瞬でも
/// 表示され、フォーカスを奪って本人のキー入力が入力バッファへ流れ込み、本人の画面も塞ぐため）。
/// 前提が崩れていれば、入力を送る前にここで失敗させる:
/// - 窓があるなら見えていないこと（通常は GetConsoleWindow が NULL）。
/// - このコンソールに接続しているプロセスが fixture 自身だけであること
///   （親・テストランナーのコンソールを共有していると、Ctrl+C の合成イベントが親へ届き、入力も奪い合う）。
fn verify_private_console() -> Result<()> {
    let window = unsafe { GetConsoleWindow() };
    ensure!(
        window.is_null() || unsafe { IsWindowVisible(window) } == 0,
        "The fixture console has a visible window; refusing to send input"
    );
    let mut attached = [0u32; 8];
    let count = unsafe { GetConsoleProcessList(attached.as_mut_ptr(), attached.len() as u32) };
    ensure!(
        count == 1,
        "The fixture console is not private to the fixture (attached processes: {count}); refusing to send input"
    );
    Ok(())
}

#[test]
#[ignore = "Dedicated subprocess fixture, invoked explicitly by the setup suite"]
fn terminal_fixture() -> Result<()> {
    assert!(
        std::env::var_os("PLUMIVOX_WINDOWS_TERMINAL_FIXTURE").is_some(),
        "PLUMIVOX_WINDOWS_TERMINAL_FIXTURE is not set; this fixture is started by the setup suite"
    );
    let request: Value = serde_json::from_reader(std::io::stdin())?;
    // 結果は親が受ける元のpipe（標準出力）へ返す。
    let output_handle = unsafe { GetStdHandle((-11i32) as u32) };
    ensure!(
        !output_handle.is_null() && output_handle as isize != -1,
        "Missing fixture output pipe"
    );
    let mut result_output =
        fs::File::from(unsafe { BorrowedHandle::borrow_raw(output_handle) }.try_clone_to_owned()?);
    // 親(`terminal()`)が CREATE_NO_WINDOW で起動しているので、fixture は窓を持たない専用コンソールを持つ。
    // AllocConsole/FreeConsole で見えるコンソールを作らない。以後の入力はすべて
    // WriteConsoleInputW（窓・フォーカスに依存しない）で与える。前提が崩れていれば入力前に失敗させる。
    verify_private_console()?;
    // fixture自身だけは制御イベントを受け流す。子にはこのcallbackは継承されない。
    ensure!(
        unsafe { SetConsoleCtrlHandler(Some(fixture_ctrl_handler), 1) } != 0,
        "Cannot protect dedicated fixture from its synthetic control event"
    );
    let _ctrl_handler = FixtureCtrlHandler;
    // 起動元（CIのrunnerなど）がCtrl+Cの無視を設定していると、その状態は子プロセスへ継承され、
    // GenerateConsoleCtrlEventが本体のhandlerへ届かない。通常のCtrl+C処理へ戻してから子を起動する。
    ensure!(
        unsafe { SetConsoleCtrlHandler(None, 0) } != 0,
        "Cannot restore normal Ctrl+C processing for the setup child"
    );
    let original_code_page = unsafe { GetConsoleOutputCP() };
    ensure!(
        original_code_page != 0,
        "Cannot inspect fixture console output code page"
    );
    let code_page_guard = ConsoleCodePage(original_code_page);
    if let Some(code_page) = request["console_output_cp"].as_u64() {
        ensure!(
            unsafe { SetConsoleOutputCP(code_page as u32) } != 0,
            "Cannot configure fixture console output code page"
        );
        ensure!(
            unsafe { GetConsoleOutputCP() } == code_page as u32,
            "Fixture console did not use requested code page"
        );
    }
    let setup_code_page = unsafe { GetConsoleOutputCP() };
    let console = console_input()?;
    let mut initial_mode = 0;
    ensure!(
        unsafe { GetConsoleMode(console.as_raw_handle(), &mut initial_mode) } != 0
            && initial_mode & 4 != 0,
        "Fixture console must initially echo normal input"
    );
    let console_output = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("CONOUT$")?;
    let mut command = std::process::Command::new(request["binary"].as_str().unwrap());
    command.args(
        request["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap()),
    );
    for name in [
        "PLUMIVOX_SECRETS_FILE",
        "PLUMIVOX_DEFAULT_ACCOUNT",
        "PLUMIVOX_STATE_DIR",
        "PLUMIVOX_TEST_HOOKS",
        "PLUMIVOX_WINDOWS_TERMINAL_FIXTURE",
    ] {
        command.env_remove(name);
    }
    // 質問文を日本語の期待値で照合するため、表示言語を固定する（OS・CI の言語に依存させない）。
    // request["env"] で別の言語を指定したケースはそちらが優先される。
    command.env("PLUMIVOX_LANGUAGE", "ja");
    for (name, value) in request["env"].as_object().unwrap() {
        command.env(name, value.as_str().unwrap());
    }
    // 製品の起動には CREATE_NO_WINDOW を付けない（付けると別のコンソールになり、CONIN$への入力・
    // Ctrl+Cの合成イベントが製品へ届かない）。fixture の窓の無い専用コンソールを継承するので、窓は出ない。
    // 同じ理由で、下の bounded_output の子（busy_at）も継承に任せる。
    command
        .stdin(Stdio::from(console.try_clone()?))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = SetupChild(command.spawn()?);
    let (tx, rx) = mpsc::channel();
    for mut source in [
        Box::new(child.0.stdout.take().unwrap()) as Box<dyn Read + Send>,
        Box::new(child.0.stderr.take().unwrap()),
    ] {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut bytes = [0; 4096];
            while let Ok(n) = source.read(&mut bytes) {
                if n == 0 {
                    break;
                }
                if tx.send(bytes[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    let answers = request["answers"].as_array().unwrap();
    let mut answered = 0;
    let mut transcript = Vec::new();
    let mut pending = Vec::new();
    let mut previous_screen = String::new();
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        if Instant::now() >= deadline {
            let mut mode = 0;
            let mode_ok = unsafe { GetConsoleMode(console.as_raw_handle(), &mut mode) } != 0;
            let expected = answers
                .get(answered)
                .and_then(|row| row[0].as_str())
                .unwrap_or("<process exit>");
            let correct_prompt = previous_screen.contains(expected);
            let cp932_mojibake = utf8_interpreted_as_cp932(expected)
                .is_some_and(|value| previous_screen.contains(&value));
            anyhow::bail!(
                "Native terminal setup timed out: answered={answered}/{}, expected_prompt={expected:?}, child_status={:?}, input_mode={mode_ok}:{mode}, output_code_page={}, pipe_and_console_bytes={}, screen_bytes={}, expected_prompt_in_screen={correct_prompt}, utf8_as_cp932_prompt_in_screen={cp932_mojibake}",
                answers.len(),
                child.0.try_wait()?,
                unsafe { GetConsoleOutputCP() },
                transcript.len(),
                previous_screen.len()
            );
        }
        let disconnected = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(bytes) => {
                transcript.extend_from_slice(&bytes);
                pending.extend_from_slice(&bytes);
                false
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => true,
            Err(mpsc::RecvTimeoutError::Timeout) => false,
        };
        // 質問の文言は標準出力のpipeと専用コンソールの画面の両方で観測する（コードページ変換後の表示も確かめるため）。
        let screen = console_text(&console_output)?;
        let fresh = screen.strip_prefix(&previous_screen).unwrap_or(&screen);
        transcript.extend_from_slice(fresh.as_bytes());
        pending.extend_from_slice(fresh.as_bytes());
        previous_screen = screen;
        ensure!(
            transcript.len() < 1024 * 1024,
            "Terminal output exceeded limit"
        );
        if disconnected {
            break;
        }
        while let Some(row) = answers.get(answered) {
            let prompt = row[0].as_str().unwrap().as_bytes();
            let Some(at) = pending.windows(prompt.len()).position(|s| s == prompt) else {
                break;
            };
            pending.drain(..at + prompt.len());
            if request["mutate_at"].as_u64() == Some(answered as u64) {
                fs::write(
                    request["mutate_path"].as_str().unwrap(),
                    request["mutate_value"].as_str().unwrap(),
                )?;
            }
            if request["busy_at"].as_u64() == Some(answered as u64) {
                let busy_args = request.get("busy_args").unwrap_or(&request["args"]);
                let args: Vec<_> = busy_args
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap())
                    .collect();
                let out = bounded_output(
                    std::process::Command::new(request["binary"].as_str().unwrap())
                        .args(args)
                        .stdin(Stdio::null()),
                )?;
                ensure!(
                    !out.status.success() && text(&out).contains("SETUP_BUSY"),
                    "Concurrent setup was not rejected"
                );
            }
            let value = row[1].as_str().unwrap();
            send_console(&console, value, row[2] == true, true)?;
            answered += 1;
        }
    }
    let status = wait_until(&mut child.0, deadline)?;
    let mut final_mode = 0;
    ensure!(
        unsafe { GetConsoleMode(console.as_raw_handle(), &mut final_mode) } != 0
            && final_mode == initial_mode,
        "Setup did not restore console input mode"
    );
    ensure!(
        unsafe { GetConsoleOutputCP() } == setup_code_page,
        "Setup changed the console output code page"
    );
    let output = String::from_utf8_lossy(&transcript);
    for value in request["secrets"].as_array().unwrap() {
        ensure!(
            !output.contains(value.as_str().unwrap()),
            "Terminal echoed secret input"
        );
    }
    drop(code_page_guard);
    ensure!(
        unsafe { GetConsoleOutputCP() } == original_code_page,
        "Fixture did not restore the original console output code page"
    );
    writeln!(
        result_output,
        "PLUMIVOX_RESULT={}",
        json!({"output":output,"answered":answered,"code":status.code(),"setupCodePage":setup_code_page,"restoredCodePage":original_code_page,"inputModeRestored":true})
    )?;
    Ok(())
}

async fn terminal(mut request: Value) -> Result<Value> {
    request["binary"] = json!(binary());
    let mut command = tokio::process::Command::new(std::env::current_exe()?);
    clean(&mut command);
    command
        .args([
            "--exact",
            "windows::terminal_fixture",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("PLUMIVOX_WINDOWS_TERMINAL_FIXTURE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // CREATE_NO_WINDOW: fixture は窓を持たない専用コンソール（親のコンソールとは別）を得る。
    // CONIN$/CONOUT$・WriteConsoleInputW・コンソールモード・コードページ・GenerateConsoleCtrlEvent は
    // この専用コンソール内だけで成り立つ。見えるコンソールを作らないので、本人の画面に窓は出ない。
    // 専用コンソールを持たせたいときは AllocConsole ではなくこのフラグを使う（AGENTS.md参照）。
    command.creation_flags(0x0800_0000);
    let mut child = command.spawn()?;
    // request受信までfixtureは製品を起動しない。先にJobへ所属させ、timeout時も全子孫を回収する。
    let _job = fixture_job(
        child
            .raw_handle()
            .context("Missing fixture process handle")?,
    )?;
    use tokio::io::AsyncWriteExt;
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(&serde_json::to_vec(&request)?).await?;
    drop(stdin);
    let out = tokio::time::timeout(Duration::from_secs(35), child.wait_with_output()).await??;
    ensure!(
        out.status.success(),
        "Console fixture failed: {}",
        text(&out)
    );
    let output = text(&out);
    let row = output
        .lines()
        .find_map(|line| line.find("PLUMIVOX_RESULT=").map(|i| &line[i + 16..]))
        .context("Missing console fixture result")?;
    Ok(serde_json::from_str(row)?)
}

/// 既定の質問の順序: 設定名（`--account` が無いとき）、Xユーザー名、今ログインするか。
/// 秘密値（パスワード・確認コード・APIキー）の質問は無い。
fn answers(login: &str) -> Value {
    json!([
        ["アカウント設定名 [main]: ", "", false],
        ["Xユーザー名 (@なし): ", "example_user", false],
        [
            "今Chromeを開いてXにログインしますか? (y/n) [y]: ",
            login,
            false
        ]
    ])
}
/// 旧 API・VPS・秘密値の質問（日本語）。1つでも出たら失敗にする。
const REMOVED_PROMPTS: [&str; 8] = [
    "APIキー",
    "Xパスワード",
    "Xログインメール",
    "2FA",
    "VPSホスト",
    "SSHユーザー",
    "指紋",
    "プロキシパスワード",
];
fn assert_no_removed_prompts(output: &str) -> Result<()> {
    for word in REMOVED_PROMPTS {
        ensure!(
            !output.contains(word),
            "A removed credential or VPS prompt was shown: {word}"
        );
    }
    Ok(())
}
/// `x_accounts` だけに書かれ、旧 `twitterapi_io` の節と共有中継の設定は作られないこと。
fn assert_registered_settings(doc: &Value) -> Result<()> {
    ensure!(
        doc["x_accounts"]["main"] == json!({"user_name":"example_user"}),
        "Saved main account does not match wizard input"
    );
    ensure!(
        doc.get("plumivox").is_none(),
        "Setup wrote a managed proxy section"
    );
    Ok(())
}

async fn cli(
    args: &[String],
    env: &[(String, String)],
    expected: i32,
    secrets: &[String],
) -> Result<String> {
    let mut all = vec!["--setup".into()];
    all.extend_from_slice(args);
    let out = execute(&binary(), &all, env).await?;
    let output = text(&out);
    no_leak(&output, secrets)?;
    ensure!(
        out.status.code() == Some(expected),
        "Native setup unexpected result: {output}"
    );
    Ok(output)
}

fn short_alias(path: &Path) -> Result<Option<PathBuf>> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let required = unsafe { GetShortPathNameW(wide.as_ptr(), std::ptr::null_mut(), 0) };
    // 長い名前のまま返るNTFS設定でも、API失敗でも短縮名の検証済みとは扱わない。
    if required == 0 {
        return Ok(None);
    }
    let mut buffer = vec![0u16; required as usize];
    let length = unsafe { GetShortPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), required) };
    ensure!(
        length > 0 && length < required,
        "Short path changed while reading fixture alias"
    );
    let alias = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..length as usize]));
    if alias
        .file_name()
        .unwrap()
        .to_string_lossy()
        .eq_ignore_ascii_case(&path.file_name().unwrap().to_string_lossy())
    {
        return Ok(None);
    }
    ensure!(
        fs::canonicalize(&alias)? == fs::canonicalize(path)?,
        "Short alias must identify fixture directory"
    );
    Ok(Some(alias))
}

pub async fn run(suite: &mut Suite) -> Result<()> {
    // 旧 API キー（旧 `twitterapi_io` の節にだけ入れる値）。新しい設定・出力へ写されないことを確かめる。
    let secrets = ["legacy-api-secret"].map(String::from).to_vec();
    for secret in &secrets {
        suite.add_secret(secret.clone());
    }
    // 広い本人所有parentから作成し、親の狭いACLの継承だけで合格させない。
    let wide_parent = suite.output().join("broad-owned-parent");
    fs::create_dir(&wide_parent)?;
    acl(&wide_parent, true)?;
    let settings = wide_parent.join("native-settings.json");
    // 偽 Chrome（本物の Chrome・X には触れない）と、ケースごとに分けた隔離の状態フォルダー。
    // 状態フォルダーを渡さないと、本物の `%LOCALAPPDATA%\Kagayoi\Plumivox\browser` にプロファイルを作ってしまう。
    let fake_chrome = env!("CARGO_BIN_EXE_plumivox-fake-chrome");
    let output_root = suite.output().to_path_buf();
    let state_of = |tag: &str| output_root.join(format!("state-{tag}"));
    let env_of = |state: &Path| -> Vec<(String, String)> {
        vec![
            ("PLUMIVOX_STATE_DIR".into(), state.display().to_string()),
            ("PLUMIVOX_BROWSER_TEST_CHROME".into(), fake_chrome.into()),
        ]
    };
    let env_json = |state: &Path, extra: &[(&str, &str)]| -> Value {
        let mut map = serde_json::Map::new();
        for (name, value) in env_of(state) {
            map.insert(name, json!(value));
        }
        for (name, value) in extra {
            map.insert((*name).into(), json!(value));
        }
        Value::Object(map)
    };
    // PLUMIVOX_SETUP_CASES（カンマ区切りのケース名）を指定すると、そのケースと前提の設定作成だけを実行する
    // （専用コンソールを使うケースを単独で確かめる用。未設定なら全件。全件検証では未設定にする）。
    let only: Option<Vec<String>> = std::env::var("PLUMIVOX_SETUP_CASES")
        .ok()
        .filter(|value| !value.is_empty())
        .map(|value| value.split(',').map(str::to_owned).collect());
    macro_rules! case {($name:expr,$body:block)=>{{
        let name: &str = $name;
        let selected = only.as_ref().is_none_or(|names| {
            name == "native-wizard-writes-x-accounts-creates-profile-and-asks-no-secrets"
                || names.iter().any(|n| n == name)
        });
        if selected {
            let result:Result<()>=async $body.await;
            suite.record(name,result);
        }
    }};}
    case!("native-broad-parent-actually-inherits-everyone-read", {
        let probe = wide_parent.join("inherited-probe.txt");
        fs::write(&probe, "non-secret fixture")?;
        assert_inherited_public_read(&probe)?;
        Ok(())
    });
    let args = |target: &Path| {
        vec![
            "--setup".to_string(),
            "--settings-path".into(),
            target.display().to_string(),
        ]
    };
    // 既定の質問の流れ（設定名・Xユーザー名・今ログインするか）。`login` は最後の質問への答え。
    let wizard = |target: &Path, state: &Path, login: &str| json!({"args":args(target),"env":env_json(state, &[]),"answers":answers(login),"secrets":secrets});
    let main_state = state_of("main");
    case!(
        "native-wizard-writes-x-accounts-creates-profile-and-asks-no-secrets",
        {
            let out = terminal(wizard(&settings, &main_state, "n")).await?;
            ensure!(
                out["code"] == 0 && out["answered"] == 3,
                "Wizard failed: {}",
                out["output"]
            );
            let output = out["output"].as_str().context("Missing wizard output")?;
            assert_no_removed_prompts(output)?;
            ensure!(
                output.contains("--login --account main"),
                "Login guidance was not shown: {output}"
            );
            let doc = document(&settings)?;
            assert_private_acl(&settings)?;
            assert_registered_settings(&doc)?;
            ensure!(
                doc == json!({"x_accounts":{"main":{"user_name":"example_user"},"default_account":"main"}}),
                "The legacy section or extra sections were written: {doc}"
            );
            // 状態フォルダーの下に、アカウント用のプロファイルのフォルダーが1つできている。
            let profiles = fs::read_dir(main_state.join("browser"))?.count();
            ensure!(profiles == 1, "Profile folder count: {profiles}");
            // --check は設定を変えず、成功する（設定・ユーザー名・プロファイル・Chrome が揃っている）。
            let before = fs::read(&settings)?;
            cli(
                &[
                    "--check".into(),
                    "--settings-path".into(),
                    settings.display().to_string(),
                ],
                &env_of(&main_state),
                0,
                &secrets,
            )
            .await?;
            ensure!(fs::read(&settings)? == before);
            // 同名のアカウントは上書きしない。
            // 既に main があるので、設定名の質問は既定の答え（[main]）を出さない。
            let mut request = wizard(&settings, &main_state, "n");
            request["answers"][0][0] = json!("アカウント設定名: ");
            request["answers"][0][1] = json!("main");
            let again = terminal(request).await?;
            let output = again["output"].as_str().context("Missing output")?;
            ensure!(
                again["code"] == 1
                    && output.contains("SETTINGS_EXISTS")
                    && output.contains("--login --account main"),
                "The existing account was not refused with a re-login hint: {output}"
            );
            ensure!(fs::read(&settings)? == before);
            Ok(())
        }
    );
    case!(
        "native-wizard-cp932-japanese-prompts-and-console-restoration",
        {
            let target = wide_parent.join("cp932-settings.json");
            let mut request = wizard(&target, &state_of("cp932"), "n");
            request["console_output_cp"] = json!(932);
            let out = terminal(request).await?;
            ensure!(
                out["code"] == 0
                    && out["answered"] == 3
                    && out["setupCodePage"] == 932
                    && out["inputModeRestored"] == true,
                "CP932 native wizard failed: {}",
                out["output"]
            );
            let transcript = out["output"].as_str().context("Missing CP932 transcript")?;
            // 生のCONOUT画面から全日本語promptが一致した場合だけ3件の入力が完了する。
            for row in answers("n").as_array().unwrap() {
                ensure!(
                    transcript.contains(row[0].as_str().unwrap()),
                    "CP932 console did not preserve a Japanese setup prompt"
                );
            }
            assert_registered_settings(&document(&target)?)?;
            assert_private_acl(&target)?;
            Ok(())
        }
    );
    case!("native-wizard-login-branches-use-the-fake-chrome", {
        // 質問に「y」: 偽 Chrome でログインが走り、成功して設定は残る。
        let state = state_of("login-yes");
        let target = wide_parent.join("login-yes.json");
        let mut request = wizard(&target, &state, "y");
        request["env"] = env_json(
            &state,
            &[
                (
                    "PLUMIVOX_FAKE_CHROME_SCENARIO",
                    "login-flow=1000,user=example_user",
                ),
                ("PLUMIVOX_FAKE_CHROME_MAX_SECONDS", "60"),
            ],
        );
        let out = terminal(request).await?;
        ensure!(
            out["code"] == 0 && out["answered"] == 3,
            "Login yes failed: {}",
            out["output"]
        );
        let output = out["output"].as_str().context("Missing output")?;
        ensure!(
            output.contains("@example_user としてログインしました"),
            "The login was not run: {output}"
        );
        assert_registered_settings(&document(&target)?)?;
        // `--login`（質問なし）も同じ。`--no-login` はログインを呼ばず、案内だけを出す。
        let target = wide_parent.join("login-flag.json");
        let mut request = wizard(&target, &state, "");
        request["args"].as_array_mut().unwrap().extend([
            json!("--account"),
            json!("main"),
            json!("--login"),
        ]);
        request["answers"] = json!([["Xユーザー名 (@なし): ", "flag_user", false]]);
        request["env"] = env_json(
            &state,
            &[
                (
                    "PLUMIVOX_FAKE_CHROME_SCENARIO",
                    "login-flow=1000,user=flag_user",
                ),
                ("PLUMIVOX_FAKE_CHROME_MAX_SECONDS", "60"),
            ],
        );
        let out = terminal(request).await?;
        ensure!(
            out["code"] == 0
                && out["output"]
                    .as_str()
                    .is_some_and(|o| o.contains("@flag_user としてログインしました")),
            "--login failed: {}",
            out["output"]
        );
        let target = wide_parent.join("login-no.json");
        let mut request = wizard(&target, &state, "");
        request["args"].as_array_mut().unwrap().extend([
            json!("--account"),
            json!("main"),
            json!("--no-login"),
        ]);
        request["answers"] = json!([["Xユーザー名 (@なし): ", "nologin_user", false]]);
        // 偽 Chrome の場面を渡さない。ログインが呼ばれれば、閉じられない窓を待ち続けて終わらない。
        let out = terminal(request).await?;
        let output = out["output"].as_str().context("Missing output")?;
        ensure!(
            out["code"] == 0
                && output.contains("--login --account main")
                && !output.contains("としてログインしました"),
            "--no-login did not skip the login: {output}"
        );
        Ok(())
    });
    case!("native-wizard-login-as-another-account-is-not-signed-in", {
        // 偽 Chrome の窓が閉じた後の本人確認で、別のアカウントでログインしていた場面（終了コード 3）。ログイン済みとは扱わず、
        // どのアカウントのプロファイルに誰でログインしたかを案内する。設定とプロファイルは消さない。
        let state = state_of("login-mismatch");
        let target = wide_parent.join("login-mismatch.json");
        let mut request = wizard(&target, &state, "y");
        request["env"] = env_json(
            &state,
            &[
                (
                    "PLUMIVOX_FAKE_CHROME_SCENARIO",
                    "login-flow=1000,user=example_user,account-mismatch",
                ),
                ("PLUMIVOX_FAKE_CHROME_MAX_SECONDS", "60"),
            ],
        );
        let out = terminal(request).await?;
        let output = out["output"].as_str().context("Missing output")?;
        ensure!(
            out["code"] == 1
                && output.contains("LOGIN_MISMATCH")
                && output.contains("アカウント main のブラウザープロファイル")
                && output.contains("@example_user")
                && output.contains("@someone_else")
                && !output.contains("としてログインしました"),
            "The mismatch was not reported: {output}"
        );
        assert_registered_settings(&document(&target)?)?;
        ensure!(
            fs::read_dir(state.join("browser"))?.count() == 1,
            "The profile folder was removed"
        );
        Ok(())
    });
    case!("native-wizard-observes-concurrent-change-and-lock", {
        for existing in [false, true] {
            let target = suite
                .output()
                .join(format!("race-existing-{existing}.json"));
            if existing {
                write_private(&target, &json!({"unrelated":"original"}))?;
            }
            let changed = "{\"unrelated\":\"concurrent-change\"}";
            let mut request = wizard(&target, &state_of(&format!("race-{existing}")), "n");
            request["mutate_at"] = json!(1);
            request["mutate_path"] = json!(target);
            request["mutate_value"] = json!(changed);
            request["busy_at"] = json!(0);
            let out = terminal(request).await?;
            ensure!(
                out["code"] == 1 && out["output"].as_str().unwrap().contains("SETTINGS_CHANGED")
            );
            ensure!(fs::read_to_string(&target)? == changed);
        }
        Ok(())
    });
    let alias_lock_root = suite.output().join("setup-lock-directory-with-long-name");
    fs::create_dir(&alias_lock_root)?;
    if let Some(short_root) = short_alias(&alias_lock_root)? {
        let mut completed = 0;
        for short_first in [false, true] {
            let name = if short_first {
                "native-setup-short-name-lock-blocks-long-name"
            } else {
                "native-setup-long-name-lock-blocks-short-name"
            };
            case!(name, {
                let filename = format!("alias-lock-{short_first}.json");
                let long_target = alias_lock_root.join(&filename);
                let short_target = short_root.join(&filename);
                let (primary, competing) = if short_first {
                    (&short_target, &long_target)
                } else {
                    (&long_target, &short_target)
                };
                let state = state_of(&format!("alias-{short_first}"));
                let mut request = wizard(primary, &state, "n");
                request["busy_at"] = json!(0);
                request["busy_args"] = json!(args(competing));
                let out = terminal(request).await?;
                ensure!(
                    out["code"] == 0 && out["answered"] == 3,
                    "Alias lock wizard failed: {}",
                    out["output"]
                );
                // 所有プロセス終了後には競合側の表記でも同じ設定を開ける。
                cli(
                    &[
                        "--check".into(),
                        "--settings-path".into(),
                        competing.display().to_string(),
                    ],
                    &env_of(&state),
                    0,
                    &secrets,
                )
                .await?;
                ensure!(document(&long_target)? == document(&short_target)?);
                completed += 1;
                Ok(())
            });
        }
        suite.write_json("setup-lock-alias-coverage.json",&json!({"shortAliasLock":if completed==2 {"verified"} else {"failed"},"completedDirections":completed,"directions":["long-to-short","short-to-long"]}))?;
    } else {
        suite.write_json("setup-lock-alias-coverage.json",&json!({"shortAliasLock":"notRun","reason":"Fixture directory has no usable distinct 8.3 alias; alias lock cases are excluded from suite results"}))?;
    }
    case!("native-invalid-account-name-and-user-name-are-refused", {
        for (index, value) in [(0, "bad name!"), (0, "default_account"), (1, "bad user")] {
            let target = suite
                .output()
                .join(format!("invalid-{index}-{}.json", value.len()));
            let state = state_of("invalid");
            let mut request = wizard(&target, &state, "n");
            request["answers"][index][1] = json!(value);
            ensure!(terminal(request).await?["code"] == 1);
            ensure!(!target.exists());
        }
        // 何も作っていない（プロファイルのフォルダーも作らない）。
        ensure!(!state_of("invalid").exists());
        Ok(())
    });
    case!(
        "native-wizard-rejects-duplicate-user-names-and-account-names",
        {
            let legacy = json!({"twitterapi_io":{"alice":{"user_name":"Example_User","api_key":"legacy-api-secret"},"default_account":"alice"}});
            let current = json!({"x_accounts":{"alice":{"user_name":"Example_User"},"default_account":"alice"}});
            // 同じ X ユーザー名（先頭の @ と大文字小文字は区別しない）を別のアカウント名で登録しない。
            // 同じアカウント名（大文字小文字違いを含む）も登録しない。旧 `twitterapi_io` の節にあるアカウントも対象。
            for (name, existing, account, user, code) in [
                (
                    "same-user",
                    &current,
                    "main",
                    "@example_USER",
                    "USER_DUPLICATE",
                ),
                (
                    "same-user-legacy",
                    &legacy,
                    "main",
                    "example_user",
                    "USER_DUPLICATE",
                ),
                (
                    "same-name",
                    &current,
                    "alice",
                    "other_user",
                    "SETTINGS_EXISTS",
                ),
                (
                    "same-name-case",
                    &current,
                    "ALICE",
                    "other_user",
                    "SETTINGS_EXISTS",
                ),
                (
                    "same-name-legacy",
                    &legacy,
                    "alice",
                    "other_user",
                    "SETTINGS_EXISTS",
                ),
            ] {
                let target = suite.output().join(format!("duplicate-{name}.json"));
                write_private(&target, existing)?;
                let before = fs::read(&target)?;
                let state = state_of(&format!("duplicate-{name}"));
                let mut request = wizard(&target, &state, "n");
                request["answers"][0][1] = json!(account);
                request["answers"][1][1] = json!(user);
                let out = terminal(request).await?;
                let output = out["output"].as_str().context("Missing output")?;
                ensure!(
                    out["code"] == 1 && output.contains(code),
                    "{name}: not refused with {code}: {output}"
                );
                ensure!(fs::read(&target)? == before, "{name}: settings changed");
                ensure!(!state.exists(), "{name}: a profile folder was created");
            }
            Ok(())
        }
    );
    case!(
        "native-wizard-preserves-unrelated-existing-and-default-selection",
        {
            let long = format!("profile-{}", "p".repeat(65));
            // 旧 `twitterapi_io` の節だけがある設定へ追加する。旧節はそのまま残し（APIキーも変えない）、
            // `x_accounts` には設定名・ユーザー名・既定のアカウントだけを引き継ぐ（秘密は写さない）。
            for (name, existing, default, prompt, expected) in [
                (
                    "preserve",
                    json!({"other":{"user_name":"other","api_key":"legacy-api-secret"},"default_account":"other"}),
                    None,
                    false,
                    "other",
                ),
                (
                    "long",
                    json!({long.clone():{"user_name":"other","api_key":"legacy-api-secret"},"default_account":long.clone()}),
                    None,
                    false,
                    long.as_str(),
                ),
                (
                    "explicit",
                    json!({"other":{"user_name":"other"},"default_account":"other"}),
                    Some("main"),
                    false,
                    "main",
                ),
                (
                    "prompt",
                    json!({"other":{"user_name":"other"}}),
                    None,
                    true,
                    "main",
                ),
            ] {
                let target = suite.output().join(format!("default-{name}.json"));
                write_private(
                    &target,
                    &json!({"unrelated":{"keep":[7,"value"]},"twitterapi_io":existing.clone()}),
                )?;
                let mut request = wizard(&target, &state_of(&format!("default-{name}")), "n");
                if let Some(default) = default {
                    request["args"]
                        .as_array_mut()
                        .unwrap()
                        .extend([json!("--default-account"), json!(default)]);
                }
                if prompt {
                    request["answers"]
                        .as_array_mut()
                        .unwrap()
                        .insert(1, json!(["既定にするアカウント設定名: ", "main", false]));
                }
                let out = terminal(request).await?;
                ensure!(out["code"] == 0, "Wizard failed: {}", out["output"]);
                let doc = document(&target)?;
                ensure!(doc["x_accounts"]["main"] == json!({"user_name":"example_user"}));
                ensure!(
                    doc["unrelated"] == json!({"keep":[7,"value"]})
                        && doc["x_accounts"]["default_account"] == expected
                        && doc["twitterapi_io"] == existing,
                    "{name}: legacy section or unrelated settings changed: {doc}"
                );
                for (account, value) in existing.as_object().unwrap() {
                    if account != "default_account" {
                        ensure!(
                            doc["x_accounts"][account] == json!({"user_name": value["user_name"]}),
                            "{name}: legacy account {account} was not carried over by name and user name only"
                        );
                    }
                }
                ensure!(
                    !serde_json::to_string(&doc["x_accounts"])?.contains("legacy-api-secret"),
                    "{name}: a legacy secret was copied into x_accounts"
                );
            }
            for (index, choice) in ["", "missing", "MAIN"].iter().enumerate() {
                let target = suite.output().join(format!("bad-choice-{index}.json"));
                write_private(
                    &target,
                    &json!({"twitterapi_io":{"other":{"user_name":"other"}}}),
                )?;
                let before = fs::read(&target)?;
                let mut request = wizard(&target, &state_of("bad-choice"), "n");
                request["answers"]
                    .as_array_mut()
                    .unwrap()
                    .insert(1, json!(["既定にするアカウント設定名: ", choice, false]));
                ensure!(terminal(request).await?["code"] == 1 && fs::read(&target)? == before);
            }
            Ok(())
        }
    );
    case!("native-set-default-only-preserves-other-accounts", {
        let target = suite.output().join("default-only.json");
        let mut doc = document(&settings)?;
        let long = format!("profile-{}", "p".repeat(65));
        doc["x_accounts"][&long] = json!({"user_name":"existing"});
        doc["x_accounts"]["DEFAULT_ACCOUNT"] = json!({"user_name":"uppercase"});
        write_private(&target, &doc)?;
        for choice in [long.as_str(), "DEFAULT_ACCOUNT", "main"] {
            cli(
                &[
                    "--settings-path".into(),
                    target.display().to_string(),
                    "--set-default-account".into(),
                    choice.into(),
                ],
                &[],
                0,
                &secrets,
            )
            .await?;
            doc["x_accounts"]["default_account"] = json!(choice);
            ensure!(document(&target)? == doc);
        }
        let before = fs::read(&target)?;
        for choice in ["", "missing", "MAIN"] {
            cli(
                &[
                    "--settings-path".into(),
                    target.display().to_string(),
                    "--set-default-account".into(),
                    choice.into(),
                ],
                &[],
                1,
                &secrets,
            )
            .await?;
            ensure!(fs::read(&target)? == before);
        }
        Ok(())
    });
    for residue in [0usize, 2, 4, 6] {
        let case_name = format!("native-settings-publish-exact-name-byte-boundary-{residue}");
        case!(&case_name, {
            use std::os::windows::ffi::OsStrExt;
            let directory = suite
                .output()
                .join(format!("publish-name-boundary-{residue}"));
            fs::create_dir(&directory)?;
            let offset = std::mem::offset_of!(
                windows_sys::Win32::Storage::FileSystem::FILE_RENAME_INFO,
                FileName
            );
            // UTF-16単位で全4境界を選ぶ。日本語とサロゲートペアも元のファイル名へ保存する。
            let target = (0..4)
                .map(|padding| {
                    directory.join(format!("settings-保存-😀{}.json", "x".repeat(padding)))
                })
                .find(|path| (offset + path.as_os_str().encode_wide().count() * 2) % 8 == residue)
                .context("Cannot select requested filename byte boundary")?;
            let expected_name = target.file_name().unwrap().to_os_string();
            let out = terminal(wizard(
                &target,
                &state_of(&format!("publish-{residue}")),
                "n",
            ))
            .await?;
            ensure!(
                out["code"] == 0 && out["answered"] == 3,
                "New settings publication failed at filename byte boundary {residue}"
            );
            let mut expected = document(&target)?;
            assert_registered_settings(&expected)?;
            ensure!(expected["x_accounts"]["default_account"] == "main");
            let entries = fs::read_dir(&directory)?
                .map(|entry| Ok(entry?.file_name()))
                .collect::<Result<Vec<_>>>()?;
            ensure!(
                entries == vec![expected_name.clone()],
                "New settings publication created an unexpected filename or staging entry"
            );
            assert_private_acl(&target)?;
            expected["x_accounts"]["other"] = json!({"user_name":"Other"});
            write_private(&target, &expected)?;
            cli(
                &[
                    "--settings-path".into(),
                    target.display().to_string(),
                    "--set-default-account".into(),
                    "other".into(),
                ],
                &[],
                0,
                &secrets,
            )
            .await?;
            expected["x_accounts"]["default_account"] = json!("other");
            ensure!(
                document(&target)? == expected,
                "Replacement did not preserve settings under the exact requested filename"
            );
            let entries = fs::read_dir(&directory)?
                .map(|entry| Ok(entry?.file_name()))
                .collect::<Result<Vec<_>>>()?;
            ensure!(
                entries == vec![expected_name],
                "Replacement created an unexpected filename or staging entry"
            );
            assert_private_acl(&target)?;
            Ok(())
        });
    }
    case!("native-check-reports-each-failure-readonly", {
        let check_args = |target: &Path| -> Vec<String> {
            vec![
                "--check".into(),
                "--settings-path".into(),
                target.display().to_string(),
            ]
        };
        let ready = env_of(&main_state);
        // 既定のアカウントが無い・存在しない名前を指している: DEFAULT_ACCOUNT_INVALID。
        for (index, value) in [
            Value::Null,
            json!(12),
            json!({}),
            json!("missing"),
            json!("MAIN"),
        ]
        .into_iter()
        .enumerate()
        {
            let target = suite.output().join(format!("bad-default-{index}.json"));
            let mut doc = document(&settings)?;
            doc["x_accounts"]["default_account"] = value;
            write_private(&target, &doc)?;
            let before = fs::read(&target)?;
            let output = cli(&check_args(&target), &ready, 1, &secrets).await?;
            ensure!(
                output.contains("DEFAULT_ACCOUNT_INVALID"),
                "Bad default {index}: {output}"
            );
            ensure!(fs::read(&target)? == before);
        }
        // 同じ X ユーザー名（先頭の @・大文字小文字は区別しない）が複数のアカウントにある: USER_DUPLICATE_IN_SETTINGS。
        for (index, twin) in ["Example_User", "@example_user"].into_iter().enumerate() {
            let target = suite.output().join(format!("duplicate-users-{index}.json"));
            let mut doc = document(&settings)?;
            doc["x_accounts"]["twin"] = json!({"user_name": twin});
            write_private(&target, &doc)?;
            let before = fs::read(&target)?;
            let output = cli(&check_args(&target), &ready, 1, &secrets).await?;
            ensure!(
                output.contains("USER_DUPLICATE_IN_SETTINGS")
                    && output.contains("main")
                    && output.contains("twin"),
                "Duplicate user {index}: {output}"
            );
            ensure!(fs::read(&target)? == before);
        }
        // 旧 `twitterapi_io` の節だけでも、同じ検査が働く。
        let target = suite.output().join("duplicate-users-legacy.json");
        write_private(
            &target,
            &json!({"twitterapi_io":{"a":{"user_name":"same"},"b":{"user_name":"SAME"},"default_account":"a"}}),
        )?;
        let output = cli(&check_args(&target), &ready, 1, &secrets).await?;
        ensure!(output.contains("USER_DUPLICATE_IN_SETTINGS"), "{output}");
        // 大文字小文字だけが違う設定名（ユーザー名は別）: ACCOUNT_DUPLICATE。
        let target = suite.output().join("duplicate-names.json");
        let mut doc = document(&settings)?;
        doc["x_accounts"]["MAIN"] = json!({"user_name": "other_user"});
        write_private(&target, &doc)?;
        let output = cli(&check_args(&target), &ready, 1, &secrets).await?;
        ensure!(output.contains("ACCOUNT_DUPLICATE"), "{output}");
        // オブジェクトでない項目がある `x_accounts` へは、同名の追加や既定の変更で書き込まない: SETTINGS_INVALID。
        let target = suite.output().join("broken-entry.json");
        let mut doc = document(&settings)?;
        doc["x_accounts"]["broken"] = json!("not an object");
        write_private(&target, &doc)?;
        let before = fs::read(&target)?;
        let output = cli(
            &[
                "--settings-path".into(),
                target.display().to_string(),
                "--set-default-account".into(),
                "main".into(),
            ],
            &ready,
            1,
            &secrets,
        )
        .await?;
        ensure!(output.contains("SETTINGS_INVALID"), "{output}");
        ensure!(fs::read(&target)? == before);
        // ユーザー名が不正。
        let target = suite.output().join("bad-user-name.json");
        let mut doc = document(&settings)?;
        doc["x_accounts"]["main"]["user_name"] = json!("bad user");
        write_private(&target, &doc)?;
        cli(&check_args(&target), &ready, 1, &secrets).await?;
        // プロファイルのフォルダーが無い（空の状態フォルダー）: BROWSER_PROFILE_MISSING。
        let empty_state = state_of("check-empty");
        let output = cli(&check_args(&settings), &env_of(&empty_state), 1, &secrets).await?;
        ensure!(output.contains("BROWSER_PROFILE_MISSING"), "{output}");
        ensure!(!empty_state.exists(), "--check created a state folder");
        // Chrome が見つからない: BROWSER_UNAVAILABLE。
        let mut no_chrome = ready.clone();
        no_chrome.retain(|(name, _)| name != "PLUMIVOX_BROWSER_TEST_CHROME");
        no_chrome.push((
            "PLUMIVOX_BROWSER_TEST_CHROME".into(),
            suite
                .output()
                .join("absent-chrome.exe")
                .display()
                .to_string(),
        ));
        let output = cli(&check_args(&settings), &no_chrome, 1, &secrets).await?;
        ensure!(output.contains("BROWSER_UNAVAILABLE"), "{output}");
        // 壊れた設定。
        let target = suite.output().join("bad-json.json");
        fs::write(&target, "{bad-json legacy-api-secret")?;
        cli(&check_args(&target), &ready, 1, &secrets).await?;
        Ok(())
    });
    case!("native-settings-acl-refused", {
        acl(&settings, true)?;
        let out = cli(
            &[
                "--check".into(),
                "--settings-path".into(),
                settings.display().to_string(),
            ],
            &[],
            1,
            &secrets,
        )
        .await;
        acl(&settings, false)?;
        ensure!(out?.contains("ACL_UNSAFE"));
        Ok(())
    });
    case!(
        "native-junction-ancestor-refused-without-mutating-target",
        {
            let target = suite.output().join("junction-real-directory");
            let link = suite.output().join("junction-link-directory");
            fs::create_dir(&target)?;
            let sentinel = target.join("sentinel.txt");
            fs::write(&sentinel, "junction fixture must remain unchanged")?;
            directory_junction(&link, &target)?;
            let settings = link.join("must-not-be-created.json");
            for arguments in [
                vec![
                    "--check".into(),
                    "--settings-path".into(),
                    settings.display().to_string(),
                ],
                vec![
                    "--set-default-account".into(),
                    "main".into(),
                    "--settings-path".into(),
                    settings.display().to_string(),
                ],
            ] {
                ensure!(
                    cli(&arguments, &[], 1, &secrets)
                        .await?
                        .contains("PATH_INVALID"),
                    "Native setup did not reject an actual junction ancestor"
                );
            }
            ensure!(
                fs::read_to_string(&sentinel)? == "junction fixture must remain unchanged"
                    && fs::read_dir(&target)?.count() == 1,
                "Rejected junction path modified its target"
            );
            suite.write_json("protected-path-junction-coverage.json",&json!({"junction":"verified","requiresSymlinkPrivilege":false,"checkedOperations":["check","set-default-account"]}))?;
            Ok(())
        }
    );
    let link = suite.output().join("settings-link.json");
    match std::os::windows::fs::symlink_file(&settings, &link) {
        Ok(()) => {
            case!("native-settings-symlink-refused", {
                ensure!(
                    cli(
                        &[
                            "--check".into(),
                            "--settings-path".into(),
                            link.display().to_string()
                        ],
                        &[],
                        1,
                        &secrets
                    )
                    .await?
                    .contains("PATH_INVALID")
                );
                suite.write_json(
                    "protected-path-link-coverage.json",
                    &json!({"symlink":"verified"}),
                )?;
                Ok(())
            });
        }
        Err(error)
            if error.kind() == std::io::ErrorKind::PermissionDenied
                || error.raw_os_error() == Some(1314) =>
        {
            suite.write_json("protected-path-link-coverage.json",&json!({"symlink":"notRun","reason":"Creating a Windows symlink requires Developer Mode or SeCreateSymbolicLinkPrivilege; link rejection was not exercised","osError":error.raw_os_error()}))?;
        }
        Err(error) => return Err(error.into()),
    }
    case!(
        "native-settings-source-explicit-environment-and-userprofile",
        {
            let local = suite.output().join("selection-local");
            let home = suite.output().join("selection-home");
            let portable = local.join("Kagayoi/Plumivox/settings.json");
            let fallback = home.join("AppData/Local/Kagayoi/Plumivox/settings.json");
            for target in [&portable, &fallback] {
                fs::create_dir_all(target.parent().unwrap())?;
                write_private(target, &document(&settings)?)?;
            }
            // 設定の選択だけを確かめる。プロファイルと Chrome は、最初のケースで作った隔離の状態フォルダーと偽 Chrome。
            let mut env = env_of(&main_state);
            env.extend([
                ("LOCALAPPDATA".into(), local.display().to_string()),
                ("USERPROFILE".into(), home.display().to_string()),
            ]);
            cli(&["--check".into()], &env, 0, &secrets).await?;
            let invalid = suite.output().join("invalid-selected.json");
            write_private(&invalid, &json!({}))?;
            let mut selected = env.clone();
            selected.push((
                "PLUMIVOX_SECRETS_FILE".into(),
                invalid.display().to_string(),
            ));
            cli(&["--check".into()], &selected, 1, &secrets).await?;
            // 既存契約では環境変数が明示パスより優先する。
            cli(
                &[
                    "--check".into(),
                    "--settings-path".into(),
                    settings.display().to_string(),
                ],
                &selected,
                1,
                &secrets,
            )
            .await?;
            cli(
                &[
                    "--check".into(),
                    "--settings-path".into(),
                    settings.display().to_string(),
                ],
                &env,
                0,
                &secrets,
            )
            .await?;
            let mut fallback_env = env_of(&main_state);
            fallback_env.extend([
                ("LOCALAPPDATA".into(), "".into()),
                ("USERPROFILE".into(), home.display().to_string()),
            ]);
            cli(&["--check".into()], &fallback_env, 0, &secrets).await?;
            Ok(())
        }
    );
    let root = suite
        .output()
        .join("codex-protected-directory-with-long-name");
    // Codex専用ではないため、Claude Codeの設定フォルダー（既定名と環境変数）も同様に拒否する。
    let claude_root = suite
        .output()
        .join("claude-protected-directory-with-long-name");
    let home = suite.output().join("fixture-user-profile");
    fs::create_dir(&root)?;
    fs::create_dir(&claude_root)?;
    fs::create_dir_all(home.join(".codex"))?;
    fs::create_dir_all(home.join(".claude"))?;
    let env = vec![
        ("CODEX_HOME".into(), root.display().to_string()),
        (
            "CLAUDE_CONFIG_DIR".into(),
            claude_root.display().to_string(),
        ),
        ("USERPROFILE".into(), home.display().to_string()),
    ];
    case!("native-protected-path-dot-components-refused", {
        // Path::components()が消す前の実文字列として、禁止rootより前に `\.` を置く。
        let dotted = PathBuf::from(format!(
            "{}\\.\\{}",
            root.parent().unwrap().display(),
            root.file_name().unwrap().to_string_lossy()
        ));
        let dotted_home = PathBuf::from(format!("{}\\.\\.codex", home.display()));
        let dotted_claude = PathBuf::from(format!(
            "{}\\.\\{}",
            claude_root.parent().unwrap().display(),
            claude_root.file_name().unwrap().to_string_lossy()
        ));
        let dotted_claude_home = PathBuf::from(format!("{}\\.\\.claude", home.display()));
        for candidate in [dotted, dotted_home, dotted_claude, dotted_claude_home] {
            let target = candidate.join("must-not-be-created.json");
            ensure!(
                cli(
                    &[
                        "--check".into(),
                        "--settings-path".into(),
                        target.display().to_string()
                    ],
                    &env,
                    1,
                    &secrets
                )
                .await?
                .contains("PATH_INVALID")
            );
            ensure!(
                cli(
                    &[
                        "--set-default-account".into(),
                        "main".into(),
                        "--settings-path".into(),
                        target.display().to_string()
                    ],
                    &env,
                    1,
                    &secrets
                )
                .await?
                .contains("PATH_INVALID")
            );
        }
        ensure!(
            fs::read_dir(&root)?.next().is_none()
                && fs::read_dir(&claude_root)?.next().is_none()
                && fs::read_dir(home.join(".codex"))?.next().is_none()
                && fs::read_dir(home.join(".claude"))?.next().is_none(),
            "Rejected protected path created a file or lock"
        );
        Ok(())
    });
    if let Some(alias) = short_alias(&root)? {
        case!("native-protected-path-short-alias-refused", {
            let target = alias.join("must-not-be-created.json");
            ensure!(
                cli(
                    &[
                        "--check".into(),
                        "--settings-path".into(),
                        target.display().to_string()
                    ],
                    &env,
                    1,
                    &secrets
                )
                .await?
                .contains("PATH_INVALID")
            );
            ensure!(
                cli(
                    &[
                        "--set-default-account".into(),
                        "main".into(),
                        "--settings-path".into(),
                        target.display().to_string()
                    ],
                    &env,
                    1,
                    &secrets
                )
                .await?
                .contains("PATH_INVALID")
            );
            ensure!(
                fs::read_dir(&root)?.next().is_none(),
                "Rejected short alias created a file or lock"
            );
            suite.write_json(
                "protected-path-alias-coverage.json",
                &json!({"shortAlias":"verified"}),
            )?;
            Ok(())
        });
    } else {
        suite.write_json("protected-path-alias-coverage.json",&json!({"shortAlias":"notRun","reason":"Fixture root has no usable distinct 8.3 alias; short-name rejection was not exercised and is excluded from suite results"}))?;
    }
    case!("native-default-change-hardens-owned-inherited-settings", {
        let target = wide_parent.join("legacy-inherited-settings.json");
        let mut doc = document(&settings)?;
        doc["x_accounts"]["other"] = json!({"user_name":"Other"});
        fs::write(&target, serde_json::to_vec(&doc)?)?;
        assert_inherited_public_read(&target)?;
        cli(
            &[
                "--check".into(),
                "--settings-path".into(),
                target.display().to_string(),
            ],
            &[],
            1,
            &secrets,
        )
        .await?;
        cli(
            &[
                "--settings-path".into(),
                target.display().to_string(),
                "--set-default-account".into(),
                "other".into(),
            ],
            &[],
            0,
            &secrets,
        )
        .await?;
        doc["x_accounts"]["default_account"] = json!("other");
        ensure!(document(&target)? == doc);
        assert_private_acl(&target)?;
        Ok(())
    });
    Ok(())
}
