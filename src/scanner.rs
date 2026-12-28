//! Finds file-referencing commands in LaTeX source.
//!
//! Works on bytes: LaTeX markup is ASCII, so the source never needs decoding
//! and its encoding doesn't matter. This is not a TeX engine. Macros are not
//! expanded, so a path built from macros is returned as written.

use std::ops::Range;

use crate::commands::{lookup, CommandKind, KnownCommand};

/// Environments whose content is not LaTeX markup.
const VERBATIM_ENVIRONMENTS: &[&[u8]] = &[
    b"verbatim",
    b"verbatim*",
    b"Verbatim",
    b"lstlisting",
    b"minted",
    b"comment",
    b"filecontents",
    b"filecontents*",
];

/// Commands taking an argument in which `%` and `\` are ordinary characters.
const RAW_ARGUMENT_COMMANDS: &[&[u8]] = &[b"url", b"nolinkurl", b"path", b"href", b"lstinline"];

/// A file-referencing command found in the source.
#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    pub known: &'static KnownCommand,
    /// The whole command, from the backslash to the end of its argument.
    pub range: Range<usize>,
    /// The argument naming the file, without its braces.
    pub argument: Range<usize>,
}

impl Command {
    /// The argument with comments and surrounding whitespace removed.
    pub fn argument_text(&self, source: &[u8]) -> Vec<u8> {
        let argument = &source[self.argument.clone()];
        let mut text = Vec::with_capacity(argument.len());
        let mut pos = 0;
        while pos < argument.len() {
            match argument[pos] {
                b'\\' => {
                    let end = (pos + 2).min(argument.len());
                    text.extend_from_slice(&argument[pos..end]);
                    pos = end;
                }
                b'%' => pos = skip_blank(argument, pos),
                byte => {
                    text.push(byte);
                    pos += 1;
                }
            }
        }
        text.trim_ascii().to_vec()
    }
}

/// Find every known command, in order. Commands inside comments and verbatim
/// text are ignored.
pub fn find_commands(source: &[u8]) -> Vec<Command> {
    let mut commands = Vec::new();
    let mut pos = 0;
    while pos < source.len() {
        let (item, end) = item_at(source, pos);
        let command = match item {
            Item::Control(name) => {
                lookup(name).and_then(|known| parse_command(source, known, pos, end))
            }
            _ => None,
        };
        match command {
            Some(command) => {
                pos = command.range.end;
                commands.push(command);
            }
            None => pos = end,
        }
    }
    commands
}

/// Find every comment, without the line break that ends it.
pub fn find_comments(source: &[u8]) -> Vec<Range<usize>> {
    items(source)
        .filter(|(item, _)| matches!(item, Item::Comment))
        .map(|(_, range)| range)
        .collect()
}

/// Find the first use of the command `name`, given without the backslash.
pub fn find_control(source: &[u8], name: &[u8]) -> Option<Range<usize>> {
    items(source)
        .find(|(item, _)| matches!(item, Item::Control(found) if *found == name))
        .map(|(_, range)| range)
}

fn items(source: &[u8]) -> impl Iterator<Item = (Item<'_>, Range<usize>)> {
    let mut pos = 0;
    std::iter::from_fn(move || {
        if pos == source.len() {
            return None;
        }
        let start = pos;
        let (item, end) = item_at(source, start);
        pos = end;
        Some((item, start..end))
    })
}

/// The smallest piece of source the scanner tells apart.
enum Item<'a> {
    /// `%` up to, but not including, the line break.
    Comment,
    /// Text that must not be interpreted, such as `\verb|...|`.
    Verbatim,
    /// A command name, without its arguments.
    Control(&'a [u8]),
    Other,
}

/// Classify the item starting at `pos` and return it with its end.
fn item_at(source: &[u8], pos: usize) -> (Item<'_>, usize) {
    match source[pos] {
        b'%' => (Item::Comment, line_end(source, pos)),
        b'\\' => {
            let name_start = pos + 1;
            let name_end = source[name_start..]
                .iter()
                .position(|byte| !byte.is_ascii_alphabetic() && *byte != b'@')
                .map_or(source.len(), |length| name_start + length);
            if name_end == name_start {
                // An escaped character such as `\%` or `\\`.
                return (Item::Other, (pos + 2).min(source.len()));
            }
            let name = &source[name_start..name_end];
            match verbatim_end(source, name, name_end) {
                Some(end) => (Item::Verbatim, end),
                None => (Item::Control(name), name_end),
            }
        }
        _ => (Item::Other, pos + 1),
    }
}

