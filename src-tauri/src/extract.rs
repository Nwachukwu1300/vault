//! Turns a file into position-tagged text: pages for PDFs, timestamps for
//! audio and video, a single untagged segment for other documents.

use crate::indexer::Priority;
use crate::transcription::transcribe;
use crate::files::{HTML_EXTENSIONS, TEXT_EXTENSIONS};
use quick_xml::escape::{resolve_html5_entity, resolve_predefined_entity};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// shortcut: pdf-extract reads the whole file into memory, so huge PDFs are
/// skipped; switch to pdfium-render (streams pages) if they matter.
const MAX_PDF_BYTES: u64 = 200 * 1024 * 1024;
/// A PDF that takes longer than this is treated as hostile or broken.
const PDF_TIMEOUT: Duration = Duration::from_secs(60);
/// Argument that makes the app binary act as the one-shot PDF helper.
pub const PDF_HELPER_ARG: &str = "--extract-pdf";
/// shortcut: scanned pages past this many are left unread, so one huge scan
/// can't hold the queue for long; raise it or OCR in batches if users ask.
const MAX_OCR_PAGES: usize = 300;
const MAX_TEXT_BYTES: u64 = 10 * 1024 * 1024;
/// HTML elements whose contents aren't visible text.
const HTML_HIDDEN: [&str; 5] = ["script", "style", "noscript", "template", "svg"];
/// HTML elements that start a new line of text, so the chunker sees paragraphs.
const HTML_BLOCKS: [&str; 17] = [
    "p", "div", "br", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "section", "article", "header", "footer",
    "blockquote", "pre",
];

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Segment {
    pub text: String,
    pub page: Option<u32>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
}

#[derive(Debug, Default)]
pub struct Extracted {
    pub segments: Vec<Segment>,
}

pub async fn extract(path: &Path, kind: Priority) -> Result<Extracted, String> {
    match kind {
        Priority::Image => {
            // The image still indexes by how it looks.
            let text = ocr_image(path).await.unwrap_or_else(|e| {
                eprintln!("OCR skipped for {}: {e}", path.display());
                String::new()
            });
            Ok(untagged(text))
        }
        Priority::Audio | Priority::Video => {
            let segments = transcribe(path)
                .await?
                .into_iter()
                .map(|s| Segment {
                    text: s.text,
                    page: None,
                    start_ms: Some(s.start_ms),
                    end_ms: Some(s.end_ms),
                })
                .collect();
            Ok(Extracted { segments })
        }
        Priority::Document if extension(path) == "pdf" => pdf_pages(path).await,
        Priority::Document => {
            let p: PathBuf = path.to_path_buf();
            tokio::task::spawn_blocking(move || extract_document(&p))
                .await
                .map_err(|_| "Unreadable document (parser crashed)".to_string())?
        }
    }
}

fn extract_document(path: &Path) -> Result<Extracted, String> {
    Ok(untagged(document_text(path)?))
}

/// One segment with no position, or none if the text is blank.
fn untagged(text: String) -> Extracted {
    let segments = if text.trim().is_empty() { Vec::new() } else { vec![Segment { text, ..Default::default() }] };
    Extracted { segments }
}

async fn pdf_pages(path: &Path) -> Result<Extracted, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("Failed to read file: {e}"))?.len();
    if size > MAX_PDF_BYTES {
        return Err(format!("PDF too large to index ({} MB)", size / 1_000_000));
    }
    // Unit tests run inside the test harness binary, which can't act as the
    // helper; the helper itself is covered by tests/pdf_helper.rs.
    let pages = if cfg!(test) {
        let p = path.to_path_buf();
        tokio::task::spawn_blocking(move || pdf_extract::extract_text_by_pages(&p).map_err(|e| e.to_string()))
            .await
            .map_err(|_| "Unreadable PDF (parser crashed)".to_string())?
            .map_err(|e| format!("Unreadable PDF: {e}"))?
    } else {
        run_helper(&[PDF_HELPER_ARG.as_ref(), path.as_os_str()], PDF_TIMEOUT).await.map_err(|e| format!("Unreadable PDF: {e}"))?
    };
    let mut pages = pages;
    // Pages with no text layer are scans: read them with OCR.
    let blank: Vec<u32> = (1..=pages.len() as u32).filter(|&n| pages[n as usize - 1].trim().is_empty()).take(MAX_OCR_PAGES).collect();
    if !blank.is_empty() {
        match ocr_pages(path, &blank).await {
            Ok(texts) => blank.iter().zip(texts).for_each(|(&n, t)| pages[n as usize - 1] = t),
            // Keep the pages that do have text; the file still indexes.
            Err(e) => eprintln!("OCR failed for {}: {e}", path.display()),
        }
    }
    let segments = pages
        .into_iter()
        .enumerate()
        .filter(|(_, text)| !text.trim().is_empty())
        .map(|(i, text)| Segment { text, page: Some(i as u32 + 1), ..Default::default() })
        .collect();
    Ok(Extracted { segments })
}

