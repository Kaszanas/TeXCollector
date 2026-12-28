//! Collects everything an expanded article references into a self-contained
//! submission bundle.
//!
//! Unlike `\input`, these commands can't be replaced with the content of the
//! file. The file is copied into the output directory instead, and the path in
//! the command is rewritten to match.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result};

use crate::commands::CommandKind;
use crate::expand::Article;
use crate::resolve::{file_name, find_file};
use crate::scanner::find_commands;

pub fn save_to_file(output: &[u8], path: &Path) -> Result<()> {
    fs::write(path, output).with_context(|| format!("failed to write {}", path.display()))
}

/// Copy the files `article` references into `output_dir` and return its text
/// with the paths rewritten. Only the path in a command changes.
///
/// `root_dir` is the directory of the article's main file.
pub fn collect_files(article: &Article, root_dir: &Path, output_dir: &Path) -> Vec<u8> {
    let mut collector = Collector {
        root_dir,
        output_dir,
        graphics_dirs: vec![String::new()],
        copied: 0,
        scanned: HashSet::new(),
    };
    let source = &article.text;
    let mut output = Vec::with_capacity(source.len());
    let mut copied_until = 0;
    for command in find_commands(source) {
        let argument = command.argument_text(source);
        let argument = String::from_utf8_lossy(&argument);
        let source_dir = article.source_dir(command.range.start);
        let extensions = command.known.extensions;

        let replacement = match command.known.kind {
            CommandKind::GraphicsPath => Some(collector.set_graphics_path(&argument)),
            CommandKind::Graphic => {
                let relocated = collector.relocate_graphic(&argument, source_dir, extensions);
                if relocated.is_none() {
                    log::warn!("[collect] file not found, leaving path as-is: {argument}");
                }
                relocated
            }
            CommandKind::Class | CommandKind::Package | CommandKind::Bibliography => {
                Some(collector.relocate_list(&argument, source_dir, extensions))
            }
            _ => None,
        };
        if let Some(replacement) = replacement.filter(|text| *text != argument) {
            output.extend(&source[copied_until..command.argument.start]);
            output.extend(replacement.as_bytes());
            copied_until = command.argument.end;
        }
    }
    output.extend(&source[copied_until..]);
    log::info!("[collect] Copied {} file(s).", collector.copied);
    output
}

/// Copy the already-built `<input stem>.bbl`, renamed to match the output
/// stem, so the bibliography compiles without re-running bibtex.
pub fn copy_compiled_bibliography(input_path: &Path, output_path: &Path) {
    let source = input_path.with_extension("bbl");
    if !source.is_file() {
        log::warn!(
            "[collect] no compiled bibliography found at {}.",
            source.display()
        );
        return;
    }
    copy(&source, &output_path.with_extension("bbl"));
}

struct Collector<'a> {
    root_dir: &'a Path,
    output_dir: &'a Path,
    /// Prefixes tried for graphics: none, then those set by `\graphicspath`.
    graphics_dirs: Vec<String>,
    copied: usize,
    /// Local classes and packages whose dependencies were already collected.
    scanned: HashSet<PathBuf>,
}