/// If the command `name` ending at `pos` starts verbatim text, find its end.
fn verbatim_end(source: &[u8], name: &[u8], pos: usize) -> Option<usize> {
    if name == b"verb" {
        let start = pos + usize::from(source.get(pos) == Some(&b'*'));
        return delimited_end(source, start);
    }
    if name == b"begin" {
        let rest = source[pos..].strip_prefix(b"{")?;
        let environment = &rest[..rest.iter().position(|byte| *byte == b'}')?];
        if !VERBATIM_ENVIRONMENTS.contains(&environment) {
            return None;
        }
        let closing = [b"\\end{", environment, b"}"].concat();
        let start = source[pos..]
            .windows(closing.len())
            .position(|window| window == closing)?;
        return Some(pos + start + closing.len());
    }
    if RAW_ARGUMENT_COMMANDS.contains(&name) {
        let mut start = pos;
        if source.get(start) == Some(&b'[') {
            start = group_end(source, start)?;
        }
        if source.get(start) == Some(&b'{') {
            return raw_group_end(source, start);
        }
        if name == b"lstinline" {
            return delimited_end(source, start);
        }
    }
    None
}

/// End of text such as `|...|`, whose delimiter is the byte at `pos`.
fn delimited_end(source: &[u8], pos: usize) -> Option<usize> {
    let delimiter = source.get(pos)?;
    let text = source.get(pos + 1..line_end(source, pos))?;
    let length = text.iter().position(|byte| byte == delimiter)?;
    Some(pos + length + 2)
}

/// End of the `{...}` group at `pos`, in which `%` doesn't start a comment.
fn raw_group_end(source: &[u8], mut pos: usize) -> Option<usize> {
    let mut depth = 0;
    while pos < source.len() {
        match source[pos] {
            b'\\' => pos += 1,
            b'{' => depth += 1,
            b'}' if depth == 1 => return Some(pos + 1),
            b'}' => depth -= 1,
            _ => {}
        }
        pos += 1;
    }
    None
}

/// End of the `{...}` or `[...]` group at `pos`. Nested groups, comments and
/// escaped characters are skipped.
fn group_end(source: &[u8], mut pos: usize) -> Option<usize> {
    let closing = if source[pos] == b'[' { b']' } else { b'}' };
    pos += 1;
    while pos < source.len() {
        match source[pos] {
            byte if byte == closing => return Some(pos + 1),
            b'{' => pos = group_end(source, pos)?,
            b'}' => return None,
            b'%' => pos = line_end(source, pos),
            b'\\' => pos += 2,
            _ => pos += 1,
        }
    }
    None
}

/// Position of the line break ending the line that contains `pos`.
fn line_end(source: &[u8], pos: usize) -> usize {
    source[pos..]
        .iter()
        .position(|byte| matches!(byte, b'\n' | b'\r'))
        .map_or(source.len(), |length| pos + length)
}

/// Skip whitespace and comments.
fn skip_blank(source: &[u8], mut pos: usize) -> usize {
    while let Some(byte) = source.get(pos) {
        match byte {
            b'%' => pos = line_end(source, pos),
            byte if byte.is_ascii_whitespace() => pos += 1,
            _ => break,
        }
    }
    pos
}

