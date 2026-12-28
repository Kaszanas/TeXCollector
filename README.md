# TeXCollector

Provides a binary utility for collecting a pre-validated LaTeX article source. This tool can be useful for anyone that needs to prepare multiple documents based on the same content nested within various publisher templates.

TeXCollector turns an article spread over many files into one directory that is ready for submission. It merges the `.tex` files into one, copies the other files the article needs, and rewrites their paths. It is a single program and needs no LaTeX installation.

## Installation

With [Rust](https://rustup.rs) installed, run this in a copy of the repository:

```bash
cargo install --path .
```

## Usage

```bash
texcollector --input-file paper/pre_print/main.tex --output-path submission
```

| Option | Meaning |
|---|---|
| `-i`, `--input-file` | Main `.tex` file of the article |
| `-o`, `--output-path` | Directory for the result, created if needed. Existing files with the same names are overwritten, so use an empty one. |
| `-f`, `--output-file-name` | Name of the resulting `.tex` file, `collected.tex` by default |
| `--keep-comments` | Keep LaTeX comments, which are removed by default |

Compile the article before collecting it. The compiled bibliography (`main.bbl`) is then included, so publishers don't need to run BibTeX.

## Supported commands

| Commands | What happens |
|---|---|
| `\input`, `\include` | Replaced with the content of the file |
| `\includegraphics`, `\includesvg`, `\includepdf` | File copied, path rewritten. `\graphicspath` applies to `\includegraphics`. |
| `\documentclass`, `\LoadClass`, `\usepackage`, `\RequirePackage` | Copied if the file belongs to the article, along with the files it loads |
| `\bibliography`, `\addbibresource`, `\bibliographystyle` | Copied if the file belongs to the article |
| `\lstinputlisting`, `\inputminted`, `\verbatiminput`, `\VerbatimInput` | File copied, path rewritten |

Paths are looked up from the directory of the main file, as LaTeX does, and then from the directory of the file containing the command. If a file isn't found, the command is left as it is. For inputs, graphics and listings, a warning is logged too.

## Limitations

- Macros are not expanded, so a path such as `\figures/plot.png` is not found.
- `\import` and `\subfile` are not supported.
- Files must use an ASCII-compatible encoding, such as UTF-8 or Latin-1.
- Text inside a `comment` environment is kept. Remove private notes from it yourself.

## Development

```bash
cargo test
```

The commands TeXCollector looks for are listed in `src/commands.rs`.
