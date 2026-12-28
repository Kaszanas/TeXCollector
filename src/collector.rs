//! Collects everything an expanded article references (figures, local `.sty`
//! packages, bibliography `.bib`/`.bbl`) into a self-contained submission
//! bundle, rewriting relative paths that would otherwise climb out of the
//! output directory.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result};

use crate::commands::CommandKind;
use crate::scanner::{find_commands, Command};

pub fn save_to_file(output: &[u8], path: &Path) -> Result<()> {
    fs::write(path, output).with_context(|| format!("failed to write {}", path.display()))
}

/// Replace the argument of every command of the given kind with the text
/// returned by `rewrite`. `None` leaves the command as it is.
fn rewrite_arguments(
    tex_source: &[u8],
    kind: CommandKind,
    mut rewrite: impl FnMut(&str) -> Option<String>,
) -> Vec<u8> {
    let mut output = Vec::with_capacity(tex_source.len());
    let mut copied_until = 0;
    for command in find_commands(tex_source) {
        if command.known.kind != kind {
            continue;
        }
        if let Some(replacement) = rewrite(&argument_text(&command, tex_source)) {
            output.extend(&tex_source[copied_until..command.argument.start]);
            output.extend(replacement.as_bytes());
            copied_until = command.argument.end;
        }
    }
    output.extend(&tex_source[copied_until..]);
    output
}

fn argument_text(command: &Command, tex_source: &[u8]) -> String {
    String::from_utf8_lossy(&command.argument_text(tex_source)).into_owned()
}

/// Copy a single `\`-escaped relative path referenced from `input_dir` into
/// `output_dir`, stripping any leading `../` so the result no longer climbs
/// out of `output_dir` (e.g. `../figures_tables/x.pdf` -> `figures_tables/x.pdf`).
///
/// Returns the rewritten relative path text on success, or `None` if the
/// source file doesn't exist (a warning is logged in that case).
fn relocate_relative_file(raw_path: &str, input_dir: &Path, output_dir: &Path) -> Option<String> {
    let remainder = raw_path.trim_start_matches("../").to_string();

    // LaTeX filenames sometimes escape underscores (e.g. "shap\_bar.pdf")
    // even though the file on disk has a literal underscore.
    let source = input_dir.join(raw_path.replace(r"\_", "_"));
    let delatexed_remainder = remainder.replace(r"\_", "_");

    if !source.is_file() {
        log::warn!("[collect] file not found, leaving path as-is: {raw_path}");
        return None;
    }

    let dest = output_dir.join(&delatexed_remainder);
    if let Some(parent) = dest.parent() {
        if let Err(err) = fs::create_dir_all(parent) {
            log::warn!("[collect] failed to create {}: {err}", parent.display());
            return None;
        }
    }
    if let Err(err) = fs::copy(&source, &dest) {
        log::warn!(
            "[collect] failed to copy {} -> {}: {err}",
            source.display(),
            dest.display()
        );
        return None;
    }

    Some(remainder)
}

/// Copy every `\includegraphics` target referenced in `tex_source` from
/// `input_dir` into `output_dir`, rewriting paths so they no longer climb
/// out of `output_dir`.
pub fn collect_media_files(tex_source: &[u8], input_dir: &Path, output_dir: &Path) -> Vec<u8> {
    let mut copied = 0u32;
    let mut warned = 0u32;

    let rewritten = rewrite_arguments(tex_source, CommandKind::Graphic, |raw_path| {
        let relocated = relocate_relative_file(raw_path, input_dir, output_dir);
        match relocated {
            Some(_) => copied += 1,
            None => warned += 1,
        }
        relocated
    });

    log::info!("[collect] Copied {copied} figure(s), {warned} warning(s).");
    rewritten
}

/// Copy any local `.sty` file referenced via `\usepackage{...}` that lives
/// alongside the main .tex file into `output_dir`. Package names don't
/// encode a path, so no text rewriting is needed.
pub fn copy_local_packages(tex_source: &[u8], input_dir: &Path, output_dir: &Path) -> Vec<u8> {
    let mut copied: Vec<String> = Vec::new();

    for command in find_commands(tex_source) {
        if command.known.kind != CommandKind::Package {
            continue;
        }
        for name in argument_text(&command, tex_source).split(',') {
            let name = name.trim();
            let source = input_dir.join(format!("{name}.sty"));
            if !source.is_file() {
                continue;
            }
            let Some(file_name) = source.file_name() else {
                continue;
            };
            if fs::copy(&source, output_dir.join(file_name)).is_ok() {
                copied.push(file_name.to_string_lossy().into_owned());
            }
        }
    }

    let joined = if copied.is_empty() {
        "-".to_string()
    } else {
        copied.join(", ")
    };
    log::info!(
        "[collect] Copied {} local package(s): {joined}.",
        copied.len()
    );

    tex_source.to_vec()
}