/// Parse what follows a known command's name, which ends at `name_end`.
fn parse_command(
    source: &[u8],
    known: &'static KnownCommand,
    start: usize,
    name_end: usize,
) -> Option<Command> {
    let mut pos = name_end;
    if source.get(pos) == Some(&b'*') {
        pos += 1;
    }
    pos = skip_blank(source, pos);
    while source.get(pos) == Some(&b'[') {
        pos = skip_blank(source, group_end(source, pos)?);
    }
    for _ in 0..known.leading_arguments {
        if source.get(pos) != Some(&b'{') {
            return None;
        }
        pos = skip_blank(source, group_end(source, pos)?);
    }

    if source.get(pos) == Some(&b'{') {
        let end = group_end(source, pos)?;
        return Some(Command {
            known,
            range: start..end,
            argument: pos + 1..end - 1,
        });
    }
    if known.kind == CommandKind::Input {
        // Plain TeX form: `\input file`.
        let length = source[pos..]
            .iter()
            .position(|byte| byte.is_ascii_whitespace() || br"\{}%[]$&#".contains(byte))
            .unwrap_or(source.len() - pos);
        if length > 0 {
            return Some(Command {
                known,
                range: start..pos + length,
                argument: pos..pos + length,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Name and argument of every command found.
    fn found(source: &str) -> Vec<(&'static str, String)> {
        find_commands(source.as_bytes())
            .iter()
            .map(|command| {
                let argument = command.argument_text(source.as_bytes());
                (command.known.name, String::from_utf8(argument).unwrap())
            })
            .collect()
    }

    fn one(name: &'static str, argument: &str) -> Vec<(&'static str, String)> {
        vec![(name, argument.to_string())]
    }

    #[test]
    fn finds_every_known_command() {
        for known in crate::commands::KNOWN_COMMANDS {
            let leading = "{x}".repeat(known.leading_arguments);
            let source = format!(r"text \{}[a=b]{leading}{{dir/file}} text", known.name);
            assert_eq!(found(&source), one(known.name, "dir/file"));
        }
    }

    #[test]
    fn input_accepts_comments_and_whitespace_around_its_argument() {
        // All of these appear in the fixture project.
        for source in [
            "\\input{../a.tex}",
            "\\input{ ../a.tex }",
            "\\input{\n  ../a.tex\n}",
            "\\input % { siemano.txt }\n{ ../a.tex  }",
            "\\input{ %  siemano.txt }\r\n  ../a.tex }",
            "\\input ../a.tex\n",
            "\\input ../a.tex",
        ] {
            assert_eq!(found(source), one("input", "../a.tex"), "{source:?}");
        }
    }

    #[test]
    fn ignores_comments_but_not_escaped_percent_signs() {
        assert_eq!(found("% \\input{a}"), []);
        assert_eq!(found(r"100\% \input{a}"), one("input", "a"));
        assert_eq!(found(r"\\% \input{a}"), []);
    }

    #[test]
    fn ignores_escaped_backslashes_and_longer_names() {
        assert_eq!(found(r"\\input{a}"), []);
        assert_eq!(found(r"\inputenc{a} \input@path{b}"), []);
    }

    #[test]
    fn ignores_verbatim_text() {
        for source in [
            r"\verb|\input{a}|",
            r"\verb*+\input{a}+",
            r"\lstinline[language=TeX]!\input{a}!",
            "\\begin{verbatim}\n\\input{a}\n\\end{verbatim}",
            "\\begin{lstlisting}[language=TeX]\n\\input{a}\n\\end{lstlisting}",
        ] {
            assert_eq!(found(source), [], "{source:?}");
            let followed = format!("{source} \\input{{b}}");
            assert_eq!(found(&followed), one("input", "b"), "{followed:?}");
        }
    }

    #[test]
    fn percent_sign_in_url_is_not_a_comment() {
        assert_eq!(
            found(r"\url{https://x.org/a%20b} \input{c}"),
            one("input", "c")
        );
    }

    #[test]
    fn options_may_contain_brackets_and_comments() {
        let source = "\\includegraphics*[width={a[1]}, % ] {\n trim=0 0]{b.png}";
        assert_eq!(found(source), one("includegraphics", "b.png"));
    }

    #[test]
    fn finds_commands_inside_arguments_of_other_commands() {
        assert_eq!(found(r"\title{\input{a} text}"), one("input", "a"));
    }

    #[test]
    fn incomplete_commands_are_skipped() {
        for source in [
            r"\input",
            r"\input{a",
            r"\let\input\relax",
            r"{\input}",
            r"\includegraphics[a",
            r"\inputminted{python}",
            r"\verb",
            "\\verb\n",
            r"\begin{verbatim}",
            r"\url{",
            "\\",
        ] {
            assert_eq!(found(source), [], "{source:?}");
        }
    }

    #[test]
    fn ranges_cover_the_command_and_its_argument() {
        let source = br"ab\includegraphics[x]{c.png}de";
        let commands = find_commands(source);
        assert_eq!(
            &source[commands[0].range.clone()],
            br"\includegraphics[x]{c.png}"
        );
        assert_eq!(&source[commands[0].argument.clone()], b"c.png");
    }

    #[test]
    fn works_on_bytes_that_are_not_utf8() {
        let source = b"caf\xe9 \\input{a} \xff";
        assert_eq!(find_commands(source).len(), 1);
    }
}