impl Collector<'_> {
    /// Copy the file written as `written` in a command and return its new path,
    /// written the same way. Returns `None` if the file can't be copied.
    ///
    /// `prefixes` are directories to try in front of the name, in order.
    fn relocate(
        &mut self,
        written: &str,
        source_dir: &Path,
        extensions: &[&str],
        prefixes: &[String],
    ) -> Option<String> {
        let name = file_name(written);
        let mut candidates = Vec::new();
        let has_extension = extensions
            .iter()
            .any(|extension| name.ends_with(&format!(".{extension}")));
        for prefix in prefixes {
            let path = format!("{prefix}{name}");
            if has_extension {
                candidates.push(path.clone());
            }
            for extension in extensions {
                candidates.push(format!("{path}.{extension}"));
            }
            if !has_extension {
                candidates.push(path);
            }
        }
        let (source, candidate) = find_file(self.root_dir, source_dir, &candidates)?;

        let destination = destination(&source, candidate, self.root_dir);
        if !copy(&source, &self.output_dir.join(&destination)) {
            return None;
        }
        self.copied += 1;
        if source
            .extension()
            .is_some_and(|ext| ext == "cls" || ext == "sty")
        {
            self.collect_dependencies(&source);
        }

        let mut path = destination;
        let complete = prefixes
            .iter()
            .any(|prefix| *candidate == format!("{prefix}{name}"));
        if !complete {
            // The extension was left out, so leave it out again.
            path.truncate(path.rfind('.').unwrap_or(path.len()));
        }
        if written.contains(r"\_") {
            path = path.replace('_', r"\_");
        }
        if written.starts_with('"') {
            path = format!("\"{path}\"");
        }
        Some(path)
    }

    fn relocate_graphic(
        &mut self,
        written: &str,
        source_dir: &Path,
        extensions: &[&str],
    ) -> Option<String> {
        let prefixes = self.graphics_dirs.clone();
        self.relocate(written, source_dir, extensions, &prefixes)
    }

    /// Relocate every entry of a comma-separated list. Entries that aren't
    /// found, such as those provided by the LaTeX distribution, stay as is.
    fn relocate_list(&mut self, list: &str, source_dir: &Path, extensions: &[&str]) -> String {
        let entries: Vec<String> = list
            .split(',')
            .map(|entry| {
                let name = entry.trim();
                match self.relocate(name, source_dir, extensions, &[String::new()]) {
                    Some(relocated) => entry.replace(name, &relocated),
                    None => entry.to_string(),
                }
            })
            .collect();
        entries.join(",")
    }

    /// Remember the directories listed in a `\graphicspath` argument, such as
    /// `{../figures/}{images/}`, and return them as they are in the bundle.
    fn set_graphics_path(&mut self, argument: &str) -> String {
        let directories: Vec<&str> = argument
            .split(['{', '}'])
            .map(str::trim)
            .filter(|directory| !directory.is_empty())
            .collect();
        self.graphics_dirs = std::iter::once("")
            .chain(directories.iter().copied())
            .map(file_name)
            .collect();
        directories
            .iter()
            .map(|directory| format!("{{{}}}", directory.trim_start_matches("../")))
            .collect()
    }

    /// Collect the files that a local class or package loads itself.
    ///
    /// These files are copied unchanged, so a path in them can't be rewritten.
    fn collect_dependencies(&mut self, style_file: &Path) {
        if !self.scanned.insert(normalize(style_file)) {
            return;
        }
        let Ok(source) = fs::read(style_file) else {
            return;
        };
        let source_dir = style_file.parent().unwrap_or(self.root_dir);
        for command in find_commands(&source) {
            if !matches!(
                command.known.kind,
                CommandKind::Class
                    | CommandKind::Package
                    | CommandKind::Input
                    | CommandKind::Graphic
            ) {
                continue;
            }
            let written = command.argument_text(&source);
            let written = String::from_utf8_lossy(&written);
            if self.relocate_list(&written, source_dir, command.known.extensions) != written {
                log::warn!(
                    "[collect] {} refers to {written}, which has another path in the output",
                    style_file.display()
                );
            }
        }
    }
}

/// Where to put a file in the bundle, relative to the output directory.
///
/// Files below the main file's directory keep their place. For others, the
/// leading `../` are dropped: `../figures/x.pdf` becomes `figures/x.pdf`.
fn destination(source: &Path, written: &str, root_dir: &Path) -> String {
    let source = normalize(source);
    let relative = match source.strip_prefix(normalize(root_dir)) {
        Ok(below_root) => below_root.to_path_buf(),
        Err(_) if Path::new(written).is_absolute() => {
            source.file_name().map(PathBuf::from).unwrap_or_default()
        }
        Err(_) => normalize(Path::new(written)),
    };
    let names: Vec<_> = relative
        .components()
        .filter(|component| matches!(component, Component::Normal(_)))
        .map(|component| component.as_os_str().to_string_lossy())
        .collect();
    names.join("/")
}

/// Resolve `.` and `..` without accessing the file system.
fn normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir if normalized.file_name().is_some() => {
                normalized.pop();
            }
            _ => normalized.push(component),
        }
    }
    normalized
}

/// Copy a file, creating the directories it needs. Logs a warning on failure.
fn copy(source: &Path, destination: &Path) -> bool {
    let result = destination
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::copy(source, destination));
    if let Err(err) = &result {
        log::warn!(
            "[collect] failed to copy {} -> {}: {err}",
            source.display(),
            destination.display()
        );
    }
    result.is_ok()
}

/// Tests that create, read or copy files.
#[cfg(test)]
mod filesystem_tests {
    use super::*;
    use tempfile::{tempdir, TempDir};

