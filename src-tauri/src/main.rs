#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The app re-runs itself as a short-lived PDF parser or OCR reader (see extract.rs).
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if args.len() == 3 && args[1] == vault_lib::PDF_HELPER_ARG {
        std::process::exit(vault_lib::pdf_helper_main(std::path::Path::new(&args[2])));
    }
    if (3..=4).contains(&args.len()) && args[1] == vault_lib::OCR_HELPER_ARG {
        let pages = args.get(3).map(|p| p.to_string_lossy().into_owned());
        std::process::exit(vault_lib::ocr_helper_main(std::path::Path::new(&args[2]), pages.as_deref()));
    }
    vault_lib::run()
}
