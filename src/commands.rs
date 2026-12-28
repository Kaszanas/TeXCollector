//! The LaTeX commands that reference other files.

/// What a command does with the file it references.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandKind {
    /// Reads the file in place (`\input`).
    Input,
    /// Reads the file in place, on its own pages (`\include`).
    Include,
    /// Limits which files `\include` reads.
    IncludeOnly,
    /// Shows a graphics file.
    Graphic,
    /// Lists the directories to search for graphics.
    GraphicsPath,
    /// Loads a comma-separated list of packages.
    Package,
    /// Loads a document class.
    Class,
    /// Reads a comma-separated list of bibliography databases.
    Bibliography,
    /// Selects a bibliography style.
    BibliographyStyle,
    /// Reads any other file, such as a code listing.
    OtherFile,
}

/// A command that references a file.
#[derive(Debug, PartialEq, Eq)]
pub struct KnownCommand {
    /// Name without the backslash.
    pub name: &'static str,
    pub kind: CommandKind,
    /// Extensions LaTeX tries when the file name is written without one.
    pub extensions: &'static [&'static str],
    /// Number of `{...}` arguments before the one naming the file.
    pub leading_arguments: usize,
}

const fn known(
    name: &'static str,
    kind: CommandKind,
    extensions: &'static [&'static str],
) -> KnownCommand {
    KnownCommand {
        name,
        kind,
        extensions,
        leading_arguments: 0,
    }
}

/// Every command the collector looks for. To support another one, add it here.
pub const KNOWN_COMMANDS: &[KnownCommand] = &[
    known("input", CommandKind::Input, &["tex"]),
    known("include", CommandKind::Include, &["tex"]),
    known("includeonly", CommandKind::IncludeOnly, &["tex"]),
    known(
        "includegraphics",
        CommandKind::Graphic,
        &["pdf", "png", "jpg", "jpeg", "eps", "ps"],
    ),
    known("graphicspath", CommandKind::GraphicsPath, &[]),
    known("usepackage", CommandKind::Package, &["sty"]),
    known("RequirePackage", CommandKind::Package, &["sty"]),
    known("documentclass", CommandKind::Class, &["cls"]),
    known("LoadClass", CommandKind::Class, &["cls"]),
    known("bibliography", CommandKind::Bibliography, &["bib"]),
    known("addbibresource", CommandKind::OtherFile, &[]),
    known(
        "bibliographystyle",
        CommandKind::BibliographyStyle,
        &["bst"],
    ),
    known("includepdf", CommandKind::OtherFile, &["pdf"]),
    known("includesvg", CommandKind::OtherFile, &["svg"]),
    known("lstinputlisting", CommandKind::OtherFile, &[]),
    known("verbatiminput", CommandKind::OtherFile, &[]),
    known("VerbatimInput", CommandKind::OtherFile, &[]),
    KnownCommand {
        name: "inputminted",
        kind: CommandKind::OtherFile,
        extensions: &[],
        leading_arguments: 1,
    },
];

/// Look up a command by its name, given without the backslash.
pub fn lookup(name: &[u8]) -> Option<&'static KnownCommand> {
    KNOWN_COMMANDS
        .iter()
        .find(|command| command.name.as_bytes() == name)
}
