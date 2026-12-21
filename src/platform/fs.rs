//! Files with an owner and a lock.

use std::fs::{File, OpenOptions};

#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(not(unix))]
use std::os::windows::io::AsRawHandle;
#[cfg(not(unix))]
use windows_sys::Win32::{Foundation::HANDLE, Storage::FileSystem::{LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx}, System::IO::OVERLAPPED};

/// `OpenOptions` for a file only the user may read. Unix sets 0600 when creating; Windows relies
/// on the per-user config directory's ACL.
// shortcut: no explicit DACL on Windows yet, add one if the inherited ACL is not private enough.
#[cfg(unix)]
pub(crate) fn private_file() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.mode(0o600);
    options
}

#[cfg(not(unix))]
pub(crate) fn private_file() -> OpenOptions {
    OpenOptions::new()
}

/// Try to take the exclusive lock of `file` without waiting; whether it was taken. The lock goes
/// when the file is closed.
#[cfg(unix)]
pub(crate) fn try_lock_exclusive(file: &File) -> bool {
    // SAFETY: flock on a descriptor the file owns.
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

#[cfg(not(unix))]
pub(crate) fn try_lock_exclusive(file: &File) -> bool {
    let mut overlapped = OVERLAPPED::default();
    // SAFETY: LockFileEx locks one byte through a handle the file owns.
    unsafe {
        LockFileEx(
            file.as_raw_handle() as HANDLE,
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut overlapped,
        ) != 0
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("ubt-fs-test-{}-{name}", std::process::id()))
    }

    #[test]
    fn a_private_file_is_only_the_users() {
        let path = temp("private");
        let _ = std::fs::remove_file(&path);
        private_file().write(true).create_new(true).open(&path).unwrap().write_all(b"x").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        // create_new refuses to reuse a file that is there
        assert!(private_file().write(true).create_new(true).open(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_lock_is_held_until_its_file_is_closed() {
        let path = temp("lock");
        let first = OpenOptions::new().create(true).truncate(false).write(true).open(&path).unwrap();
        let second = OpenOptions::new().write(true).open(&path).unwrap();
        assert!(try_lock_exclusive(&first));
        assert!(!try_lock_exclusive(&second));
        drop(first);
        // A parallel test can fork with a copy of the descriptor. CLOEXEC
        // closes that copy only once the child reaches exec.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while !try_lock_exclusive(&second) {
            assert!(std::time::Instant::now() < deadline, "file lock was never released");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let _ = std::fs::remove_file(&path);
    }
}