/// Copy any locally-resolvable `\bibliography{...}` entries (e.g.
/// `../sources.bib`) into the bundle and rewrite their path, leaving
/// distribution-provided entries (e.g. `IEEEabrv`) untouched. Also copies
/// the already-built `<input stem>.bbl`, renamed to match the output stem,
/// so the bibliography compiles without re-running bibtex.
pub fn copy_bibliography(tex_source: &[u8], input_path: &Path, output_path: &Path) -> Vec<u8> {
    let input_dir = input_path.parent().unwrap_or_else(|| Path::new("."));
    let output_dir = output_path.parent().unwrap_or_else(|| Path::new("."));

    let rewritten = rewrite_arguments(tex_source, CommandKind::Bibliography, |argument| {
        let rewritten_entries: Vec<String> = argument
            .split(',')
            .map(str::trim)
            .map(|entry| {
                let has_extension = entry.ends_with(".bib");
                let raw_path = if has_extension {
                    entry.to_string()
                } else {
                    format!("{entry}.bib")
                };

                match relocate_relative_file(&raw_path, input_dir, output_dir) {
                    Some(relocated) if has_extension => relocated,
                    Some(relocated) => relocated
                        .strip_suffix(".bib")
                        .unwrap_or(&relocated)
                        .to_string(),
                    None => entry.to_string(),
                }
            })
            .collect();

        Some(rewritten_entries.join(","))
    });

    let bbl_source = input_path.with_extension("bbl");
    let bbl_dest = output_path.with_extension("bbl");
    if bbl_source.is_file() {
        match fs::copy(&bbl_source, &bbl_dest) {
            Ok(_) => log::info!(
                "[collect] Copied bibliography: {} -> {}.",
                bbl_source.file_name().unwrap_or_default().to_string_lossy(),
                bbl_dest.file_name().unwrap_or_default().to_string_lossy()
            ),
            Err(err) => log::warn!(
                "[collect] failed to copy {} -> {}: {err}",
                bbl_source.display(),
                bbl_dest.display()
            ),
        }
    } else {
        log::warn!(
            "[collect] no compiled bibliography found at {}.",
            bbl_source.display()
        );
    }

    rewritten
}

