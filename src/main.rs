use anyhow::Result;
use clap::Parser;
use simple_logger::SimpleLogger;
use texcollector::cli;
use texcollector::collector;
use texcollector::expand::expand_file;
use texcollector::paths::resolve_paths;

fn main() -> Result<()> {
    SimpleLogger::new().init().unwrap();

    let args = cli::CLIArguments::parse();

    log::info!("Initialized the program!");

    let resolved = resolve_paths(&args.input_file, &args.output_path, &args.output_file_name)?;

    // Inline what can be inlined, then copy the other files the article needs:
    let article = expand_file(&resolved.input_path, args.keep_comments)?;
    let collected =
        collector::collect_files(&article, &resolved.input_dir, &resolved.output_file_path);
    collector::copy_compiled_bibliography(&resolved.input_path, &resolved.output_file_path);

    // Finally, save the expanded LaTeX file to the output path:
    collector::save_to_file(&collected, &resolved.output_file_path)?;

    // Return success:
    Ok(())
}
