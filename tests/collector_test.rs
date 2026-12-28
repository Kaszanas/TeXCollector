//! End-to-end tests running the `texcollector` binary.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::tempdir;

/// Run the binary with an empty `PATH`, so it can't rely on external tools.
fn run(input: &Path, output_dir: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_texcollector"))
        .arg("--input-file")
        .arg(input)
        .arg("--output-path")
        .arg(output_dir)
        .args(arguments)
        .env("PATH", "")
        .output()
        .unwrap()
}

/// Write `files` to a new project and collect the first one.
fn collect(files: &[(&str, &str)], arguments: &[&str]) -> Result<String, String> {
    let root = tempdir().unwrap();
    for (name, content) in files {
        let path = root.path().join("project").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let output_dir = root.path().join("output");
    let result = run(
        &root.path().join("project").join(files[0].0),
        &output_dir,
        arguments,
    );
    if result.status.success() {
        Ok(fs::read_to_string(output_dir.join("collected.tex")).unwrap())
    } else {
        Err(String::from_utf8_lossy(&result.stderr).into_owned())
    }
}

#[test]
fn collects_fixture_project_into_self_contained_bundle() {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let output = tempdir().unwrap();

    let result = run(&files.join("input/pre_print/main.tex"), output.path(), &[]);
    assert!(result.status.success(), "{result:?}");

    // A checkout older than .gitattributes may still have CRLF fixtures.
    let read = |path| fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    assert_eq!(
        read(output.path().join("collected.tex")),
        read(files.join("expected/collected.tex"))
    );

    for name in [
        "figures/picture.png",
        "arxiv.sty",
        "sources.bib",
        "collected.bbl",
    ] {
        assert!(output.path().join(name).is_file(), "{name} is missing");
    }
}

#[test]
fn inputs_are_expanded_recursively() {
    let collected = collect(
        &[
            ("main.tex", "\\input{a}\n\\input b.tex\nend\n"),
            ("a.tex", "A \\input{b}\n"),
            ("b.tex", "B\n"),
        ],
        &[],
    );
    assert_eq!(collected.unwrap(), "A B\nB\nend\n");
}

#[test]
fn include_starts_and_ends_a_page_and_respects_includeonly() {
    let collected = collect(
        &[
            ("main.tex", "\\includeonly{a}\n\\include{a}\n\\include{b}\n"),
            ("a.tex", "A\n"),
            ("b.tex", "B\n"),
        ],
        &[],
    );
    assert_eq!(
        collected.unwrap(),
        "\\includeonly{a}\n\\clearpage\nA\n\\clearpage\n\\clearpage\n"
    );
}

#[test]
fn nested_paths_may_be_relative_to_the_file_they_are_in() {
    // The example from issue #10.
    let collected = collect(
        &[
            ("a/b/pre_print/main.tex", "\\input{../1_introduction.tex}\n"),
            (
                "a/b/1_introduction.tex",
                "\\section{Introduction}\n\\input{../../1_introduction_content.tex}\n",
            ),
            ("1_introduction_content.tex", "Content\n"),
        ],
        &[],
    );
    assert_eq!(collected.unwrap(), "\\section{Introduction}\nContent\n");
}

#[test]
fn nested_paths_relative_to_the_main_file_take_precedence() {
    let collected = collect(
        &[
            ("main.tex", "\\input{sections/a}\n"),
            ("sections/a.tex", "\\input{b}\n"),
            ("sections/b.tex", "next to a.tex\n"),
            ("b.tex", "next to main.tex\n"),
        ],
        &[],
    );
    assert_eq!(collected.unwrap(), "next to main.tex\n");
}

#[test]
fn figures_in_nested_files_are_collected() {
    // The path in a.tex is relative to a.tex, the one after it to main.tex.
    let collected = collect(
        &[
            ("main.tex", "\\input{sections/a}\n\\includegraphics{plot}\n"),
            ("sections/a.tex", "\\includegraphics{figures/plot}\n"),
            ("sections/figures/plot.pdf", "nested"),
            ("plot.png", "main"),
        ],
        &[],
    );
    assert_eq!(
        collected.unwrap(),
        "\\includegraphics{sections/figures/plot}\n\\includegraphics{plot}\n"
    );
}

#[test]
fn text_that_is_not_utf8_is_unchanged() {
    let root = tempdir().unwrap();
    let input = root.path().join("project");
    fs::create_dir_all(&input).unwrap();
    // "é" in Latin-1 and in UTF-8, in the same article.
    fs::write(input.join("main.tex"), b"caf\xe9 \\input{a}\n").unwrap();
    fs::write(input.join("a.tex"), "café \\includegraphics{b.png}\n").unwrap();
    fs::write(input.join("b.png"), "").unwrap();

    let output = root.path().join("output");
    assert!(run(&input.join("main.tex"), &output, &[]).status.success());

    assert_eq!(
        fs::read(output.join("collected.tex")).unwrap(),
        b"caf\xe9 caf\xc3\xa9 \\includegraphics{b.png}\n"
    );
}

#[test]
fn missing_input_is_left_as_is() {
    let source = "\\input{missing} \\include{missing}\n";
    assert_eq!(collect(&[("main.tex", source)], &[]).unwrap(), source);
}

#[test]
fn circular_input_is_an_error() {
    let error = collect(
        &[("main.tex", "\\input{a}"), ("a.tex", "\\input{main}")],
        &[],
    )
    .unwrap_err();
    assert!(error.contains("file includes itself"), "{error}");
}

#[test]
fn comments_are_removed_unless_requested() {
    let files = [("main.tex", "a % private\n% private\nb\n")];
    assert_eq!(collect(&files, &[]).unwrap(), "a %\nb\n");
    assert_eq!(collect(&files, &["--keep-comments"]).unwrap(), files[0].1);
}
