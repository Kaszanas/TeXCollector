//! Finds the files that commands refer to.

use std::fs;
use std::path::{Path, PathBuf};

/// Turn a file name as written in LaTeX into a file system path.
///
/// LaTeX accepts quoted names, and escaped underscores are common.
pub fn file_name(written: &str) -> String {
    written.trim_matches('"').replace(r"\_", "_")
}

/// Find the first of `candidates` that exists.
///
/// LaTeX resolves every path from the directory it runs in, even in nested
/// files, so `root_dir` is searched first. `source_dir`, the directory of the
/// file containing the command, comes second. That supports articles whose
/// nested paths are written relative to the file they are in.
pub fn find_file(root_dir: &Path, source_dir: &Path, candidates: &[String]) -> Option<PathBuf> {
    let in_root = find_in(root_dir, candidates);
    let in_source = find_in(source_dir, candidates);
    if let (Some(used), Some(other)) = (&in_root, &in_source) {
        if differ(used, other) {
            log::warn!(
                "[resolve] ambiguous path: using {} as LaTeX does, not {}",
                used.display(),
                other.display()
            );
        }
    }
    in_root.or(in_source)
}

fn find_in(dir: &Path, candidates: &[String]) -> Option<PathBuf> {
    candidates
        .iter()
        .map(|candidate| dir.join(candidate))
        .find(|path| path.is_file())
}

/// Whether two paths lead to files with different content.
fn differ(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) if a == b => false,
        _ => fs::read(a).ok() != fs::read(b).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn root_directory_is_searched_before_source_directory() {
        let temp = tempdir().unwrap();
        let (root, source) = (temp.path().join("root"), temp.path().join("source"));
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&source).unwrap();
        let find = |name: &str| find_file(&root, &source, &[format!("{name}.tex"), name.into()]);

        assert_eq!(find("a"), None);
        fs::write(source.join("a.tex"), "source").unwrap();
        assert_eq!(find("a"), Some(source.join("a.tex")));
        // Any match in the root directory wins, whatever its extension.
        fs::write(root.join("a"), "root").unwrap();
        assert_eq!(find("a"), Some(root.join("a")));
    }

    #[test]
    fn file_names_are_unquoted_and_unescaped() {
        assert_eq!(file_name(r#""my file""#), "my file");
        assert_eq!(file_name(r"shap\_bar"), "shap_bar");
    }
}
