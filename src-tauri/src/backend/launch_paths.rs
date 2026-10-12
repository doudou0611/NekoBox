use std::path::{Path, PathBuf};

// Validation keeps canonical paths. Child runtimes get ordinary Windows paths.
pub(super) fn game_process_path(path: &Path) -> PathBuf {
    let Some(value) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(unc) = value.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    if let Some(drive) = value.strip_prefix(r"\\?\") {
        let bytes = drive.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\'
        {
            return PathBuf::from(drive);
        }
    }
    path.to_path_buf()
}

pub(super) fn game_executable_path(path: &Path) -> PathBuf {
    // Ren'Py's legacy root launcher quotes argv[0] for _wexecv by doubling
    // every backslash. This corrupts an absolute UNC prefix even after removing
    // the verbatim prefix. Forward slashes avoid that bootstrap bug. Restrict
    // this spelling to the legacy layout, keeping other games unchanged.
    let ordinary = game_process_path(path);
    if legacy_renpy_launcher(path) {
        if let Some(value) = ordinary.to_str() {
            return PathBuf::from(value.replace('\\', "/"));
        }
    }
    ordinary
}

fn legacy_renpy_launcher(path: &Path) -> bool {
    path.parent().is_some_and(|root| {
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            && path.with_extension("py").is_file()
            && root.join("renpy/__init__.py").is_file()
            && path
                .file_name()
                .is_some_and(|name| root.join("lib/windows-i686").join(name).is_file())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_legacy_root_launchers_use_forward_slashes() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "nekobox-launch-path-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("lib/windows-i686")).unwrap();
        std::fs::create_dir_all(root.join("renpy")).unwrap();
        let exe = root.join("game.exe");
        std::fs::write(&exe, b"fixture").unwrap();
        std::fs::write(root.join("game.py"), b"fixture").unwrap();
        std::fs::write(root.join("renpy/__init__.py"), b"fixture").unwrap();
        assert!(!legacy_renpy_launcher(&exe));
        assert_eq!(game_executable_path(&exe), game_process_path(&exe));
        std::fs::write(root.join("lib/windows-i686/game.exe"), b"fixture").unwrap();
        let canonical = exe.canonicalize().unwrap();
        assert!(legacy_renpy_launcher(&canonical));
        let expected = game_process_path(&canonical)
            .to_str()
            .unwrap()
            .replace('\\', "/");
        assert_eq!(game_executable_path(&canonical), PathBuf::from(expected));
        assert!(!legacy_renpy_launcher(
            &root.join("lib/windows-i686/game.exe")
        ));
        std::fs::remove_dir_all(root).unwrap();
    }
}
