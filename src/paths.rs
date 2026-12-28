//! Validation and resolution of the input and output paths.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use log::info;

/// Input/output paths validated and resolved before any collector step runs.
#[derive(Debug)]
pub struct ResolvedPaths {
    /// Canonicalized `main.tex` path.
    pub input_path: PathBuf,
    /// Parent directory of `input_path`.
    pub input_dir: PathBuf,
    /// Canonicalized output directory, created if missing.
    pub output_dir: PathBuf,
    /// `output_dir` joined with the output file name — the final `.tex` destination.
    pub output_file_path: PathBuf,
}

/// Validate and resolve the input/output paths before any collector step runs.
///
/// `input_path` is canonicalized so its parent directory is always real and
/// non-empty — a bare relative filename like `main.tex` otherwise yields an
/// empty `Path::parent()`. `output_dir_arg` is a directory that may not exist
/// yet, so it's created before being canonicalized.
///
/// The output directory must differ from the input directory, so that
/// collecting never overwrites the article's own sources.
pub fn resolve_paths(
    input_path: &Path,
    output_dir_arg: &Path,
    output_file_name: &str,
) -> Result<ResolvedPaths> {
    if !input_path.is_file() {
        bail!("main file not found: {}", input_path.display());
    }
    // `file_name` drops directories, trailing slashes and `..`, so the name
    // only survives unchanged when it is a plain file name.
    if Path::new(output_file_name).file_name() != Some(OsStr::new(output_file_name)) {
        bail!("output file name must not contain a directory: {output_file_name:?}");
    }

    let input_path = fs::canonicalize(input_path)
        .with_context(|| format!("failed to resolve {}", input_path.display()))?;

    info!("Resolved input path to: {}", input_path.display());

    let input_dir = input_path
        .parent()
        .with_context(|| format!("{} has no parent directory", input_path.display()))?
        .to_path_buf();

    info!("Resolved input directory to: {}", input_dir.display());

    fs::create_dir_all(output_dir_arg).with_context(|| {
        format!(
            "failed to create output directory {}",
            output_dir_arg.display()
        )
    })?;

    let output_dir = fs::canonicalize(output_dir_arg)
        .with_context(|| format!("failed to resolve {}", output_dir_arg.display()))?;

    info!("Resolved output directory to: {}", output_dir.display());

    if output_dir == input_dir {
        bail!(
            "output directory must differ from the input directory: {}",
            output_dir_arg.display()
        );
    }

    let output_file_path = output_dir.join(output_file_name);

    info!(
        "Resolved output file path to: {}",
        output_file_path.display()
    );

    Ok(ResolvedPaths {
        input_path,
        input_dir,
        output_dir,
        output_file_path,
    })
}
