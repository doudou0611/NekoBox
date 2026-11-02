#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathSemantics {
    Windows,
    Posix,
}

pub(crate) fn path_semantics_for_path(path: &str) -> PathSemantics {
    if cfg!(windows)
        || (path.as_bytes().get(1) == Some(&b':')
            && matches!(path.as_bytes().get(2).copied(), Some(b'/' | b'\\')))
        || path.starts_with(r"\\")
    {
        PathSemantics::Windows
    } else {
        PathSemantics::Posix
    }
}

fn collapse_separators(path: &str, semantics: PathSemantics) -> String {
    let original = if semantics == PathSemantics::Posix {
        path.to_owned()
    } else {
        path.to_lowercase()
    };
    let mut result = String::with_capacity(original.len());
    let mut previous_separator = false;
    let preserve_leading_double = original.starts_with("//");
    for character in original.chars() {
        let separator =
            character == '/' || (semantics == PathSemantics::Windows && character == '\\');
        let character = if separator { '/' } else { character };
        if separator && previous_separator && !(preserve_leading_double && result == "/") {
            continue;
        }
        previous_separator = separator;
        result.push(character);
    }
    let drive_root = semantics == PathSemantics::Windows
        && result.len() == 3
        && result.as_bytes().get(1) == Some(&b':')
        && result.ends_with('/');
    if result.len() > 1 && result.ends_with('/') && !drive_root {
        result.pop();
    }
    result
}

pub(crate) fn normalize_installation_path(path: &str, semantics: PathSemantics) -> String {
    match semantics {
        PathSemantics::Windows => {
            let converted = path.replace('\\', "/");
            let converted = if converted
                .get(..8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("//?/UNC/"))
            {
                format!("//{}", &converted[8..])
            } else if converted
                .get(..4)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("//?/"))
            {
                converted[4..].to_owned()
            } else {
                converted
            };
            collapse_separators(&converted, semantics)
        }
        PathSemantics::Posix => collapse_separators(path, semantics),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_and_posix_path_keys_keep_their_platform_case_rules() {
        assert_eq!(
            normalize_installation_path(r"\\?\C:\Games\NekoBox\", PathSemantics::Windows),
            "c:/games/nekobox"
        );
        assert_eq!(
            normalize_installation_path(r"C:\", PathSemantics::Windows),
            "c:/"
        );
        assert_eq!(
            normalize_installation_path("C:/", PathSemantics::Windows),
            "c:/"
        );
        assert_eq!(
            normalize_installation_path(r"\\Server\Share\Game", PathSemantics::Windows),
            "//server/share/game"
        );
        assert_eq!(
            normalize_installation_path(r"\\?\UNC\Server\Share", PathSemantics::Windows),
            "//server/share"
        );
        assert_eq!(
            normalize_installation_path(r"\\?\uNc\Server\Share\Game", PathSemantics::Windows),
            "//server/share/game"
        );
        assert_eq!(
            normalize_installation_path("/Games/NekoBox/", PathSemantics::Posix),
            "/Games/NekoBox"
        );
        assert_eq!(normalize_installation_path("/", PathSemantics::Posix), "/");
        assert_eq!(
            normalize_installation_path("//Server/Share", PathSemantics::Posix),
            "//Server/Share"
        );
        assert_ne!(
            normalize_installation_path("/Games/NEKO", PathSemantics::Posix),
            normalize_installation_path("/Games/neko", PathSemantics::Posix)
        );
    }
}
