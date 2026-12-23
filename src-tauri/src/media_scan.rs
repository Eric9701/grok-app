//! Exclusions for automatic searches only. Explicit file opens bypass this policy.
use std::path::Path;

#[cfg(any(target_os = "macos", test))]
const MEDIA_DIRS: &[&str] = &["Pictures", "Music", "Movies", "Library/Photos"];
#[cfg(any(target_os = "macos", test))]
const BUNDLES: &[&str] = &[
    "photoslibrary",
    "musiclibrary",
    "imovielibrary",
    "fcpbundle",
];

#[cfg(any(target_os = "macos", test))]
fn excluded(path: &Path, home: Option<&Path>) -> bool {
    if let Some(relative) = home.and_then(|home| path.strip_prefix(home).ok()) {
        if MEDIA_DIRS.iter().any(|dir| {
            let mut parts = relative.iter();
            Path::new(dir).iter().all(|name| {
                parts
                    .next()
                    .is_some_and(|part| part.eq_ignore_ascii_case(name))
            })
        }) {
            return true;
        }
    }
    path.iter().any(|part| {
        Path::new(part).extension().is_some_and(|ext| {
            BUNDLES
                .iter()
                .any(|suffix| ext.eq_ignore_ascii_case(std::ffi::OsStr::new(suffix)))
        })
    })
}

/// Skip protected media trees before opening a directory during discovery.
#[inline]
pub fn skip_media_path(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        static HOME: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
        excluded(path, HOME.get_or_init(std::env::home_dir).as_deref())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

/// Use the path-aware Rust walker when the root contains a home media directory.
/// A broad glob like !Music would also prune ordinary project directories.
#[cfg(target_os = "macos")]
pub fn configure_rg(cmd: &mut std::process::Command, root: &Path) -> bool {
    if let Some(home) = std::env::home_dir() {
        if MEDIA_DIRS
            .iter()
            .any(|name| home.join(name).starts_with(root))
        {
            return false;
        }
    }
    for suffix in BUNDLES {
        cmd.arg("--iglob").arg(format!("!*.{suffix}"));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_home_media_but_not_project_names() {
        let home = Path::new("/Users/alice");
        for name in ["Pictures", "music/album", "Movies", "Library/Photos/x"] {
            assert!(excluded(&home.join(name), Some(home)), "{name}");
        }
        for name in [
            "repo/Music",
            "repo/Pictures",
            "Movies2",
            "Library/Photoshop",
            "repo/Movies",
        ] {
            assert!(!excluded(&home.join(name), Some(home)), "{name}");
        }
    }

    #[test]
    fn skips_bundles_on_any_volume() {
        for name in [
            "A.PhotosLibrary",
            "A.musiclibrary/db",
            "A.imovielibrary",
            "A.fcpbundle/x",
        ] {
            assert!(excluded(
                Path::new("/Volumes/share").join(name).as_path(),
                None
            ));
        }
        assert!(!excluded(Path::new("A.photoslibrary.bak"), None));
    }
}
