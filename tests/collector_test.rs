//! End-to-end test running the full collector pipeline against the fixture
//! project at `tests/files/input/pre_print/main.tex`.

use std::path::PathBuf;

use texcollector::collector;

#[test]
#[ignore = "needs `latexpand` on PATH; run with `cargo test -- --ignored`"]
fn collects_fixture_project_into_self_contained_bundle() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let input_path = manifest_dir.join("tests/files/input/pre_print/main.tex");

    let temp = tempfile::tempdir().unwrap();
    let output_dir = temp.path();
    let output_path = output_dir.join("collected.tex");

    let input_dir = input_path.parent().unwrap();

    let expanded = collector::call_latexpand(&input_path).expect("latexpand should succeed");
    let expanded = collector::collect_media_files(&expanded, input_dir, output_dir);
    let expanded = collector::copy_local_packages(&expanded, input_dir, output_dir);
    let expanded = collector::copy_bibliography(&expanded, &input_path, &output_path);
    collector::save_to_file(&expanded, &output_path).expect("saving output should succeed");

    assert!(!expanded.contains(r"\includegraphics{../"));
    assert!(!expanded.contains(r"\bibliography{../"));

    assert!(output_dir.join("figures/picture.png").is_file());
    assert!(output_dir.join("arxiv.sty").is_file());
    assert!(output_dir.join("sources.bib").is_file());
    assert!(output_dir.join("collected.bbl").is_file());
}
