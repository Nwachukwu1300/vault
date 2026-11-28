//! Runs the real app binary in PDF-helper mode, the way the indexer does.

#[path = "../src/test_pdf.rs"]
mod test_pdf;

use std::process::Command;

fn helper(path: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_vault"))
        .arg(vault_lib::PDF_HELPER_ARG)
        .arg(path)
        .output()
        .unwrap()
}

#[test]
fn helper_prints_pages_as_json() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("two.pdf");
    test_pdf::write_test_pdf(&p, &["Quarterly revenue grew", ""]);
    let out = helper(&p);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let pages: Vec<String> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(pages.len(), 2);
    assert!(pages[0].contains("Quarterly revenue grew"));
    assert!(pages[1].trim().is_empty());
}

#[test]
fn helper_fails_cleanly_on_garbage() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("broken.pdf");
    std::fs::write(&p, b"%PDF-1.4\nnot really a pdf \x00\xff").unwrap();
    let out = helper(&p);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
}