/// OCR the given pages. Rendering a hostile PDF is as risky as parsing one,
/// so this also runs in the helper process.
/// Images come from anywhere too, and ImageIO decoding a crafted file is as
/// risky as parsing a PDF, so it runs in the same one-shot helper.
async fn ocr_image(path: &Path) -> Result<String, String> {
    if cfg!(test) {
        let p = path.to_path_buf();
        return tokio::task::spawn_blocking(move || crate::ocr::image_text(&p))
            .await
            .map_err(|_| "OCR crashed".to_string())?;
    }
    let texts = run_helper(&[crate::ocr::OCR_HELPER_ARG.as_ref(), path.as_os_str()], Duration::from_secs(30)).await?;
    texts.into_iter().next().ok_or_else(|| "OCR helper returned nothing".into())
}

async fn ocr_pages(path: &Path, pages: &[u32]) -> Result<Vec<String>, String> {
    if cfg!(test) {
        let (p, pages) = (path.to_path_buf(), pages.to_vec());
        return tokio::task::spawn_blocking(move || crate::ocr::pdf_pages_text(&p, &pages))
            .await
            .map_err(|_| "OCR crashed".to_string())?;
    }
    let list = pages.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    let timeout = Duration::from_secs(30 + 5 * pages.len() as u64);
    let texts = run_helper(&[crate::ocr::OCR_HELPER_ARG.as_ref(), path.as_os_str(), list.as_ref()], timeout).await?;
    if texts.len() != pages.len() {
        return Err("OCR helper returned the wrong number of pages".into());
    }
    Ok(texts)
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .unwrap_or_default()
}

/// PDFs come from anywhere (downloads, email), and pdf-extract can loop,
/// overflow its stack or balloon on a crafted file. Parsing in a child
/// process means a bad PDF fails that one file: a crash or hang kills the
/// child, never the app.
/// shortcut: no memory cap (macOS ignores RLIMIT_AS); a memory bomb is only
/// stopped by the timeout or the OS. Add a byte budget if that shows up.
async fn run_helper(args: &[&std::ffi::OsStr], timeout: Duration) -> Result<Vec<String>, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Can't find app binary: {e}"))?;
    let child = tokio::process::Command::new(exe)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // Dropping the child on timeout kills it.
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Failed to start PDF reader: {e}"))?;
    let out = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| "PDF took too long to read".to_string())?
        .map_err(|e| format!("PDF reader failed: {e}"))?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        return Err(msg.lines().last().unwrap_or("parser crashed").to_string());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("Bad PDF reader output: {e}"))
}

