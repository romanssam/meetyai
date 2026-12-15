use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::{ChildExt, CommandExt};
use std::path::{Component, Path, Prefix};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, GetBinaryTypeW, GetDriveTypeW,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, ResumeThread};
use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, SCS_32BIT_BINARY, SCS_64BIT_BINARY};
use windows::core::{HSTRING, PCWSTR};

use crate::archive::handles;
use crate::codex::safety;
use crate::settings::{Agent, digest};

type Result<T> = std::result::Result<T, String>;
const INVALID: &str =
    "Укажите полный путь к локальному .exe без оболочки, ссылок и командной строки.";
const CHANGED: &str = "Программа или параметры изменились. Проверьте подключение заново.";
const START: &str = "Не удалось запустить программу. Проверьте файл и разрешения.";
const FAILED: &str = "Программа завершилась с ошибкой или вернула неверный ответ.";
pub(crate) const TIMEOUT: &str = "Превышено время ожидания программы.";
const LIMIT: &str = "Превышен допустимый объём данных программы.";
const CLAUDE_ARGS: &[&str] = &[
    "--print",
    "--output-format",
    "text",
    "--no-session-persistence",
    "--tools",
    "",
    "--strict-mcp-config",
    "--mcp-config",
    r#"{"mcpServers":{}}"#,
    "--disable-slash-commands",
];

fn arguments(kind: &str, args: &[String]) -> Result<Vec<String>> {
    if kind == "claude" && args.is_empty() {
        return Ok(CLAUDE_ARGS.iter().map(|s| s.to_string()).collect());
    }
    if !matches!(kind, "cli" | "stdio") || args.len() > 64 {
        return Err("Проверьте тип программы и её аргументы.".into());
    }
    for arg in args {
        safety::check(arg)?;
        let flag = arg.split([':', '=']).next().unwrap_or_default();
        if arg.len() > 2048
            || arg.chars().any(char::is_control)
            || safety::credential_field(flag)
            || flag
                .to_ascii_lowercase()
                .replace(['-', '_'], "")
                .contains("auth")
            || arg.contains("://") && (arg.contains('@') || arg.contains('?') || arg.contains('#'))
        {
            return Err("Проверьте аргументы. Секреты в командной строке запрещены.".into());
        }
    }
    Ok(args.to_vec())
}

fn validate_path(path: &str) -> Result<()> {
    let file = Path::new(path);
    let Some(Component::Prefix(prefix)) = file.components().next() else {
        return Err(INVALID.into());
    };
    let Prefix::Disk(drive) = prefix.kind() else {
        return Err(INVALID.into());
    };
    let name = file
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(INVALID)?
        .to_ascii_lowercase();
    if !file.is_absolute()
        || !name.ends_with(".exe")
        || path.len() > 2048
        || path.chars().any(char::is_control)
        || path[2..].contains([':', '"'])
        || file.components().any(|c| c == Component::ParentDir)
        || matches!(
            name.as_str(),
            "cmd.exe"
                | "powershell.exe"
                | "powershell_ise.exe"
                | "pwsh.exe"
                | "bash.exe"
                | "sh.exe"
                | "dash.exe"
                | "zsh.exe"
                | "wsl.exe"
                | "wscript.exe"
                | "cscript.exe"
                | "mshta.exe"
                | "rundll32.exe"
                | "conhost.exe"
                | "wt.exe"
                | "explorer.exe"
        )
    {
        return Err(INVALID.into());
    }
    safety::check(path)?;
    let root = HSTRING::from(format!("{}:\\", char::from(drive)));
    if unsafe { GetDriveTypeW(&root) } != DRIVE_FIXED {
        return Err(INVALID.into());
    }
    Ok(())
}

struct Executable {
    _parent: handles::Root,
    _image: File,
    argv: Vec<String>,
    fingerprint: String,
}

