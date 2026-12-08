use std::env;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path};
use std::process::{self, Command};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
    FILETIME, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, WaitForSingleObject,
};

const APPLY_FLAG: &str = "--mygo-apply-update";
const READY_FLAG: &str = "--mygo-update-ready";
const STAGING_PREFIX: &str = ".mygo-update-";
const HELPER: &str = "updater.exe";
const CANDIDATE: &str = "pending.exe";
const BACKUP: &str = "previous.exe";
const READY: &str = "ready";
const COMMITTED: &str = "committed";
const INSTALL_LOCK: &str = ".mygo-update.lock";
const WAIT_FOR_PARENT_MS: u32 = 90_000;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(25);

pub(crate) fn schedule_install(candidate: &Path, hash: &[u8; 32]) -> Result<()> {
    let target = fs::canonicalize(env::current_exe()?).context("Locate installed executable")?;
    let name = target.file_name().context("Missing executable file name")?;
    let installation = target.parent().context("Missing installation directory")?;
    let transaction = tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempdir_in(installation)
        .context("Create an update folder next to the application")?;

    let staged = transaction.path().join(CANDIDATE);
    fs::copy(candidate, &staged).context("Stage downloaded executable")?;
    verify_payload(&staged, hash)?;
    sync_file(&staged)?;

    let helper = transaction.path().join(HELPER);
    fs::copy(&target, &helper).context("Create a separate copy of the updater")?;
    sync_file(&helper)?;
    Command::new(&helper)
        .arg(APPLY_FLAG)
        .arg(name)
        .arg(process::id().to_string())
        .arg(current_process_creation()?.to_string())
        .arg(format_digest(hash))
        .spawn()
        .context("Launch the update helper")?;
    let _ = transaction.keep();
    Ok(())
}

pub(crate) fn handle_command() -> Result<bool> {
    let mut args = env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(APPLY_FLAG)) {
        return Ok(false);
    }

    let filename = args.next().context("Missing application file name")?;
    let filename = Path::new(&filename);
    ensure!(
        matches!(filename.components().next(), Some(Component::Normal(_)))
            && filename.components().count() == 1
            && filename
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
        "Invalid application file name"
    );
    let pid: u32 = parse_number(args.next().as_deref(), "application process ID")?;
    let created: u64 = parse_number(args.next().as_deref(), "application start time")?;
    let hash = parse_digest(args.next().as_deref())?;
    ensure!(args.next().is_none(), "Unexpected updater arguments");
    ensure!(
        pid != 0 && pid != process::id(),
        "Invalid application process ID"
    );

    let helper = fs::canonicalize(env::current_exe()?)?;
    ensure!(
        helper
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(HELPER)),
        "Updater must run from a separate executable"
    );
    let directory = helper.parent().context("Missing updater directory")?;
    let installation = directory
        .parent()
        .context("Missing installation directory")?;
    let target = installation.join(filename);
    ensure!(
        valid_directory(directory, installation),
        "Invalid update folder"
    );
    let original_hash = hash_file(&helper).context("Verify the updater itself")?;

    wait_for_process(pid, created, WAIT_FOR_PARENT_MS)
        .context("Wait for the application to exit")?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(installation.join(INSTALL_LOCK))
        .context("Open the installation lock")?;
    lock.try_lock()
        .context("Another update is already installing")?;
    ensure!(
        hash_file(&target)? == original_hash,
        "Installed executable changed during update"
    );

    let candidate = directory.join(CANDIDATE);
    let backup = directory.join(BACKUP);
    let result = verify_payload(&candidate, &hash).and_then(|()| {
        replace_then(&target, &candidate, &backup, || {
            start_and_wait(&target, directory)
        })
    });
    if let Err(error) = result {
        // Launch only the program we just verified as the previous version or restored from its backup.
        if hash_file(&target).is_ok_and(|digest| digest == original_hash)
            && let Err(relaunch_error) = Command::new(&target).spawn()
        {
            return Err(error.context(format!(
                "Could not reopen the previous version: {relaunch_error}"
            )));
        }
        return Err(error);
    }

    File::create_new(directory.join(COMMITTED)).context("Record completed update")?;
    Ok(true)
}

