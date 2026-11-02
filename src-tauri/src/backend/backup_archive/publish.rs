use super::{invalid, permission, Result};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
};

static TARGET_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> = OnceLock::new();

#[cfg(unix)]
fn paths(from: &Path, to: &Path) -> io::Result<(std::ffi::CString, std::ffi::CString)> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};

    let from = CString::new(from.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))?;
    let to = CString::new(to.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))?;
    Ok((from, to))
}

#[cfg(target_os = "linux")]
fn publish_no_replace_primitive(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::{c_char, c_int, c_uint};

    const AT_FDCWD: c_int = -100;
    const RENAME_NOREPLACE: c_uint = 1;

    unsafe extern "C" {
        fn renameat2(
            olddirfd: c_int,
            oldpath: *const c_char,
            newdirfd: c_int,
            newpath: *const c_char,
            flags: c_uint,
        ) -> c_int;
    }

    let (from, to) = paths(from, to)?;
    let result = unsafe {
        renameat2(
            AT_FDCWD,
            from.as_ptr(),
            AT_FDCWD,
            to.as_ptr(),
            RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "macos")]
fn publish_no_replace_primitive(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::{c_char, c_int, c_uint};

    const RENAME_EXCL: c_uint = 0x0000_0004;

    unsafe extern "C" {
        fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> c_int;
    }

    let (from, to) = paths(from, to)?;
    let result = unsafe { renamex_np(from.as_ptr(), to.as_ptr(), RENAME_EXCL) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn publish_no_replace_primitive(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    let from = wide(from);
    let to = wide(to);
    let result = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) };
    if result != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn publish_no_replace_primitive(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic no-replace publication is not supported on this platform",
    ))
}

pub(super) fn publish_no_replace(from: &Path, to: &Path) -> Result<()> {
    match publish_no_replace_primitive(from, to) {
        Ok(()) => Ok(()),
        Err(error) if primitive_unsupported(&error) => publish_with_fallback_lock(from, to),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            Err(invalid("Backup archive destination already exists."))
        }
        Err(_) => Err(permission(
            "Backup archive could not be published without replacement.",
        )),
    }
}

#[cfg(unix)]
fn primitive_unsupported(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::Unsupported
        || matches!(
            error.raw_os_error(),
            Some(22) | Some(38) | Some(45) | Some(78) | Some(95) | Some(102)
        )
}

#[cfg(not(unix))]
fn primitive_unsupported(_: &io::Error) -> bool {
    false
}

fn target_publish_lock(destination: &Path) -> io::Result<Arc<Mutex<()>>> {
    let parent = destination
        .parent()
        .filter(|value| !value.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = destination.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "publication destination has no file name",
        )
    })?;
    let key = fs::canonicalize(parent)?.join(name);
    let locks = TARGET_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut locks = locks.lock().unwrap_or_else(|error| error.into_inner());
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) {
        return Ok(lock);
    }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(key, Arc::downgrade(&lock));
    Ok(lock)
}