impl Executable {
    fn open(kind: &str, path: &str, args: &[String]) -> Result<Self> {
        validate_path(path)?;
        let argv = arguments(kind, args)?;
        let parent = handles::Root::open(Path::new(path).parent().ok_or(INVALID)?, false)
            .map_err(|_| INVALID)?;
        let mut image = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)
            .map_err(|_| INVALID)?;
        handles::reject_link(&image).map_err(|_| INVALID)?;
        let canonical = Path::new(path).canonicalize().map_err(|_| INVALID)?;
        let full = canonical
            .to_str()
            .and_then(|s| s.strip_prefix(r"\\?\"))
            .ok_or(INVALID)?;
        if !full.eq_ignore_ascii_case(&path.replace('/', "\\")) {
            return Err(INVALID.into());
        }
        let mut binary = 0;
        unsafe { GetBinaryTypeW(&HSTRING::from(path), &mut binary) }.map_err(|_| INVALID)?;
        if !matches!(binary, SCS_32BIT_BINARY | SCS_64BIT_BINARY) {
            return Err(INVALID.into());
        }
        let identity = handles::identity(&image).map_err(|_| INVALID)?;
        let mut hash = Sha256::new();
        let mut buffer = [0; 64 * 1024];
        loop {
            let n = image.read(&mut buffer).map_err(|_| INVALID)?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
        }
        let fingerprint = digest((kind, path, identity, hash.finalize().to_vec(), &argv));
        Ok(Self {
            _parent: parent,
            _image: image,
            argv,
            fingerprint,
        })
    }
}

pub(crate) fn fingerprint(kind: &str, path: &str, args: &[String]) -> Result<String> {
    Ok(Executable::open(kind, path, args)?.fingerprint)
}

fn job() -> Result<OwnedHandle> {
    let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(|_| START)?;
    let job = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    unsafe {
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
    }
    .map_err(|_| START)?;
    Ok(job)
}

pub(crate) struct Process {
    child: Child,
    job: OwnedHandle,
    _dir: tempfile::TempDir,
    input: Option<SyncSender<Vec<u8>>>,
    output: Receiver<Result<Vec<u8>>>,
    budget: usize,
    deadline: Instant,
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { TerminateJobObject(HANDLE(self.job.as_raw_handle()), 1) };
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Process {
    fn launch(
        path: &str,
        executable: Executable,
        expected: &str,
        secret: Option<(&str, &str)>,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        if expected != executable.fingerprint {
            return Err(CHANGED.into());
        }
        let dir = tempfile::tempdir().map_err(|_| START)?;
        let job = job()?;
        let mut command = Command::new(path);
        command
            .args(&executable.argv)
            .current_dir(dir.path())
            .env_clear()
            .env("SystemRoot", std::env::var_os("SystemRoot").ok_or(START)?)
            .env("TEMP", dir.path())
            .env("TMP", dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags((CREATE_SUSPENDED | CREATE_NO_WINDOW).0);
        if let Some((name, value)) = secret {
            command.env(name, value);
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Запрос отменён.".into());
        }
        let child = command.spawn().map_err(|_| START)?;
        let (input, messages) = mpsc::sync_channel::<Vec<u8>>(2);
        let (events, output) = mpsc::sync_channel(4);
        let mut process = Self {
            child,
            job,
            _dir: dir,
            input: Some(input),
            output,
            budget: 4 * 1024 * 1024,
            deadline: Instant::now() + timeout,
        };
        unsafe {
            AssignProcessToJobObject(
                HANDLE(process.job.as_raw_handle()),
                HANDLE(process.child.as_raw_handle()),
            )
            .map_err(|_| START)?;
            if ResumeThread(HANDLE(process.child.main_thread_handle().as_raw_handle())) != 1 {
                return Err(START.into());
            }
        }
        let mut stdin = process.child.stdin.take().ok_or(START)?;
        let mut stdout = process.child.stdout.take().ok_or(START)?;
        std::thread::Builder::new()
            .spawn(move || {
                for message in messages {
                    if stdin
                        .write_all(&message)
                        .and_then(|_| stdin.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|_| START)?;
        std::thread::Builder::new()
            .spawn(move || {
                let mut buffer = [0; 8192];
                loop {
                    let bytes = match stdout.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(n) => Ok(buffer[..n].to_vec()),
                        Err(_) => Err(FAILED.into()),
                    };
                    let failed = bytes.is_err();
                    if events.send(bytes).is_err() || failed {
                        break;
                    }
                }
            })
            .map_err(|_| START)?;
        Ok(process)
    }

    pub(crate) fn stdio(
        path: &str,
        args: &[String],
        expected: &str,
        secret: Option<(&str, &str)>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let executable = Executable::open("stdio", path, args)?;
        Self::launch(
            path,
            executable,
            expected,
            secret,
            Duration::from_secs(45),
            cancel,
        )
    }

    fn ready(&self, cancel: &AtomicBool) -> Result<()> {
        if cancel.load(Ordering::Acquire) {
            return Err("Запрос отменён.".into());
        }
        if Instant::now() >= self.deadline {
            return Err(TIMEOUT.into());
        }
        Ok(())
    }

    pub(crate) fn send(&self, bytes: Vec<u8>, cancel: &AtomicBool) -> Result<()> {
        self.ready(cancel)?;
        if bytes.len() > 1024 * 1024 {
            return Err(LIMIT.into());
        }
        self.input
            .as_ref()
            .ok_or(FAILED)?
            .try_send(bytes)
            .map_err(|_| FAILED.into())
    }

    pub(crate) fn read(&mut self, cancel: &AtomicBool) -> Result<Option<Vec<u8>>> {
        loop {
            self.ready(cancel)?;
            match self.output.recv_timeout(Duration::from_millis(25)) {
                Ok(bytes) => {
                    let data = bytes?;
                    self.budget = self.budget.checked_sub(data.len()).ok_or(LIMIT)?;
                    return Ok(Some(data));
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
            }
        }
    }

    fn text(
        &mut self,
        input: &str,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        self.budget = 1024 * 1024;
        self.send(input.as_bytes().to_vec(), cancel)?;
        self.input = None;
        let mut chunk = Vec::new();
        let mut visible = false;
        while let Some(bytes) = self.read(cancel)? {
            chunk.extend(bytes);
            let complete = match std::str::from_utf8(&chunk) {
                Ok(text) => text,
                Err(e) if e.error_len().is_none() => {
                    std::str::from_utf8(&chunk[..e.valid_up_to()]).map_err(|_| FAILED)?
                }
                Err(_) => return Err(FAILED.into()),
            };
            if !complete.is_empty() {
                self.ready(cancel)?;
                visible |= !complete.trim().is_empty();
                emit(complete)?;
                chunk.drain(..complete.len());
            }
        }
        if !visible || !chunk.is_empty() {
            return Err(FAILED.into());
        }
        loop {
            self.ready(cancel)?;
            match self.child.try_wait().map_err(|_| FAILED)? {
                Some(status) if status.success() => return Ok(()),
                Some(_) => return Err(FAILED.into()),
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
}

fn execute(
    agent: &Agent,
    input: &str,
    cancel: &AtomicBool,
    timeout: Duration,
    before_send: impl FnOnce() -> Result<()>,
    emit: &mut dyn FnMut(&str) -> Result<()>,
) -> Result<()> {
    if !matches!(agent.kind.as_str(), "claude" | "cli") {
        return Err(INVALID.into());
    }
    let open = || Executable::open(&agent.kind, &agent.path, &agent.args);
    let launch = |executable, timeout| {
        Process::launch(
            &agent.path,
            executable,
            &agent.fingerprint,
            None,
            timeout,
            cancel,
        )
    };
    if agent.kind == "claude" {
        let mut executable = open()?;
        executable.argv = vec!["--help".to_owned()];
        let mut help = String::new();
        launch(executable, Duration::from_secs(10))?.text("", cancel, &mut |part| {
            help.push_str(part);
            Ok(())
        })?;
        let flags: Vec<_> = help
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .collect();
        if CLAUDE_ARGS
            .iter()
            .filter(|v| v.starts_with("--"))
            .any(|flag| !flags.contains(flag))
        {
            return Err(
                "Установленная версия Claude Code не поддерживает необходимые параметры.".into(),
            );
        }
    }
    let mut process = launch(open()?, timeout)?;
    before_send()?;
    process.text(input, cancel, emit)
}

pub(crate) fn check(agent: &Agent) -> Result<()> {
    let mut response = String::new();
    execute(
        agent,
        "Ответьте только словом OK.",
        &AtomicBool::new(false),
        Duration::from_secs(25),
        || Ok(()),
        &mut |part| {
            response.push_str(part);
            Ok(())
        },
    )?;
    safety::check(&response)?;
    if !response
        .trim()
        .trim_end_matches(['.', '!'])
        .eq_ignore_ascii_case("OK")
    {
        return Err(
            "Программа не подтвердила приём тестового запроса через стандартный ввод.".into(),
        );
    }
    Ok(())
}

pub(crate) fn run(
    agent: &Agent,
    input: &str,
    cancel: &AtomicBool,
    before_send: impl FnOnce() -> Result<()>,
    emit: &mut dyn FnMut(&str) -> Result<()>,
) -> Result<()> {
    execute(
        agent,
        input,
        cancel,
        Duration::from_secs(120),
        before_send,
        emit,
    )
}

#[cfg(test)]
pub(crate) fn fixture(dir: &Path) -> String {
    let out = dir.join("fixture.exe");
    let compiled = Command::new("rustc")
        .arg("--edition=2024")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/program/fixture.rs"))
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    out.to_str().unwrap().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::WAIT_OBJECT_0;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    fn agent(kind: &str, path: &str, args: &[&str]) -> Agent {
        let args = args.iter().copied().map(String::from).collect::<Vec<_>>();
        Agent {
            key: "test".into(),
            name: "Test".into(),
            kind: kind.into(),
            path: path.into(),
            fingerprint: fingerprint(kind, path, &args).unwrap(),
            args,
        }
    }

    #[test]
    fn rejects_remote_shell_and_secret_arguments_before_launch() {
        for path in [
            r"\\server\app.exe",
            r"\\?\C:\app.exe",
            "relative.exe",
            r"C:\agent.cmd",
            r"C:\agent.exe --flag",
            r"C:\Windows\System32\cmd.exe",
            r"C:\pwsh.EXE",
            r"C:\agent.exe:extra.exe",
        ] {
            assert!(validate_path(path).is_err());
        }
        for flag in [
            "--token",
            "--api-key=test",
            "--password",
            "Authorization: hidden",
            "https://user:pwd@example.net/",
        ] {
            assert!(arguments("cli", &[flag.into()]).is_err());
        }
        assert!(arguments("claude", &["--continue".into()]).is_err());
    }

    #[test]
    fn exact_argv_stdin_only_and_program_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let cancel = AtomicBool::new(false);
        let mut cli = agent("cli", &path, &["argv", "two words", "", "a\"b", "tail\\"]);
        let claude = agent("claude", &path, &[]);
        for agent in [&cli, &claude] {
            check(agent).unwrap();
            let mut text = String::new();
            run(
                agent,
                "fixture: отправить только в stdin",
                &cancel,
                || Ok(()),
                &mut |part| {
                    text.push_str(part);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(text, "Ответ принят.");
            assert_eq!(
                run(
                    agent,
                    "denied",
                    &cancel,
                    || Err("revoked".into()),
                    &mut |_| panic!()
                )
                .unwrap_err(),
                "revoked"
            );
        }
        cli.args.clear();
        assert_eq!(check(&cli).unwrap_err(), CHANGED);
        let old = dir.path().join("old.exe");
        std::fs::rename(&path, &old).unwrap();
        assert!(check(&claude).is_err());
        std::fs::copy(&old, &path).unwrap();
        assert_eq!(check(&claude).unwrap_err(), CHANGED);
        let original = agent("cli", &path, &[]);
        File::options()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"version-two")
            .unwrap();
        assert_eq!(check(&original).unwrap_err(), CHANGED);
        let incompatible = agent("claude", old.to_str().unwrap(), &[]);
        assert!(
            run(
                &incompatible,
                "must not be sent",
                &cancel,
                || panic!(),
                &mut |_| panic!()
            )
            .unwrap_err()
            .contains("версия Claude")
        );
    }

    #[test]
    fn bounded_process_suppresses_stderr_and_cancels_descendants() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let cancel = AtomicBool::new(false);
        let failed = agent("cli", &path, &["fail"]);
        assert_eq!(check(&failed).unwrap_err(), FAILED);
        let large = agent("cli", &path, &["too-large"]);
        assert_eq!(check(&large).unwrap_err(), LIMIT);
        let hold = agent("cli", &path, &["hold"]);
        let start = Instant::now();
        assert!(
            execute(
                &hold,
                "test",
                &cancel,
                Duration::from_millis(150),
                || Ok(()),
                &mut |_| panic!()
            )
            .is_err()
        );
        assert!(start.elapsed() < Duration::from_secs(4));
        let tree = agent("cli", &path, &["child"]);
        let mut child = None;
        let result = run(&tree, "test", &cancel, || Ok(()), &mut |pid| {
            let handle = unsafe {
                OpenProcess(PROCESS_SYNCHRONIZE, false, pid.trim().parse().unwrap()).unwrap()
            };
            child = Some(unsafe { OwnedHandle::from_raw_handle(handle.0) });
            cancel.store(true, Ordering::Release);
            Ok(())
        });
        assert!(result.unwrap_err().contains("отменён"));
        let child = child.unwrap();
        assert_eq!(
            unsafe { WaitForSingleObject(HANDLE(child.as_raw_handle()), 2000) },
            WAIT_OBJECT_0
        );
    }
}