pub(crate) fn mark_ready() {
    let mut args = env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(READY_FLAG)) {
        return;
    }
    let _ = (|| -> Result<()> {
        let directory = fs::canonicalize(args.next().context("Missing update folder")?)?;
        let pid = parse_number(args.next().as_deref(), "updater process ID")?;
        let created = parse_number(args.next().as_deref(), "updater start time")?;
        let target = fs::canonicalize(env::current_exe()?)?;
        let installation = target.parent().context("Missing installation directory")?;
        ensure!(
            args.next().is_none() && valid_directory(&directory, installation),
            "Invalid update folder"
        );
        ensure!(
            directory.join(HELPER).is_file() && directory.join(BACKUP).is_file(),
            "Missing update transaction files"
        );
        File::create_new(directory.join(READY)).context("Confirm application startup")?;
        thread::spawn(move || {
            if wait_for_process(pid, created, WAIT_FOR_PARENT_MS).is_ok()
                && directory.join(COMMITTED).is_file()
            {
                let _ = fs::remove_dir_all(directory);
            }
        });
        Ok(())
    })();
}

fn valid_directory(directory: &Path, installation: &Path) -> bool {
    directory.parent() == Some(installation)
        && directory
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| {
                name.strip_prefix(STAGING_PREFIX).is_some_and(|suffix| {
                    !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })
            })
}

fn replace_then(
    target: &Path,
    candidate: &Path,
    backup: &Path,
    activate: impl FnOnce() -> Result<()>,
) -> Result<()> {
    fs::copy(target, backup).context("Back up the previous version")?;
    sync_file(backup)?;
    move_replacing(candidate, target).context("Replace the installed executable")?;
    if let Err(activation_error) = activate() {
        return match move_replacing(backup, target) {
            Ok(()) => Err(activation_error.context("The previous executable was restored")),
            Err(restore_error) => Err(activation_error.context(format!(
                "Automatic restore failed ({restore_error}). The previous executable is at {}",
                backup.display()
            ))),
        };
    }
    Ok(())
}

fn start_and_wait(target: &Path, directory: &Path) -> Result<()> {
    let mut application = Command::new(target)
        .arg(READY_FLAG)
        .arg(directory)
        .arg(process::id().to_string())
        .arg(current_process_creation()?.to_string())
        .spawn()
        .context("Start the updated application")?;
    let started = Instant::now();
    let ready_path = directory.join(READY);
    loop {
        if ready_path.is_file() {
            return Ok(());
        }
        if let Some(status) = application.try_wait()? {
            // Check again in case the user closed a window that became ready during try_wait.
            if ready_path.is_file() {
                return Ok(());
            }
            bail!("The updated application exited before opening its window ({status})");
        }
        if started.elapsed() >= STARTUP_TIMEOUT {
            if ready_path.is_file() {
                return Ok(());
            }
            application
                .kill()
                .context("Stop the unresponsive updated application")?;
            application
                .wait()
                .context("Wait for the updated application to stop")?;
            bail!(
                "The updated application did not finish opening within {} seconds",
                STARTUP_TIMEOUT.as_secs()
            );
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn move_replacing(source: &Path, target: &Path) -> io::Result<()> {
    let started = Instant::now();
    loop {
        match fs::rename(source, target) {
            Err(error)
                if is_transient_move_error(&error)
                    && started.elapsed() < Duration::from_secs(3) =>
            {
                thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

fn is_transient_move_error(error: &io::Error) -> bool {
    error.raw_os_error().is_some_and(|code| {
        [
            ERROR_ACCESS_DENIED,
            ERROR_SHARING_VIOLATION,
            ERROR_LOCK_VIOLATION,
        ]
        .contains(&(code as u32))
    })
}

fn sync_file(path: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).open(path)?.sync_all()
}

fn hash_file(path: &Path) -> Result<[u8; 32]> {
    let mut source = File::open(path).with_context(|| format!("Read {}", path.display()))?;
    let mut digest = Sha256::new();
    io::copy(&mut source, &mut digest)?;
    Ok(digest.finalize().into())
}

fn verify_payload(path: &Path, expected: &[u8; 32]) -> Result<()> {
    ensure!(
        &hash_file(path)? == expected,
        "Windows update SHA-256 does not match the release"
    );
    let mut file = File::open(path)?;
    let mut dos = [0; 64];
    file.read_exact(&mut dos)
        .context("Missing DOS executable header")?;
    ensure!(&dos[..2] == b"MZ", "Missing Windows executable signature");
    let offset = u64::from(u32::from_le_bytes(dos[60..64].try_into()?));
    ensure!(
        offset >= 64 && offset + 26 <= file.metadata()?.len(),
        "Invalid Windows PE header offset"
    );
    file.seek(SeekFrom::Start(offset))?;
    let mut pe = [0; 26];
    file.read_exact(&mut pe)?;
    ensure!(&pe[..4] == b"PE\0\0", "Invalid Windows PE signature");
    let machine = u16::from_le_bytes([pe[4], pe[5]]);
    let flags = u16::from_le_bytes([pe[22], pe[23]]);
    let optional_size = u16::from_le_bytes([pe[20], pe[21]]);
    let magic = u16::from_le_bytes([pe[24], pe[25]]);
    let correct_architecture = match env::consts::ARCH {
        "x86_64" => machine == 0x8664 && magic == 0x20b,
        "aarch64" => machine == 0xaa64 && magic == 0x20b,
        "x86" => machine == 0x014c && magic == 0x10b,
        _ => false,
    };
    ensure!(
        correct_architecture,
        "Windows update is for a different CPU architecture"
    );
    ensure!(
        flags & 0x0002 != 0 && flags & 0x2000 == 0,
        "Windows update is not an application executable"
    );
    ensure!(
        u16::from_le_bytes([pe[6], pe[7]]) != 0
            && optional_size >= 96
            && offset + 24 + u64::from(optional_size) <= file.metadata()?.len(),
        "Windows executable header is incomplete"
    );
    Ok(())
}

fn format_digest(digest: &[u8; 32]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn parse_digest(value: Option<&OsStr>) -> Result<[u8; 32]> {
    let value = value
        .and_then(OsStr::to_str)
        .context("Missing release digest")?;
    ensure!(
        value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "Invalid release digest"
    );
    let mut hash = [0; 32];
    for (index, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[2 * index..2 * index + 2], 16)?;
    }
    Ok(hash)
}

fn parse_number<T>(value: Option<&OsStr>, label: &str) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    value
        .and_then(OsStr::to_str)
        .with_context(|| format!("Missing {label}"))?
        .parse()
        .with_context(|| format!("Invalid {label}"))
}

fn wait_for_process(pid: u32, created: u64, timeout_ms: u32) -> Result<()> {
    // SAFETY: OpenProcess returns a process handle or null. No ownership crosses this call on failure.
    let raw = unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        )
    };
    if raw.is_null() {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) && pid != 0 {
            return Ok(()); // The old process already exited and Windows has no such PID.
        }
        return Err(error.into());
    }
    // SAFETY: A successful OpenProcess transferred sole ownership of the new process handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    if process_creation(handle.as_raw_handle())? != created {
        return Ok(()); // Windows reused the PID after the process we wanted exited.
    }
    // SAFETY: The owned, synchronizable process handle remains open for this bounded wait.
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), timeout_ms) } {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_TIMEOUT => bail!("The application did not exit in time"),
        _ => Err(io::Error::last_os_error().into()),
    }
}