    /// A project whose main file is in `pre_print/`, next to `files`.
    struct Project(TempDir);

    impl Project {
        fn new(files: &[&str]) -> Self {
            let temp = tempdir().unwrap();
            fs::create_dir_all(temp.path().join("pre_print")).unwrap();
            for name in files {
                let path = temp.path().join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, name).unwrap();
            }
            Self(temp)
        }

        fn collect_from(&self, source_dir: &str, source: &str) -> String {
            let article = Article::new(source.as_bytes(), &self.0.path().join(source_dir));
            let root_dir = self.0.path().join("pre_print");
            let output = collect_files(&article, &root_dir, &self.0.path().join("output"));
            String::from_utf8(output).unwrap()
        }

        fn collect(&self, source: &str) -> String {
            self.collect_from("pre_print", source)
        }

        /// Content of a collected file, which is the path it was copied from.
        fn collected(&self, name: &str) -> String {
            fs::read_to_string(self.0.path().join("output").join(name)).unwrap_or_default()
        }
    }

    #[test]
    fn graphics_are_copied_and_only_their_path_is_rewritten() {
        let project = Project::new(&["figures/plot.png"]);
        assert_eq!(
            project.collect("a \\includegraphics [width=\\linewidth] % b\n{../figures/plot.png} c"),
            "a \\includegraphics [width=\\linewidth] % b\n{figures/plot.png} c"
        );
        assert_eq!(project.collected("figures/plot.png"), "figures/plot.png");
    }

    #[test]
    fn paths_that_need_no_change_are_kept_as_written() {
        let project = Project::new(&["pre_print/plot.png"]);
        let source = r"\includegraphics{ plot.png }";
        assert_eq!(project.collect(source), source);
        assert_eq!(project.collected("plot.png"), "pre_print/plot.png");
    }

    #[test]
    fn extension_may_be_left_out() {
        let project = Project::new(&["figures/plot.v1.pdf", "f.pdf"]);
        assert_eq!(
            project.collect(r"\includegraphics{../figures/plot.v1}"),
            r"\includegraphics{figures/plot.v1}"
        );
        assert!(!project.collected("figures/plot.v1.pdf").is_empty());
        assert_eq!(
            project.collect(r"\includegraphics{../f}"),
            r"\includegraphics{f}"
        );
    }

    #[test]
    fn escapes_and_quotes_are_kept() {
        let project = Project::new(&["figures/shap_bar.pdf", "figures/my plot.pdf"]);
        assert_eq!(
            project.collect(r"\includegraphics{../figures/shap\_bar.pdf}"),
            r"\includegraphics{figures/shap\_bar.pdf}"
        );
        assert_eq!(
            project.collect(r#"\includegraphics{"../figures/my plot"}"#),
            r#"\includegraphics{"figures/my plot"}"#
        );
        assert!(!project.collected("figures/shap_bar.pdf").is_empty());
    }

    #[test]
    fn graphicspath_is_used_to_find_graphics() {
        let project = Project::new(&["figures/a.png", "pre_print/images/b.png"]);
        assert_eq!(
            project.collect(
                r"\graphicspath{{../figures/}{images/}}\includegraphics{a}\includegraphics{b.png}"
            ),
            r"\graphicspath{{figures/}{images/}}\includegraphics{figures/a}\includegraphics{images/b.png}"
        );
        assert_eq!(project.collected("figures/a.png"), "figures/a.png");
        assert_eq!(project.collected("images/b.png"), "pre_print/images/b.png");
    }

    #[test]
    fn graphics_in_nested_files_may_be_relative_to_that_file() {
        let project = Project::new(&["pre_print/results/figures/a.png", "shared/b.png"]);
        assert_eq!(
            project.collect_from("pre_print/results", r"\includegraphics{figures/a.png}"),
            r"\includegraphics{results/figures/a.png}"
        );
        assert_eq!(
            project.collect_from("pre_print/results", r"\includegraphics{../../shared/b.png}"),
            r"\includegraphics{shared/b.png}"
        );
        assert!(!project.collected("results/figures/a.png").is_empty());
    }

    #[test]
    fn local_classes_and_packages_are_copied() {
        // The two examples from issue #9.
        let project = Project::new(&["pre_print/arxiv.sty", "pre_print/wlscirep.cls"]);
        for source in [
            r"\documentclass{article} \usepackage{url, arxiv}",
            r"\documentclass[fleqn,10pt]{wlscirep}",
        ] {
            assert_eq!(project.collect(source), source);
        }
        assert!(!project.collected("arxiv.sty").is_empty());
        assert!(!project.collected("wlscirep.cls").is_empty());
        let files = fs::read_dir(project.0.path().join("output")).unwrap();
        assert_eq!(files.count(), 2, "nothing else is copied");
    }

    #[test]
    fn classes_and_packages_in_other_directories_are_relocated() {
        let project = Project::new(&["styles/journal.cls", "styles/a.sty", "styles/b.sty"]);
        assert_eq!(
            project.collect(
                "\\documentclass{../styles/journal}\n\\usepackage{../styles/a,\n  ../styles/b}"
            ),
            "\\documentclass{styles/journal}\n\\usepackage{styles/a,\n  styles/b}"
        );
        assert!(!project.collected("styles/b.sty").is_empty());
    }

    #[test]
    fn dependencies_of_local_classes_and_packages_are_copied() {
        let project = Project::new(&["pre_print/c.sty", "pre_print/logo.pdf"]);
        let write = |name: &str, content: &str| {
            fs::write(project.0.path().join("pre_print").join(name), content).unwrap();
        };
        write("a.cls", r"\LoadClass{article} \RequirePackage{b}");
        // Packages that load each other must not loop forever.
        write(
            "b.sty",
            r"\RequirePackage{c, b, url} \includegraphics{logo}",
        );

        project.collect(r"\documentclass{a}");

        for name in ["a.cls", "b.sty", "c.sty", "logo.pdf"] {
            assert!(!project.collected(name).is_empty(), "{name} is missing");
        }
    }

    #[test]
    fn local_bibliographies_are_copied_and_others_are_kept() {
        let project = Project::new(&["sources.bib", "more.bib"]);
        assert_eq!(
            project.collect(r"\bibliography{IEEEabrv, ../sources,../more.bib}"),
            r"\bibliography{IEEEabrv, sources,more.bib}"
        );
        assert!(!project.collected("sources.bib").is_empty());
        assert!(!project.collected("more.bib").is_empty());
    }

    #[test]
    fn compiled_bibliography_is_renamed_to_match_the_output() {
        let project = Project::new(&["pre_print/main.bbl", "output/.keep"]);
        copy_compiled_bibliography(
            &project.0.path().join("pre_print/main.tex"),
            &project.0.path().join("output/collected.tex"),
        );
        assert_eq!(project.collected("collected.bbl"), "pre_print/main.bbl");
    }
}