/// Body of the helper process: print the PDF's pages as a JSON array of
/// strings and return the exit code.
pub fn pdf_helper_main(path: &Path) -> i32 {
    match pdf_extract::extract_text_by_pages(path) {
        Ok(pages) => match serde_json::to_writer(std::io::stdout().lock(), &pages) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// Whole-document text for plain text, html and docx.
fn document_text(path: &Path) -> Result<String, String> {
    match extension(path).as_str() {
        e if TEXT_EXTENSIONS.contains(&e) => read_text(path),
        e if HTML_EXTENSIONS.contains(&e) => html_text(&read_text(path)?),
        "docx" => docx_text(path),
        other => Err(format!("Unsupported document type: {other}")),
    }
}

/// A plain-text file as a string: UTF-16 if it has a byte-order mark, else lossy UTF-8.
fn read_text(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("Failed to read file: {e}"))?.len();
    // shortcut: a 10 MB file is thousands of chunks (minutes of embedding), so bigger
    // ones are skipped; index just the first part instead if users ask for them.
    if size > MAX_TEXT_BYTES {
        return Err(format!("Text file too large to index ({} MB)", size / 1_000_000));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Failed to read file: {e}"))?;
    // Old Windows Notepad saves .txt as UTF-16; its NUL bytes would fail the check below.
    let utf16 = |bytes: &[u8], from: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| from([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes.as_slice() {
        [0xFF, 0xFE, rest @ ..] => Ok(utf16(rest, u16::from_le_bytes)),
        [0xFE, 0xFF, rest @ ..] => Ok(utf16(rest, u16::from_be_bytes)),
        // A binary file with a text-like name.
        b if b[..b.len().min(8192)].contains(&0) => Err("Not a text file".into()),
        b => Ok(String::from_utf8_lossy(b).into_owned()),
    }
}

/// Visible text of an HTML page, a paragraph per line. Real HTML is rarely
/// valid XML, so the reader is lenient and a parse error keeps the text so far.
fn html_text(html: &str) -> Result<String, String> {
    let mut reader = Reader::from_str(html);
    let config = reader.config_mut();
    config.check_end_names = false;
    config.allow_unmatched_ends = true;
    config.allow_dangling_amp = true;
    let is_block = |name: &str| HTML_BLOCKS.contains(&name.to_ascii_lowercase().as_str());
    let mut text = String::new();
    loop {
        let event = match reader.read_event() {
            Ok(e) => e,
            Err(e) if text.trim().is_empty() => return Err(format!("Bad HTML: {e}")),
            Err(_) => break,
        };
        match event {
            Event::Start(e) if HTML_HIDDEN.contains(&e.name().as_ref().to_ascii_lowercase().as_str()) => {
                // A failure here means the hidden block runs to the end of the file.
                if reader.read_to_end(e.name()).is_err() {
                    break;
                }
            }
            Event::Start(e) | Event::Empty(e) if is_block(e.name().as_ref()) => text.push('\n'),
            Event::End(e) if is_block(e.name().as_ref()) => text.push('\n'),
            Event::Text(t) => text.push_str(&t.xml10_content()),
            Event::CData(t) => text.push_str(&t),
            Event::GeneralRef(r) => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    text.push(c);
                } else if let Some(s) = resolve_html5_entity(&r) {
                    text.push_str(s);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(text.trim().to_string())
}

/// DOCX is a zip; the body text lives in `<w:t>` runs of `word/document.xml`.
fn docx_text(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("Failed to open DOCX: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("Not a valid DOCX: {e}"))?;
    let mut xml = String::new();
    archive
        .by_name("word/document.xml")
        .map_err(|e| format!("DOCX has no document.xml: {e}"))?
        .read_to_string(&mut xml)
        .map_err(|e| format!("Failed to read document.xml: {e}"))?;
    docx_xml_text(&xml)
}

fn docx_xml_text(xml: &str) -> Result<String, String> {
    let mut reader = Reader::from_str(xml);
    let mut text = String::new();
    let mut in_text = false;
    loop {
        match reader.read_event().map_err(|e| format!("Bad DOCX XML: {e}"))? {
            Event::Start(e) if e.name().as_ref() == "w:t" => in_text = true,
            Event::End(e) => match e.name().as_ref() {
                "w:t" => in_text = false,
                "w:p" => text.push('\n'),
                _ => {}
            },
            Event::Empty(e) => match e.name().as_ref() {
                "w:tab" => text.push('\t'),
                "w:br" | "w:cr" => text.push('\n'),
                _ => {}
            },
            Event::Text(t) if in_text => text.push_str(&t.xml10_content()),
            Event::GeneralRef(r) if in_text => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    text.push(c);
                } else if let Some(s) = resolve_predefined_entity(&r) {
                    text.push_str(s);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(text.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_pdf::write_test_pdf;

    fn words(e: &Extracted) -> Vec<(Option<u32>, String)> {
        e.segments
            .iter()
            .map(|s| (s.page, s.text.split_whitespace().collect::<Vec<_>>().join(" ")))
            .collect()
    }

    #[tokio::test]
    async fn pdf_pages_keep_numbers() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("report.pdf");
        write_test_pdf(&p, &["Quarterly revenue grew", "Hiring plan for Lagos office"]);
        let e = extract(&p, Priority::Document).await.unwrap();
        assert_eq!(
            words(&e),
            vec![
                (Some(1), "Quarterly revenue grew".into()),
                (Some(2), "Hiring plan for Lagos office".into())
            ]
        );
    }

    #[tokio::test]
    async fn blank_pdf_page_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("scan.pdf");
        write_test_pdf(&p, &["first", "", "third"]);
        let e = extract(&p, Priority::Document).await.unwrap();
        assert_eq!(e.segments.iter().map(|s| s.page).collect::<Vec<_>>(), vec![Some(1), Some(3)]);
    }

    #[tokio::test]
    async fn scanned_page_is_read_in_page_order() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/scanned_letter.pdf");
        let e = extract(&p, Priority::Document).await.unwrap();
        let w = words(&e);
        assert_eq!(w.iter().map(|(p, _)| *p).collect::<Vec<_>>(), vec![Some(1), Some(2)]);
        assert!(w[0].1.contains("lovely evening"), "{w:?}");
        assert!(w[1].1.to_lowercase().contains("brass telescope"), "{w:?}");
    }

    #[tokio::test]
    async fn image_text_becomes_one_segment() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/screenshot_0914.png");
        let e = extract(&p, Priority::Image).await.unwrap();
        assert_eq!(e.segments.len(), 1);
        assert_eq!(e.segments[0].page, None);
        assert!(e.segments[0].text.contains("walnut shelves"), "{:?}", e.segments);
    }

    #[tokio::test]
    async fn garbage_pdf_is_an_error_not_a_crash() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("broken.pdf");
        std::fs::write(&p, b"%PDF-1.4\nthis is not really a pdf \x00\xff").unwrap();
        assert!(extract(&p, Priority::Document).await.is_err());
    }

    #[tokio::test]
    async fn txt_with_bad_utf8_is_lossy() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("notes.txt");
        std::fs::write(&p, b"caf\xe9 menu").unwrap();
        let e = extract(&p, Priority::Document).await.unwrap();
        assert_eq!(e.segments[0].text, "caf\u{FFFD} menu");
        assert_eq!(e.segments[0].page, None);
    }

    #[tokio::test]
    async fn csv_and_code_read_as_one_segment() {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in [("orders.csv", "id,item\n1,ceramic mugs\n"), ("main.py", "def greet():\n    print('hi')\n")] {
            let p = dir.path().join(name);
            std::fs::write(&p, body).unwrap();
            let e = extract(&p, Priority::Document).await.unwrap();
            assert_eq!(e.segments, vec![Segment { text: body.into(), ..Default::default() }]);
        }
    }

    #[test]
    fn html_drops_hidden_text_and_splits_paragraphs() {
        let html = r#"<!DOCTYPE html><html><head><title>Buns</title>
            <style>p { color: red; }</style><script>var x = "zephyrmarmot";</script></head>
            <body><h1>Buns</h1><p>Crush&nbsp;pods &amp; sift<p>Knead &copy; &#233;<br>Rise</body></html>"#;
        let text = html_text(html).unwrap();
        let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        assert_eq!(lines, ["Buns", "Buns", "Crush\u{a0}pods & sift", "Knead © é", "Rise"]);
    }

    #[test]
    fn messy_html_keeps_its_text() {
        let text = html_text("<p>Fish & chips<p>Unclosed <b>bold</i> text<p>if a < b then").unwrap();
        assert!(text.contains("Fish & chips"), "{text}");
        assert!(text.contains("Unclosed bold text"), "{text}");
    }

    #[test]
    fn binary_utf16_and_huge_text_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("data.log");
        std::fs::write(&p, b"MZ\x90\x00\x03binary").unwrap();
        assert_eq!(read_text(&p).unwrap_err(), "Not a text file");

        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend("café notes".encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&p, utf16).unwrap();
        assert_eq!(read_text(&p).unwrap(), "café notes");

        std::fs::write(&p, vec![b'a'; 11 * 1024 * 1024]).unwrap();
        assert!(read_text(&p).unwrap_err().starts_with("Text file too large"));
    }

    #[test]
    fn docx_xml_paragraphs_entities_and_tabs() {
        let xml = r#"<w:document><w:body>
            <w:p><w:r><w:t>Q3 budget</w:t></w:r><w:r><w:tab/><w:t xml:space="preserve"> &amp; plan</w:t></w:r></w:p>
            <w:p><w:r><w:t>caf&#233;</w:t></w:r></w:p>
            <w:p><w:r><w:instrText>IGNORED</w:instrText></w:r></w:p>
        </w:body></w:document>"#;
        assert_eq!(docx_xml_text(xml).unwrap(), "Q3 budget\t & plan\ncafé");
    }
}