fn publish_with_fallback_lock(from: &Path, to: &Path) -> Result<()> {
    // Filesystems without a no-replace rename rely on this process-scoped
    // target lock. NekoBox writers in the single application process must use
    // this publication path; external writers that ignore the lock are outside
    // the compatibility guarantee. The source remains a complete temporary
    // object until the final rename, and no placeholder is created at `to`.
    let lock = target_publish_lock(to)
        .map_err(|_| permission("Backup archive publication lock could not be acquired."))?;
    let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    match fs::symlink_metadata(to) {
        Ok(_) => return Err(invalid("Backup archive destination already exists.")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => {
            return Err(permission(
                "Backup archive destination could not be checked.",
            ));
        }
    }
    fs::rename(from, to)
        .map_err(|_| permission("Backup archive could not be published without replacement."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        sync::{
            atomic::{AtomicU64, Ordering},
            Arc, Barrier,
        },
        thread,
    };

    static SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "nekobox-publish-test-{}-{sequence}",
                std::process::id()
            ));
            fs::create_dir(&root).unwrap();
            Self(root.canonicalize().unwrap())
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn never_replaces_an_existing_file() {
        let fixture = Fixture::new();
        let source = fixture.0.join("source");
        let destination = fixture.0.join("destination");
        fs::write(&source, b"new").unwrap();
        fs::write(&destination, b"existing").unwrap();

        assert!(publish_no_replace(&source, &destination).is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"existing");
        assert_eq!(fs::read(&source).unwrap(), b"new");
    }

    #[test]
    fn never_replaces_an_existing_directory() {
        let fixture = Fixture::new();
        let source = fixture.0.join("source");
        let destination = fixture.0.join("destination");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&destination).unwrap();
        fs::write(source.join("new"), b"new").unwrap();
        fs::write(destination.join("existing"), b"existing").unwrap();

        assert!(publish_no_replace(&source, &destination).is_err());
        assert!(destination.join("existing").is_file());
        assert!(!destination.join("new").exists());
        assert!(source.join("new").is_file());
    }

    #[test]
    fn concurrent_publish_has_exactly_one_winner() {
        let fixture = Fixture::new();
        let source_a = fixture.0.join("source-a");
        let source_b = fixture.0.join("source-b");
        let destination = fixture.0.join("destination");
        fs::write(&source_a, b"a").unwrap();
        fs::write(&source_b, b"b").unwrap();
        let barrier = Arc::new(Barrier::new(3));

        let publish = |source: PathBuf, destination: PathBuf, barrier: Arc<Barrier>| {
            thread::spawn(move || {
                barrier.wait();
                publish_no_replace(&source, &destination).is_ok()
            })
        };
        let first = publish(source_a, destination.clone(), Arc::clone(&barrier));
        let second = publish(source_b, destination.clone(), Arc::clone(&barrier));
        barrier.wait();
        let wins = [first.join().unwrap(), second.join().unwrap()]
            .into_iter()
            .filter(|won| *won)
            .count();

        assert_eq!(wins, 1);
        assert!(matches!(
            fs::read(&destination).unwrap().as_slice(),
            b"a" | b"b"
        ));
    }

    #[cfg(unix)]
    #[test]
    fn fallback_lock_never_replaces_existing_files_or_directories() {
        let fixture = Fixture::new();
        let source_file = fixture.0.join("source-file");
        let destination_file = fixture.0.join("destination-file");
        fs::write(&source_file, b"new").unwrap();
        fs::write(&destination_file, b"existing").unwrap();

        assert!(publish_with_fallback_lock(&source_file, &destination_file).is_err());
        assert_eq!(fs::read(&destination_file).unwrap(), b"existing");
        assert_eq!(fs::read(&source_file).unwrap(), b"new");

        let source_directory = fixture.0.join("source-directory");
        let destination_directory = fixture.0.join("destination-directory");
        fs::create_dir(&source_directory).unwrap();
        fs::write(source_directory.join("new"), b"new").unwrap();
        fs::create_dir(&destination_directory).unwrap();

        assert!(publish_with_fallback_lock(&source_directory, &destination_directory).is_err());
        assert!(destination_directory.is_dir());
        assert!(!destination_directory.join("new").exists());
        assert!(source_directory.join("new").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn fallback_lock_publishes_files_and_directories() {
        let fixture = Fixture::new();

        let source_file = fixture.0.join("source-file");
        let destination_file = fixture.0.join("destination-file");
        fs::write(&source_file, b"file").unwrap();
        publish_with_fallback_lock(&source_file, &destination_file).unwrap();
        assert_eq!(fs::read(&destination_file).unwrap(), b"file");

        let source_directory = fixture.0.join("source-directory");
        let destination_directory = fixture.0.join("destination-directory");
        fs::create_dir(&source_directory).unwrap();
        fs::write(source_directory.join("payload"), b"directory").unwrap();
        publish_with_fallback_lock(&source_directory, &destination_directory).unwrap();
        assert_eq!(
            fs::read(destination_directory.join("payload")).unwrap(),
            b"directory"
        );
    }

    #[cfg(unix)]
    #[test]
    fn fallback_lock_has_exactly_one_concurrent_winner() {
        let fixture = Fixture::new();
        let source_a = fixture.0.join("source-a");
        let source_b = fixture.0.join("source-b");
        let destination = fixture.0.join("destination");
        fs::write(&source_a, b"a").unwrap();
        fs::write(&source_b, b"b").unwrap();
        let barrier = Arc::new(Barrier::new(3));
        let publish = |source: PathBuf, destination: PathBuf, barrier: Arc<Barrier>| {
            thread::spawn(move || {
                barrier.wait();
                publish_with_fallback_lock(&source, &destination).is_ok()
            })
        };
        let first = publish(source_a, destination.clone(), Arc::clone(&barrier));
        let second = publish(source_b, destination.clone(), Arc::clone(&barrier));
        barrier.wait();
        let wins = [first.join().unwrap(), second.join().unwrap()]
            .into_iter()
            .filter(|won| *won)
            .count();

        assert_eq!(wins, 1);
        assert!(matches!(
            fs::read(&destination).unwrap().as_slice(),
            b"a" | b"b"
        ));
    }

    #[cfg(unix)]
    #[test]
    fn fallback_failure_does_not_create_destination() {
        let fixture = Fixture::new();
        let missing_source = fixture.0.join("missing-source");
        let destination = fixture.0.join("destination");

        assert!(publish_with_fallback_lock(&missing_source, &destination).is_err());
        assert!(fs::symlink_metadata(&destination).is_err());
    }
}
