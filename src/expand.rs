//! Replaces `\input` and `\include` with the content of the files they name.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::commands::CommandKind;
use crate::resolve::{file_name, find_file};
use crate::scanner::{find_commands, find_comments, find_control, Command};

/// LaTeX source assembled from one or more files.
#[derive(Debug, PartialEq, Eq)]
pub struct Article {
    pub text: Vec<u8>,
    /// Position in `text` from which it comes from a file in the given
    /// directory, in ascending order.
    origins: Vec<(usize, PathBuf)>,
}

impl Article {
    /// Text from a single file in `source_dir`.
    pub fn new(text: &[u8], source_dir: &Path) -> Self {
        Self {
            text: text.to_vec(),
            origins: vec![(0, source_dir.to_path_buf())],
        }
    }

    /// Directory of the file that the text at `pos` comes from.
    pub fn source_dir(&self, pos: usize) -> &Path {
        let following = self.origins.partition_point(|(start, _)| *start <= pos);
        &self.origins[following.saturating_sub(1)].1
    }

    fn append(&mut self, other: Article) {
        append(&mut self.text, &other.text);
        let offset = self.text.len() - other.text.len();
        let origins = other.origins.into_iter();
        self.origins
            .extend(origins.map(|(start, dir)| (start + offset, dir)));
    }

    /// Prepare the text to be followed by `rest`, see [`join`].
    fn followed_by(mut self, rest: &[u8]) -> Self {
        self.text = join(self.text, rest);
        // Keep the origins in order if the end of the text was removed.
        let length = self.text.len();
        self.origins.retain(|(start, _)| *start <= length);
        self
    }
}

/// Read `input_path` and replace every `\input` and `\include` in it with the
/// content of the referenced file, recursively.
///
/// Paths are resolved from the directory of `input_path`, then from the
/// directory of the file containing the command. Files that aren't found are
/// left as commands.
pub fn expand_file(input_path: &Path, keep_comments: bool) -> Result<Article> {
    let root_dir = input_path
        .parent()
        .with_context(|| format!("{} has no parent directory", input_path.display()))?;
    let mut expander = Expander {
        root_dir,
        keep_comments,
        include_only: None,
        open_files: Vec::new(),
    };
    expander.expand(input_path)
}

struct Expander<'a> {
    root_dir: &'a Path,
    keep_comments: bool,
    /// Files listed in `\includeonly`, if the article uses it.
    include_only: Option<Vec<Vec<u8>>>,
    /// The chain of files being expanded, used to detect cycles.
    open_files: Vec<PathBuf>,
}

impl Expander<'_> {
    fn expand(&mut self, path: &Path) -> Result<Article> {
        let identity = fs::canonicalize(path)
            .with_context(|| format!("failed to resolve {}", path.display()))?;
        if self.open_files.contains(&identity) {
            let chain: Vec<String> = self
                .open_files
                .iter()
                .chain([&identity])
                .map(|file| file.display().to_string())
                .collect();
            bail!("file includes itself: {}", chain.join(" -> "));
        }

        let bytes = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
        let source = prepare(&bytes, self.keep_comments);

        self.open_files.push(identity);
        let source_dir = path.parent().unwrap_or(self.root_dir);
        let expanded = self.expand_source(&source, source_dir);
        self.open_files.pop();
        expanded
    }

    fn expand_source(&mut self, source: &[u8], source_dir: &Path) -> Result<Article> {
        let mut output = Article::new(b"", source_dir);
        let mut copied_until = 0;
        for command in find_commands(source) {
            let rest = &source[command.range.end..];
            let Some(replacement) = self.replacement(&command, source, source_dir, rest)? else {
                continue;
            };
            let before = &source[copied_until..command.range.start];
            output.append(Article::new(before, source_dir));
            output.append(replacement);
            copied_until = command.range.end;
        }
        output.append(Article::new(&source[copied_until..], source_dir));
        Ok(output)
    }

    /// The text replacing `command`, or `None` to leave it as it is.
    fn replacement(
        &mut self,
        command: &Command,
        source: &[u8],
        source_dir: &Path,
        rest: &[u8],
    ) -> Result<Option<Article>> {
        let argument = command.argument_text(source);
        let new_page = |text| Article::new(text, source_dir);
        match command.known.kind {
            CommandKind::IncludeOnly => {
                let names = argument.split(|byte| *byte == b',');
                self.include_only = Some(names.map(|name| name.trim_ascii().to_vec()).collect());
                Ok(None)
            }
            CommandKind::Input => {
                let Some(path) = self.find(&argument, source_dir) else {
                    return Ok(None);
                };
                Ok(Some(self.expand(&path)?.followed_by(rest)))
            }
            CommandKind::Include => {
                let excluded = self
                    .include_only
                    .as_ref()
                    .is_some_and(|names| !names.contains(&argument));
                if excluded {
                    // LaTeX still starts a new page for a file it skips.
                    return Ok(Some(new_page(b"\\clearpage").followed_by(rest)));
                }
                let Some(path) = self.find(&argument, source_dir) else {
                    return Ok(None);
                };
                let mut content = new_page(b"\\clearpage\n");
                content.append(self.expand(&path)?.followed_by(b"\n"));
                content.append(new_page(b"\n\\clearpage"));
                Ok(Some(content.followed_by(rest)))
            }
            _ => Ok(None),
        }
    }

    fn find(&self, argument: &[u8], source_dir: &Path) -> Option<PathBuf> {
        let written = String::from_utf8_lossy(argument);
        let name = file_name(&written);
        let with_extension = format!("{name}.tex");
        let candidates = if name.ends_with(".tex") {
            [name, with_extension]
        } else {
            [with_extension, name]
        };
        let found = find_file(self.root_dir, source_dir, &candidates).map(|(path, _)| path);
        if found.is_none() {
            log::warn!("[expand] file not found, leaving command as-is: {written}");
        }
        found
    }
}

