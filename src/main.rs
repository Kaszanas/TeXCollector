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

    // Run the collector functions in sequence, passing the output of one as the input to the next:
    let expanded = expand_file(&resolved.input_path, args.keep_comments)?;
    let expanded =
        collector::collect_media_files(&expanded, &resolved.input_dir, &resolved.output_dir);
    let expanded =
        collector::copy_local_packages(&expanded, &resolved.input_dir, &resolved.output_dir);
    let expanded =
        collector::copy_bibliography(&expanded, &resolved.input_path, &resolved.output_file_path);

    // Finally, save the expanded LaTeX file to the output path:
    collector::save_to_file(&expanded, &resolved.output_file_path)?;

    // Return success:
    Ok(())
}