fn current_process_creation() -> Result<u64> {
    // SAFETY: GetCurrentProcess is an always-valid pseudo handle, borrowed for GetProcessTimes.
    process_creation(unsafe { GetCurrentProcess() })
}

fn process_creation(handle: HANDLE) -> Result<u64> {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut created = zero;
    let mut exited = zero;
    let mut kernel = zero;
    let mut user = zero;
    // SAFETY: The live process handle permits query access; each pointer addresses its own FILETIME.
    let succeeded =
        unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) };
    ensure!(
        succeeded != 0,
        "Query process creation time: {}",
        io::Error::last_os_error()
    );
    Ok(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_old_file_if_new_application_cannot_start() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("Player.exe");
        let candidate = dir.path().join("pending.exe");
        let backup = dir.path().join("previous.exe");
        fs::write(&target, b"old program").unwrap();
        fs::write(&candidate, b"new program").unwrap();

        let error = replace_then(&target, &candidate, &backup, || {
            assert_eq!(fs::read(&target).unwrap(), b"new program");
            anyhow::bail!("new program did not start")
        })
        .unwrap_err();

        assert!(format!("{error:#}").contains("new program did not start"));
        assert_eq!(fs::read(&target).unwrap(), b"old program");
    }

    #[test]
    fn invalid_image_is_rejected_even_when_its_digest_matches() {
        let dir = tempfile::tempdir().unwrap();
        let candidate = dir.path().join("pending.exe");
        fs::write(&candidate, b"not a Windows executable").unwrap();
        let digest = hash_file(&candidate).unwrap();

        assert!(verify_payload(&candidate, &digest).is_err());
    }

    #[test]
    fn valid_windows_image_requires_matching_digest() {
        let target = std::env::current_exe().unwrap();
        let mut digest = hash_file(&target).unwrap();
        verify_payload(&target, &digest).unwrap();
        digest[0] ^= 1;
        assert!(verify_payload(&target, &digest).is_err());
    }
}