/// Remove everything from a file's content that must not be inlined.
fn prepare(bytes: &[u8], keep_comments: bool) -> Vec<u8> {
    let mut source = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);

    // `\endinput` ends the file it is in. Inlined, it would end the article.
    if let Some(end_input) = find_control(source, b"endinput") {
        let line_start = line_start(source, end_input.start);
        let line_end = next_line(source, end_input.end);
        let alone = source[line_start..end_input.start].trim_ascii().is_empty()
            && source[end_input.end..line_end].trim_ascii().is_empty();
        if alone {
            source = &source[..line_start];
        } else {
            log::warn!("[expand] \\endinput shares a line with other text and was not applied");
        }
    }
    if keep_comments {
        return source.to_vec();
    }

    // LaTeX ignores what follows the end of the document, just like comments.
    let mut search_from = 0;
    while let Some(end) = find_control(&source[search_from..], b"end") {
        let end = search_from + end.end;
        if source[end..].starts_with(b"{document}") {
            source = &source[..end + b"{document}".len()];
            break;
        }
        search_from = end;
    }
    strip_comments(source)
}

/// Remove comments without changing the typeset result.
///
/// A line holding only a comment is removed. A comment after other text is
/// reduced to a bare `%`, which still hides the line break that follows it.
fn strip_comments(source: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(source.len());
    let mut copied_until = 0;
    for comment in find_comments(source) {
        let line_start = line_start(source, comment.start);
        if source[line_start..comment.start].trim_ascii().is_empty() {
            output.extend(&source[copied_until..line_start]);
            copied_until = next_line(source, comment.end);
        } else {
            output.extend(&source[copied_until..=comment.start]);
            copied_until = comment.end;
        }
    }
    output.extend(&source[copied_until..]);
    output
}

/// Prepare a file's content to be followed by `rest`, the text after the
/// command it replaces.
///
/// LaTeX reads the end of a file's last line as a space, unless a comment
/// hides it. That has to survive when the content ends in mid-line.
fn join(mut content: Vec<u8>, rest: &[u8]) -> Vec<u8> {
    if content.is_empty() {
        return content;
    }
    let space_follows = rest.first().is_none_or(u8::is_ascii_whitespace);
    let line_ends = rest[..next_line(rest, 0)].trim_ascii().is_empty();

    let last_comment = find_comments(&content)
        .pop()
        .filter(|comment| next_line(&content, comment.end) == content.len());
    if let Some(comment) = last_comment {
        content.truncate(comment.end);
        if !space_follows {
            content.push(b'\n');
        } else if comment.len() == 1 {
            content.truncate(comment.start);
        } else {
            // A kept comment would hide the space that follows, so put one
            // in front of it.
            content.insert(comment.start, b' ');
            if !line_ends {
                content.push(b'\n');
            }
        }
        return content;
    }

    let body_end = without_line_break(&content);
    let ends_with_blank_line = content[..body_end].ends_with(b"\n");
    if line_ends {
        content.truncate(body_end);
    } else if !ends_with_blank_line {
        content.truncate(body_end);
        if !space_follows {
            content.push(b' ');
        }
    }
    content
}

/// Append `text`, keeping a command name at the end of `output` separate from
/// a letter at the start of `text`: `\noindent` + `Some` is not `\noindentSome`.
fn append(output: &mut Vec<u8>, text: &[u8]) {
    if text.first().is_some_and(u8::is_ascii_alphabetic) && ends_with_command_name(output) {
        output.push(b' ');
    }
    output.extend(text);
}

