//! Tests for the output directory setting.

use std::fs;

use tempfile::{tempdir, TempDir};
use texcollector::paths::resolve_paths;

fn project() -> TempDir {
    let root = tempdir().unwrap();
    fs::create_dir_all(root.path().join("pre_print")).unwrap();
    fs::write(root.path().join("pre_print/main.tex"), "content").unwrap();
    root
}

#[test]
fn creates_missing_output_directory() {
    let root = project();
    let output = root.path().join("new/nested");

    let resolved =
        resolve_paths(&root.path().join("pre_print/main.tex"), &output, "out.tex").unwrap();

    assert!(output.is_dir());
    assert_eq!(
        resolved.output_file_path,
        resolved.output_dir.join("out.tex")
    );
}

#[test]
fn rejects_input_directory_as_output() {
    let root = project();
    let input_dir = root.path().join("pre_print");

    // A different spelling of the same directory must be caught as well.
    for output in [input_dir.clone(), input_dir.join("../pre_print")] {
        let error = resolve_paths(&input_dir.join("main.tex"), &output, "out.tex").unwrap_err();
        assert!(error.to_string().contains("must differ"), "{error}");
    }
}

#[test]
fn rejects_output_file_name_with_directory() {
    let root = project();
    let output = root.path().join("out");

    for name in ["../main.tex", "sub/out.tex", "out.tex/", "..", ""] {
        let result = resolve_paths(&root.path().join("pre_print/main.tex"), &output, name);
        assert!(result.is_err(), "{name:?} should be rejected");
    }
    assert!(!output.exists(), "nothing is created for a rejected name");
}

#[test]
fn rejects_missing_input_file() {
    let root = project();
    let error = resolve_paths(&root.path().join("no.tex"), root.path(), "out.tex").unwrap_err();
    assert!(error.to_string().contains("main file not found"), "{error}");
}
