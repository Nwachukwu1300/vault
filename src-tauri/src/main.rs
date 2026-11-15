#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The app re-runs itself as a short-lived PDF parser (see extract.rs).
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if args.len() == 3 && args[1] == vault_lib::PDF_HELPER_ARG {
        std::process::exit(vault_lib::pdf_helper_main(std::path::Path::new(&args[2])));
    }
    vault_lib::run()
}
