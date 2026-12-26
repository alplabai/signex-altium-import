//! The image-file guards of `Output` (#92).

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// A fresh, empty folder for one test, removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("sai-output-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn output(dir: &Path, force: bool) -> Output {
    Output {
        dir: dir.to_path_buf(),
        force,
        written: Vec::new(),
        kept: Vec::new(),
    }
}

fn asset(bytes: &[u8]) -> ImageAsset {
    ImageAsset {
        path: "assets/images/logo-0123456789ab.png".into(),
        bytes: bytes.to_vec(),
    }
}

fn put(dir: &Path, bytes: &[u8]) -> PathBuf {
    let path = dir.join("assets/images/logo-0123456789ab.png");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn a_file_with_the_same_bytes_is_kept_and_listed() {
    let dir = Dir::new();
    let path = put(&dir.0, b"same");
    let mut out = output(&dir.0, false);
    let assets = [asset(b"same")];
    out.check_assets(&assets).unwrap();
    out.write_assets(&assets).unwrap();
    assert_eq!(out.kept, [path.clone()]);
    assert_eq!(out.written, [path.clone()]);
    assert_eq!(std::fs::read(&path).unwrap(), b"same");
}

#[test]
fn a_file_with_other_bytes_is_refused_unless_forced() {
    let dir = Dir::new();
    let path = put(&dir.0, b"old");
    let assets = [asset(b"new")];
    let refused = output(&dir.0, false).check_assets(&assets).unwrap_err();
    assert!(refused.to_string().contains("--force"), "{refused}");
    assert_eq!(std::fs::read(&path).unwrap(), b"old");
    let mut out = output(&dir.0, true);
    out.check_assets(&assets).unwrap();
    out.write_assets(&assets).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
    assert_eq!(out.written, [path]);
    assert!(out.kept.is_empty());
}

#[test]
fn a_new_file_is_written_with_its_folders() {
    let dir = Dir::new();
    let mut out = output(&dir.0, false);
    let assets = [asset(b"x"), asset(b"x")];
    out.check_assets(&assets).unwrap();
    out.write_assets(&assets).unwrap();
    assert_eq!(out.written.len(), 1, "one path, written once");
    assert_eq!(std::fs::read(&out.written[0]).unwrap(), b"x");
}

#[cfg(unix)]
mod links {
    use super::*;

    /// `assets` or `assets/images` as a link elsewhere: refused, even
    /// with `--force`, and nothing written through it.
    #[test]
    fn a_linked_asset_folder_is_refused_even_when_forced() {
        for linked in ["assets", "assets/images"] {
            let dir = Dir::new();
            let elsewhere = Dir::new();
            let link = dir.0.join(linked);
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&elsewhere.0, &link).unwrap();
            let assets = [asset(b"x")];
            let refused = output(&dir.0, true).check_assets(&assets).unwrap_err();
            assert!(
                refused.to_string().contains("symbolic link"),
                "{linked}: {refused}"
            );
            assert_eq!(
                std::fs::read_dir(&elsewhere.0).unwrap().count(),
                0,
                "{linked}"
            );
        }
    }
}