fn ends_with_command_name(text: &[u8]) -> bool {
    let is_not = |wanted: fn(&u8) -> bool| move |byte: &u8| !wanted(byte);
    let name_start = text
        .iter()
        .rposition(is_not(u8::is_ascii_alphabetic))
        .map_or(0, |pos| pos + 1);
    let slashes_start = text[..name_start]
        .iter()
        .rposition(is_not(|byte| *byte == b'\\'))
        .map_or(0, |pos| pos + 1);
    // An even number of backslashes is a series of `\\`, not a command.
    name_start < text.len() && (name_start - slashes_start) % 2 == 1
}

/// Start of the line containing `pos`.
fn line_start(source: &[u8], pos: usize) -> usize {
    source[..pos]
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |line_break| line_break + 1)
}

/// Start of the line after the one containing `pos`.
fn next_line(source: &[u8], pos: usize) -> usize {
    source[pos..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(source.len(), |length| pos + length + 1)
}

/// Length of `content` without the line break at its end.
fn without_line_break(content: &[u8]) -> usize {
    content
        .strip_suffix(b"\r\n")
        .or_else(|| content.strip_suffix(b"\n"))
        .unwrap_or(content)
        .len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stripped(source: &str) -> String {
        String::from_utf8(prepare(source.as_bytes(), false)).unwrap()
    }

    fn joined(content: &str, rest: &str) -> String {
        let mut text = join(content.as_bytes().to_vec(), rest.as_bytes());
        text.extend(rest.as_bytes());
        String::from_utf8(text).unwrap()
    }

    #[test]
    fn comment_lines_are_removed() {
        assert_eq!(stripped("a\n  % note\nb\n"), "a\nb\n");
        assert_eq!(stripped("a\r\n% note\r\nb\r\n"), "a\r\nb\r\n");
        assert_eq!(stripped("a\n% note"), "a\n");
    }

    #[test]
    fn comments_after_text_become_a_bare_percent_sign() {
        assert_eq!(stripped("a% note\nb"), "a%\nb");
        assert_eq!(stripped("a % note\r\nb"), "a %\r\nb");
    }

    #[test]
    fn percent_signs_that_are_not_comments_are_kept() {
        for source in [
            r"100\% sure",
            r"\url{https://x.org/a%20b}",
            "\\begin{verbatim}\n% kept\n\\end{verbatim}",
            "\\begin{filecontents}{a.bib}\n% kept\n\\end{filecontents}",
        ] {
            assert_eq!(stripped(source), source);
        }
    }

    #[test]
    fn text_after_the_document_is_removed() {
        assert_eq!(
            stripped("\\end{abstract}\n\\end{document}\nprivate"),
            "\\end{abstract}\n\\end{document}"
        );
    }

    #[test]
    fn comments_can_be_kept() {
        let source = "a % note\n% line\n\\end{document}\nafter";
        assert_eq!(prepare(source.as_bytes(), true), source.as_bytes());
    }

    #[test]
    fn endinput_ends_only_its_own_file() {
        assert_eq!(stripped("a\n\\endinput\nignored"), "a\n");
        assert_eq!(stripped("a\n% \\endinput\nb"), "a\nb");
    }

    #[test]
    fn byte_order_mark_is_removed() {
        assert_eq!(stripped("\u{feff}a"), "a");
    }

    #[test]
    fn line_break_at_end_of_file_is_not_doubled() {
        // A doubled line break would start a new paragraph.
        assert_eq!(joined("a\n", "\nb"), "a\nb");
        assert_eq!(joined("a", "\nb"), "a\nb");
        assert_eq!(joined("a\n\n", "\nb"), "a\n\nb");
    }

    #[test]
    fn end_of_file_in_mid_line_is_a_space() {
        assert_eq!(joined("a\n", "b"), "a b");
        assert_eq!(joined("a\n", " b"), "a b");
        assert_eq!(joined("a\n\n", "b"), "a\n\nb");
    }

    #[test]
    fn comment_at_end_of_file_does_not_hide_the_following_text() {
        assert_eq!(joined("a%\n", "b"), "a%\nb");
        assert_eq!(joined("a%", " b"), "a b");
        assert_eq!(joined("a%", "\nb"), "a\nb");
        assert_eq!(joined("a% note", " b"), "a % note\n b");
        assert_eq!(joined("a% note\n", "\nb"), "a % note\nb");
    }

    #[test]
    fn command_names_do_not_merge_with_inserted_text() {
        for (before, text, expected) in [
            (r"\noindent", "Some", r"\noindent Some"),
            (r"\noindent", r"\bf", r"\noindent\bf"),
            (r"\\", "Some", r"\\Some"),
            (r"\\a", "Some", r"\\aSome"),
            ("word", "Some", "wordSome"),
        ] {
            let mut output = before.as_bytes().to_vec();
            append(&mut output, text.as_bytes());
            assert_eq!(String::from_utf8(output).unwrap(), expected);
        }
    }
}