/// Tests of the text handling alone. The directories don't exist, so nothing
/// is found or copied.
#[cfg(test)]
mod text_tests {
    use super::*;

    fn unchanged(source: &str) {
        let root_dir = Path::new("does-not-exist");
        let output_dir = Path::new("does-not-exist-either");
        let article = Article::new(source.as_bytes(), root_dir);

        let output = collect_files(&article, root_dir, output_dir);

        assert_eq!(String::from_utf8(output).unwrap(), source);
        assert!(!output_dir.exists());
    }

    #[test]
    fn missing_files_leave_commands_as_is() {
        unchanged(r"\includegraphics[width=\linewidth]{../figures/a.png}");
        unchanged(r"\documentclass[a4paper]{article} \usepackage[utf8]{inputenc}");
        unchanged(r"\bibliography{IEEEabrv,../sources.bib}");
    }

    #[test]
    fn commands_in_comments_are_ignored() {
        // This file exists, so it would be copied if the comment were read.
        unchanged(&format!(
            "% \\includegraphics{{{}/Cargo.toml}}",
            env!("CARGO_MANIFEST_DIR")
        ));
    }

    #[test]
    fn unrelated_text_is_left_alone() {
        unchanged("");
        unchanged("Plain text, 100\\% ünïcode \\\\ and \\emph{markup}.\n");
        unchanged(r"\includegraphicsx{a.png} \bibliographystyle{IEEEtran}");
    }

    #[test]
    fn destination_stays_inside_the_bundle() {
        let root = Path::new("/project/main");
        for (written, expected) in [
            ("a/x.png", "a/x.png"),
            ("./a//x.png", "a/x.png"),
            ("../a/x.png", "a/x.png"),
            ("a/../../b/x.png", "b/x.png"),
            ("../main/a/x.png", "a/x.png"),
        ] {
            assert_eq!(destination(&root.join(written), written, root), expected);
        }
    }
}