/// Tests that create, read or copy files.
#[cfg(test)]
mod filesystem_tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn relocate_strips_leading_parent_dirs_and_copies_file() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let input_dir = root.join("input");
        let output_dir = root.join("output");
        fs::create_dir_all(&input_dir).unwrap();
        fs::create_dir_all(&output_dir).unwrap();
        // "../figures/x.pdf" is relative to input_dir, so it resolves to a
        // sibling of input_dir - matching the real fixture layout where
        // figures/ sits alongside pre_print/, not inside it.
        fs::create_dir_all(root.join("figures")).unwrap();
        fs::write(root.join("figures/x.pdf"), b"pdf-bytes").unwrap();

        let relocated = relocate_relative_file("../figures/x.pdf", &input_dir, &output_dir);

        assert_eq!(relocated.as_deref(), Some("figures/x.pdf"));
        assert!(output_dir.join("figures/x.pdf").is_file());
    }

    #[test]
    fn relocate_unescapes_underscore_for_filesystem_lookup_only() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let input_dir = root.join("input");
        let output_dir = root.join("output");
        fs::create_dir_all(&input_dir).unwrap();
        fs::create_dir_all(&output_dir).unwrap();
        fs::write(input_dir.join("shap_bar.pdf"), b"pdf-bytes").unwrap();

        let relocated = relocate_relative_file(r"shap\_bar.pdf", &input_dir, &output_dir);

        // The returned path text keeps the LaTeX escape.
        assert_eq!(relocated.as_deref(), Some(r"shap\_bar.pdf"));
        assert!(output_dir.join("shap_bar.pdf").is_file());
    }

    #[test]
    fn relocate_returns_none_when_source_missing() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let input_dir = root.join("input");
        let output_dir = root.join("output");
        fs::create_dir_all(&input_dir).unwrap();
        fs::create_dir_all(&output_dir).unwrap();

        let relocated = relocate_relative_file("does_not_exist.pdf", &input_dir, &output_dir);

        assert!(relocated.is_none());
    }

    #[test]
    fn collect_media_files_rewrites_paths_and_copies() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let input_dir = root.join("input");
        let output_dir = root.join("output");
        fs::create_dir_all(&input_dir).unwrap();
        fs::create_dir_all(&output_dir).unwrap();
        // See note in relocate_strips_leading_parent_dirs_and_copies_file.
        fs::create_dir_all(root.join("figures")).unwrap();
        fs::write(root.join("figures/plot.png"), b"png-bytes").unwrap();

        let source = br"before \includegraphics[width=\linewidth]{../figures/plot.png} after";
        let rewritten = collect_media_files(source, &input_dir, &output_dir);

        assert_eq!(
            rewritten,
            br"before \includegraphics[width=\linewidth]{figures/plot.png} after"
        );
        assert!(output_dir.join("figures/plot.png").is_file());
    }

    #[test]
    fn copy_local_packages_copies_matching_sty_files() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let input_dir = root.join("input");
        let output_dir = root.join("output");
        fs::create_dir_all(&input_dir).unwrap();
        fs::create_dir_all(&output_dir).unwrap();
        fs::write(input_dir.join("arxiv.sty"), b"sty-bytes").unwrap();

        let source = br"\usepackage{arxiv}";
        let unchanged = copy_local_packages(source, &input_dir, &output_dir);

        assert_eq!(unchanged, source);
        assert!(output_dir.join("arxiv.sty").is_file());
    }

    #[test]
    fn copy_bibliography_rewrites_bib_path_and_copies_bbl() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let input_dir = root.join("input");
        let output_dir = root.join("output");
        fs::create_dir_all(&input_dir).unwrap();
        fs::create_dir_all(&output_dir).unwrap();
        // "../sources.bib" is relative to input_dir, so it resolves to a
        // sibling of input_dir - matching the real fixture layout.
        fs::write(root.join("sources.bib"), b"@article{}").unwrap();
        fs::write(input_dir.join("main.bbl"), b"\\bibitem{}").unwrap();

        let input_path = input_dir.join("main.tex");
        let output_path = output_dir.join("collected.tex");

        let source = br"\bibliography{../sources}";
        let rewritten = copy_bibliography(source, &input_path, &output_path);

        assert_eq!(rewritten, br"\bibliography{sources}");
        assert!(output_dir.join("sources.bib").is_file());
        assert!(output_dir.join("collected.bbl").is_file());
    }
}

/// Tests of the text handling alone. The directories don't exist, so nothing
/// is found or copied.
#[cfg(test)]
mod text_tests {
    use super::*;

    fn unchanged_by_all_collectors(source: &str) {
        let source = source.as_bytes();
        let input = Path::new("does-not-exist/main.tex");
        let output = Path::new("does-not-exist-either/collected.tex");
        let input_dir = input.parent().unwrap();
        let output_dir = output.parent().unwrap();

        assert_eq!(collect_media_files(source, input_dir, output_dir), source);
        assert_eq!(copy_local_packages(source, input_dir, output_dir), source);
        assert_eq!(copy_bibliography(source, input, output), source);
        assert!(!output_dir.exists());
    }

    #[test]
    fn missing_files_leave_commands_as_is() {
        unchanged_by_all_collectors(r"\includegraphics[width=\linewidth]{../figures/a.png}");
        unchanged_by_all_collectors(r"\usepackage[utf8]{inputenc}");
        unchanged_by_all_collectors(r"\bibliography{IEEEabrv,../sources.bib}");
    }

    #[test]
    fn commands_in_comments_are_ignored() {
        // Cargo.toml exists, so it would be copied if the comment were read.
        let source = b"% \\includegraphics{Cargo.toml}";
        let output_dir = Path::new("does-not-exist-either");
        assert_eq!(
            collect_media_files(source, Path::new("."), output_dir),
            source
        );
        assert!(!output_dir.exists());
    }

    #[test]
    fn unrelated_text_is_left_alone() {
        unchanged_by_all_collectors("");
        unchanged_by_all_collectors("Plain text, 100\\% ünïcode \\\\ and \\emph{markup}.\n");
        unchanged_by_all_collectors(r"\includegraphicsx{a.png} \bibliographystyle{IEEEtran}");
    }
}
