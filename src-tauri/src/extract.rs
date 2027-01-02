//! Turns a file into position-tagged text: pages for PDFs, timestamps for
//! audio and video, a single untagged segment for other documents.

use crate::indexer::Priority;
use crate::transcription::transcribe;
use crate::files::{HTML_EXTENSIONS, TEXT_EXTENSIONS};
use quick_xml::escape::{resolve_html5_entity, resolve_predefined_entity};
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use zip::ZipArchive;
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
/// textutil reads DOC, RTF and ODT; one taking longer is treated as broken.
const TEXTUTIL_TIMEOUT: Duration = Duration::from_secs(60);
/// Largest zip part read, uncompressed: a small crafted file can't balloon
/// into gigabytes in memory.
const MAX_ZIP_PART_BYTES: u64 = 50 * 1024 * 1024;
/// Unpacked bytes one document may read across all its zip parts, so a
/// deck listing the same huge slide a thousand times stops early.
const MAX_ZIP_DOC_BYTES: u64 = 200 * 1024 * 1024;
/// Output kept from the PDF helper: a ceiling, far above real documents.
const MAX_HELPER_OUTPUT: u64 = 512 * 1024 * 1024;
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
        Priority::Document => match extension(path).as_str() {
            "pdf" => pdf_pages(path).await,
            "doc" | "rtf" | "odt" => textutil_text(path).await.map(untagged),
            "pages" | "key" | "numbers" => iwork_preview(path).await,
            _ => {
                let p: PathBuf = path.to_path_buf();
                tokio::task::spawn_blocking(move || extract_document(&p))
                    .await
                    .map_err(|_| "Unreadable document (parser crashed)".to_string())?
            }
        },
    }
}

fn extract_document(path: &Path) -> Result<Extracted, String> {
    match extension(path).as_str() {
        "pptx" => pptx_slides(path),
        "xlsx" => xlsx_sheets(path),
        "epub" => epub_chapters(path),
        _ => Ok(untagged(document_text(path)?)),
    }
}

/// Numbered segments (slides, sheets, chapters), skipping blank ones.
fn numbered(texts: Vec<String>) -> Extracted {
    let segments = texts
        .into_iter()
        .enumerate()
        .filter(|(_, text)| !text.trim().is_empty())
        .map(|(i, text)| Segment { text, page: Some(i as u32 + 1), ..Default::default() })
        .collect();
    Extracted { segments }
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
    let out = run_capped(&exe, args, timeout, MAX_HELPER_OUTPUT, "PDF reader").await?;
    serde_json::from_slice(&out).map_err(|e| format!("Bad PDF reader output: {e}"))
}

/// Run a program on an untrusted file and return its stdout. A crash, a
/// hang or more than `max_out` bytes of output fails this one file, never
/// the app: the output is capped as it arrives and the child killed.
async fn run_capped(program: &Path, args: &[&std::ffi::OsStr], timeout: Duration, max_out: u64, what: &str) -> Result<Vec<u8>, String> {
    use tokio::io::AsyncReadExt;
    let mut child = tokio::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // Dropping the child on timeout kills it.
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Failed to start {what}: {e}"))?;
    let mut stdout = child.stdout.take().ok_or_else(|| format!("{what} has no output"))?;
    // Drained on its own so a chatty child can't stall on a full stderr pipe.
    let stderr = child.stderr.take().ok_or_else(|| format!("{what} has no error output"))?;
    let err_tail = tokio::spawn(tail(stderr));
    // Returning early drops the child, which kills it.
    let run = async {
        let mut out = Vec::new();
        (&mut stdout).take(max_out + 1).read_to_end(&mut out).await.map_err(|e| format!("{what} failed: {e}"))?;
        if out.len() as u64 > max_out {
            return Err(format!("Document too large to index ({what} output over {} MB)", max_out / 1_000_000));
        }
        let status = child.wait().await.map_err(|e| format!("{what} failed: {e}"))?;
        if !status.success() {
            let err = err_tail.await.unwrap_or_default();
            return Err(String::from_utf8_lossy(&err).lines().last().unwrap_or("parser crashed").to_string());
        }
        Ok(out)
    };
    tokio::time::timeout(timeout, run).await.map_err(|_| format!("{what} took too long"))?
}

/// A stream read to its end, keeping only the last 4 KB (enough for the
/// error line).
async fn tail(mut stream: impl tokio::io::AsyncRead + Unpin) -> Vec<u8> {
    use tokio::io::AsyncReadExt;
    let (mut kept, mut buf) = (Vec::new(), [0u8; 8192]);
    while let Ok(n) = stream.read(&mut buf).await {
        if n == 0 {
            break;
        }
        kept.extend_from_slice(&buf[..n]);
        if kept.len() > 8192 {
            kept.drain(..kept.len() - 4096);
        }
    }
    kept
}

/// DOC, RTF and ODT through macOS's own converter, in a child process.
async fn textutil_text(path: &Path) -> Result<String, String> {
    // Pinned from the extension: left to sniff, textutil opens a disguised
    // HTML file with WebKit, which can fetch remote images.
    let format = extension(path);
    let args = ["-format".as_ref(), format.as_ref(), "-convert".as_ref(), "txt".as_ref(), "-stdout".as_ref(), path.as_os_str()];
    let out = run_capped(Path::new("/usr/bin/textutil"), &args, TEXTUTIL_TIMEOUT, MAX_TEXT_BYTES, "textutil").await?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Pages, Keynote and Numbers keep their text in Apple's private format.
/// iWork '09 files carry a full preview PDF; newer ones only a JPEG of the
/// first page or slide, read with OCR.
/// shortcut: newer iWork files index page 1 only; export a PDF through the
/// apps (AppleScript) if users need the rest.
async fn iwork_preview(path: &Path) -> Result<Extracted, String> {
    let p = path.to_path_buf();
    let (bytes, is_pdf) = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, bool), String> {
        let mut zip = open_zip(&p)?;
        if zip.has("QuickLook/Preview.pdf") {
            return Ok((zip_entry(&mut zip, "QuickLook/Preview.pdf", MAX_ZIP_PART_BYTES)?, true));
        }
        Ok((zip_entry(&mut zip, "preview.jpg", MAX_ZIP_PART_BYTES)?, false))
    })
    .await
    .map_err(|_| "Unreadable iWork file (reader crashed)".to_string())??;
    let tmp = std::env::temp_dir().join(format!("vault_iwork_{}.{}", uuid::Uuid::new_v4(), if is_pdf { "pdf" } else { "jpg" }));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("Failed to write preview: {e}"))?;
    let result = if is_pdf { pdf_pages(&tmp).await } else { ocr_image(&tmp).await.map(|text| numbered(vec![text])) };
    let _ = std::fs::remove_file(&tmp);
    result
}

/// A zip document and the unpacked bytes it may still read.
struct Zip {
    archive: ZipArchive<File>,
    left: u64,
}

impl Zip {
    fn has(&self, name: &str) -> bool {
        self.archive.file_names().any(|n| n == name)
    }
}

fn open_zip(path: &Path) -> Result<Zip, String> {
    let kind = extension(path).to_uppercase();
    let file = File::open(path).map_err(|e| format!("Failed to open {kind}: {e}"))?;
    let archive = ZipArchive::new(file).map_err(|e| format!("Not a valid {kind}: {e}"))?;
    Ok(Zip { archive, left: MAX_ZIP_DOC_BYTES })
}

/// One part of a zip, read whole, refused past `max` bytes uncompressed or
/// past what is left of the document's budget.
fn zip_entry(zip: &mut Zip, name: &str, max: u64) -> Result<Vec<u8>, String> {
    let cap = max.min(zip.left);
    let entry = zip.archive.by_name(name).map_err(|e| format!("Missing {name}: {e}"))?;
    let mut out = Vec::new();
    // The declared size can lie, so the read itself is capped too.
    let read = entry.take(cap + 1).read_to_end(&mut out);
    // Every byte unpacked counts, even when the part is then refused, so a
    // document can't retry an oversized part for free.
    zip.left = zip.left.saturating_sub(out.len() as u64);
    read.map_err(|e| format!("Failed to read {name}: {e}"))?;
    if out.len() as u64 > cap {
        return Err(format!("Document too large to index ({name} unpacks past the limit)"));
    }
    Ok(out)
}

/// Fail once a document's text passes the plain-text limit, however it got
/// there (repeated parts, cells pointing at one huge string).
fn check_text_budget(len: usize) -> Result<(), String> {
    if len as u64 > MAX_TEXT_BYTES {
        return Err(format!("Document too large to index (over {} MB of text)", MAX_TEXT_BYTES / 1_000_000));
    }
    Ok(())
}

fn zip_text(zip: &mut Zip, name: &str) -> Result<String, String> {
    Ok(String::from_utf8_lossy(&zip_entry(zip, name, MAX_ZIP_PART_BYTES)?).into_owned())
}

fn attr(e: &BytesStart, key: &str) -> Option<String> {
    let a = e.try_get_attribute(key).ok()??;
    a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned())
}

/// `&amp;`, `&#233;` and friends, which quick_xml hands over as separate events.
fn push_ref(text: &mut String, r: &BytesRef) {
    if let Ok(Some(c)) = r.resolve_char_ref() {
        text.push(c);
    } else if let Some(s) = resolve_predefined_entity(r) {
        text.push_str(s);
    }
}

/// The parts a main part lists in its own order (the slides of a deck, the
/// sheets of a workbook), as (zip path, name attribute). The main part names
/// them by relationship id, and its .rels file maps ids to paths, so a
/// reordered deck keeps its order.
fn ordered_parts(zip: &mut Zip, main: &str, tag: &str) -> Result<Vec<(String, String)>, String> {
    let (dir, file) = main.rsplit_once('/').unwrap_or(("", main));
    let rels_name = format!("{dir}/_rels/{file}.rels");
    let rels = zip_text(zip, &rels_name)?;
    let mut targets: HashMap<String, String> = HashMap::new();
    let mut reader = Reader::from_str(&rels);
    loop {
        match reader.read_event().map_err(|e| format!("Bad {rels_name}: {e}"))? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Relationship" => {
                if let (Some(id), Some(target)) = (attr(&e, "Id"), attr(&e, "Target")) {
                    let path = target.strip_prefix('/').map_or_else(|| format!("{dir}/{target}"), str::to_string);
                    targets.insert(id, path);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let xml = zip_text(zip, main)?;
    let (mut parts, mut seen) = (Vec::new(), std::collections::HashSet::new());
    let mut reader = Reader::from_str(&xml);
    loop {
        match reader.read_event().map_err(|e| format!("Bad {main}: {e}"))? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == tag => {
                // A part listed twice is read once.
                let path = attr(&e, "r:id").and_then(|id| targets.get(&id));
                if let Some(path) = path.filter(|p| seen.insert(p.as_str())) {
                    parts.push((path.clone(), attr(&e, "name").unwrap_or_default()));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(parts)
}

/// PPTX: one segment per slide, numbered in presentation order.
/// shortcut: speaker notes aren't read; add ppt/notesSlides if users ask.
fn pptx_slides(path: &Path) -> Result<Extracted, String> {
    let mut zip = open_zip(path)?;
    let mut texts = Vec::new();
    for (part, _) in ordered_parts(&mut zip, "ppt/presentation.xml", "sldId")? {
        texts.push(runs_text(&zip_text(&mut zip, &part)?, "a:t", "a:p")?);
        check_text_budget(texts.iter().map(String::len).sum())?;
    }
    Ok(numbered(texts))
}

/// XLSX: one segment per sheet, headed by its name, a line per row with
/// tab-separated cells.
/// shortcut: formulas aren't read, only the values Excel saved with them.
fn xlsx_sheets(path: &Path) -> Result<Extracted, String> {
    let mut zip = open_zip(path)?;
    // A workbook with only numbers has no shared strings.
    let shared = if zip.has("xl/sharedStrings.xml") {
        shared_strings(&zip_text(&mut zip, "xl/sharedStrings.xml")?)?
    } else {
        Vec::new()
    };
    let mut texts = Vec::new();
    let mut total = 0;
    for (part, name) in ordered_parts(&mut zip, "xl/workbook.xml", "sheet")? {
        let rows = sheet_rows(&zip_text(&mut zip, &part)?, &shared, MAX_TEXT_BYTES as usize - total)?;
        let text = if rows.trim().is_empty() { String::new() } else { format!("Sheet: {name}\n{rows}") };
        // Sheet names count too: a crafted workbook can make them huge.
        total += text.len();
        check_text_budget(total)?;
        texts.push(text);
    }
    Ok(numbered(texts))
}

/// The workbook's shared strings, in order; rich text runs are joined and
/// phonetic hints (`rPh`) left out.
fn shared_strings(xml: &str) -> Result<Vec<String>, String> {
    let mut reader = Reader::from_str(xml);
    let (mut out, mut current) = (Vec::new(), String::new());
    let (mut in_t, mut in_phonetic) = (false, false);
    loop {
        match reader.read_event().map_err(|e| format!("Bad shared strings: {e}"))? {
            Event::Start(e) => match e.local_name().as_ref() {
                "t" => in_t = true,
                "rPh" => in_phonetic = true,
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "t" => in_t = false,
                "rPh" => in_phonetic = false,
                "si" => {
                    let s = std::mem::take(&mut current);
                    // Blank cells skip the text budget, so many cells pointing at
                    // one huge blank string must not copy it each time.
                    out.push(if s.trim().is_empty() { String::new() } else { s });
                }
                _ => {}
            },
            Event::Text(t) if in_t && !in_phonetic => current.push_str(&t.xml10_content()),
            Event::GeneralRef(r) if in_t && !in_phonetic => push_ref(&mut current, &r),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// A worksheet's cells as text: shared and inline strings, numbers and
/// booleans, a line per row. Fails past `budget` bytes, checked per cell,
/// since many cells can point at one huge shared string.
fn sheet_rows(xml: &str, shared: &[String], budget: usize) -> Result<String, String> {
    let mut reader = Reader::from_str(xml);
    let (mut text, mut row, mut value) = (String::new(), Vec::<String>::new(), String::new());
    let mut row_len = 0;
    let (mut kind, mut in_value) = (String::new(), false);
    loop {
        match reader.read_event().map_err(|e| format!("Bad worksheet: {e}"))? {
            Event::Start(e) => match e.local_name().as_ref() {
                "c" => kind = attr(&e, "t").unwrap_or_default(),
                // <v> holds the value; <t> the text of an inline string.
                "v" | "t" => in_value = true,
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "v" | "t" => in_value = false,
                "c" => {
                    let cell = match kind.as_str() {
                        "s" => value.trim().parse::<usize>().ok().and_then(|i| shared.get(i)).cloned().unwrap_or_default(),
                        "b" => if value.trim() == "1" { "TRUE".into() } else { "FALSE".into() },
                        _ => value.clone(),
                    };
                    if !cell.trim().is_empty() {
                        row_len += cell.len() + 1;
                        if text.len() + row_len > budget {
                            return Err(format!("Document too large to index (over {} MB of text)", MAX_TEXT_BYTES / 1_000_000));
                        }
                        row.push(cell);
                    }
                    value.clear();
                }
                "row" if !row.is_empty() => {
                    text.push_str(&row.join("\t"));
                    text.push('\n');
                    row.clear();
                    row_len = 0;
                }
                _ => {}
            },
            Event::Text(t) if in_value => value.push_str(&t.xml10_content()),
            Event::GeneralRef(r) if in_value => push_ref(&mut value, &r),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(text)
}

/// EPUB: one segment per document in the spine (its reading order).
fn epub_chapters(path: &Path) -> Result<Extracted, String> {
    let mut zip = open_zip(path)?;
    let container = zip_text(&mut zip, "META-INF/container.xml")?;
    let mut opf_path = None;
    let mut reader = Reader::from_str(&container);
    loop {
        match reader.read_event().map_err(|e| format!("Bad EPUB container: {e}"))? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "rootfile" => {
                opf_path = attr(&e, "full-path");
                break;
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let opf_path = opf_path.ok_or("EPUB has no package file")?;
    let opf = zip_text(&mut zip, &opf_path)?;
    let (mut hrefs, mut spine) = (HashMap::new(), Vec::new());
    let mut reader = Reader::from_str(&opf);
    loop {
        match reader.read_event().map_err(|e| format!("Bad EPUB package: {e}"))? {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "item" => {
                    if let (Some(id), Some(href)) = (attr(&e, "id"), attr(&e, "href")) {
                        hrefs.insert(id, href);
                    }
                }
                "itemref" => spine.extend(attr(&e, "idref")),
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    let dir = opf_path.rsplit_once('/').map_or("", |(d, _)| d);
    let mut texts = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for href in spine.iter().filter_map(|id| hrefs.get(id)) {
        // shortcut: only %20 is decoded in hrefs; decode fully if other escapes show up.
        let href = href.replace("%20", " ");
        let part = if dir.is_empty() { href } else { format!("{dir}/{href}") };
        // A chapter listed twice, under any id, is read once.
        if !seen.insert(part.clone()) {
            continue;
        }
        // A missing or oversized chapter is skipped; the rest of the book still indexes.
        if let Ok(xhtml) = zip_text(&mut zip, &part) {
            texts.push(html_text(&xhtml).unwrap_or_default());
            check_text_budget(texts.iter().map(String::len).sum())?;
        }
    }
    // Numbered by readable chapters, so a cover image doesn't count as one.
    Ok(numbered(texts.into_iter().filter(|t| !t.trim().is_empty()).collect()))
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
    let mut zip = open_zip(path)?;
    let text = runs_text(&zip_text(&mut zip, "word/document.xml")?, "w:t", "w:p")?;
    check_text_budget(text.len())?;
    Ok(text)
}

/// Text of the `run` elements (`w:t` in Word, `a:t` in PowerPoint), a line
/// per `para` element, tabs and breaks kept.
fn runs_text(xml: &str, run: &str, para: &str) -> Result<String, String> {
    let mut reader = Reader::from_str(xml);
    let mut text = String::new();
    let mut in_text = false;
    loop {
        match reader.read_event().map_err(|e| format!("Bad document XML: {e}"))? {
            Event::Start(e) if e.name().as_ref() == run => in_text = true,
            Event::End(e) => match e.name().as_ref() {
                n if n == run => in_text = false,
                n if n == para => text.push('\n'),
                _ => {}
            },
            Event::Empty(e) => match e.name().as_ref() {
                "w:tab" | "a:tab" => text.push('\t'),
                "w:br" | "w:cr" | "a:br" => text.push('\n'),
                _ => {}
            },
            Event::Text(t) if in_text => text.push_str(&t.xml10_content()),
            Event::GeneralRef(r) if in_text => push_ref(&mut text, &r),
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

    fn part(name: &str, data: impl Into<Vec<u8>>) -> (String, Vec<u8>) {
        (name.to_string(), data.into())
    }

    fn write_zip(path: &Path, parts: Vec<(String, Vec<u8>)>) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, data) in parts {
            zip.start_file(name, zip::write::FileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, &data).unwrap();
        }
        zip.finish().unwrap();
    }

    #[tokio::test]
    async fn textutil_reads_doc_odt_and_rtf() {
        let dir = tempfile::tempdir().unwrap();
        let txt = dir.path().join("memo.txt");
        std::fs::write(&txt, "The copper kettle sale ends Friday.").unwrap();
        for ext in ["doc", "odt"] {
            let out = dir.path().join(format!("memo.{ext}"));
            let made = std::process::Command::new("/usr/bin/textutil")
                .args(["-convert", ext, "-output"])
                .arg(&out)
                .arg(&txt)
                .status()
                .unwrap();
            assert!(made.success());
        }
        std::fs::write(dir.path().join("memo.rtf"), r"{\rtf1\ansi The copper kettle sale ends Friday.}").unwrap();
        for ext in ["doc", "odt", "rtf"] {
            let e = extract(&dir.path().join(format!("memo.{ext}")), Priority::Document).await.unwrap();
            assert_eq!(words(&e), vec![(None, "The copper kettle sale ends Friday.".into())], "{ext}");
        }
    }

    #[tokio::test]
    async fn pptx_slides_keep_presentation_order() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("deck.pptx");
        let slide = |text: &str| {
            format!(
                r#"<p:sld xmlns:a="a" xmlns:p="p"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p><a:p><a:r><a:t>second line</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
            )
        };
        // slide2.xml is shown first: order comes from the presentation, not file names.
        write_zip(
            &p,
            vec![
                part(
                    "ppt/presentation.xml",
                    r#"<p:presentation xmlns:p="p" xmlns:r="r"><p:sldIdLst><p:sldId id="256" r:id="rId3"/><p:sldId id="257" r:id="rId2"/></p:sldIdLst></p:presentation>"#,
                ),
                part(
                    "ppt/_rels/presentation.xml.rels",
                    r#"<Relationships><Relationship Id="rId2" Target="slides/slide1.xml"/><Relationship Id="rId3" Target="slides/slide2.xml"/></Relationships>"#,
                ),
                part("ppt/slides/slide1.xml", slide("Budget &amp; hiring")),
                part("ppt/slides/slide2.xml", slide("Welcome to Q3")),
            ],
        );
        let e = extract(&p, Priority::Document).await.unwrap();
        assert_eq!(
            words(&e),
            vec![(Some(1), "Welcome to Q3 second line".into()), (Some(2), "Budget & hiring second line".into())]
        );
    }

    #[tokio::test]
    async fn xlsx_sheets_keep_names_and_cell_values() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("budget.xlsx");
        write_zip(
            &p,
            vec![
                part(
                    "xl/workbook.xml",
                    r#"<workbook xmlns:r="r"><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/><sheet name="Notes &amp; ideas" sheetId="2" r:id="rId2"/><sheet name="Empty" sheetId="3" r:id="rId3"/></sheets></workbook>"#,
                ),
                part(
                    "xl/_rels/workbook.xml.rels",
                    r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="/xl/worksheets/sheet2.xml"/><Relationship Id="rId3" Target="worksheets/sheet3.xml"/></Relationships>"#,
                ),
                part(
                    "xl/sharedStrings.xml",
                    r#"<sst><si><t>Rent</t></si><si><r><t>Office </t></r><r><t>chairs</t></r><rPh><t>ignored</t></rPh></si></sst>"#,
                ),
                part(
                    "xl/worksheets/sheet1.xml",
                    r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>1200.5</v></c></row><row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2"><f>SUM(B1)</f><v>300</v></c><c r="C2" t="b"><v>1</v></c></row></sheetData></worksheet>"#,
                ),
                part(
                    "xl/worksheets/sheet2.xml",
                    r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Ask about the lease</t></is></c></row></sheetData></worksheet>"#,
                ),
                part("xl/worksheets/sheet3.xml", r#"<worksheet><sheetData/></worksheet>"#),
            ],
        );
        let e = extract(&p, Priority::Document).await.unwrap();
        let got: Vec<(Option<u32>, &str)> = e.segments.iter().map(|s| (s.page, s.text.as_str())).collect();
        assert_eq!(
            got,
            vec![
                (Some(1), "Sheet: Budget\nRent\t1200.5\nOffice chairs\t300\tTRUE\n"),
                (Some(2), "Sheet: Notes & ideas\nAsk about the lease\n"),
            ]
        );
    }

    #[tokio::test]
    async fn epub_chapters_follow_the_spine() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("book.epub");
        write_zip(
            &p,
            vec![
                part("mimetype", "application/epub+zip"),
                part(
                    "META-INF/container.xml",
                    r#"<container><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
                ),
                part(
                    "OEBPS/content.opf",
                    r#"<package><manifest><item id="cover" href="cover.xhtml"/><item id="c1" href="text/chapter%201.xhtml"/><item id="c2" href="text/c2.xhtml"/></manifest><spine><itemref idref="cover"/><itemref idref="c2"/><itemref idref="c1"/></spine></package>"#,
                ),
                part("OEBPS/cover.xhtml", r#"<html><body><img src="cover.jpg"/></body></html>"#),
                part(
                    "OEBPS/text/chapter 1.xhtml",
                    r#"<html><body><p>The lighthouse keeper</p><script>var hidden = 1;</script></body></html>"#,
                ),
                part("OEBPS/text/c2.xhtml", r#"<html><body><h1>Prologue</h1><p>A storm rolls in</p></body></html>"#),
            ],
        );
        let e = extract(&p, Priority::Document).await.unwrap();
        assert_eq!(words(&e), vec![(Some(1), "Prologue A storm rolls in".into()), (Some(2), "The lighthouse keeper".into())]);
    }

    #[tokio::test]
    async fn iwork_reads_preview_pdf_or_first_page_image() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("preview.pdf");
        write_test_pdf(&pdf, &["Garden party plan", "Guest list"]);
        let old = dir.path().join("old.pages");
        write_zip(&old, vec![part("index.xml", "<sl:document/>"), part("QuickLook/Preview.pdf", std::fs::read(&pdf).unwrap())]);
        let e = extract(&old, Priority::Document).await.unwrap();
        assert_eq!(words(&e), vec![(Some(1), "Garden party plan".into()), (Some(2), "Guest list".into())]);

        let png = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/screenshot_0914.png");
        let jpg = dir.path().join("preview.jpg");
        let made = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "jpeg"])
            .arg(&png)
            .arg("--out")
            .arg(&jpg)
            .output()
            .unwrap();
        assert!(made.status.success());
        let new = dir.path().join("new.key");
        write_zip(&new, vec![part("Index/Document.iwa", "binary"), part("preview.jpg", std::fs::read(&jpg).unwrap())]);
        let e = extract(&new, Priority::Document).await.unwrap();
        assert_eq!(e.segments.len(), 1);
        assert_eq!(e.segments[0].page, Some(1));
        assert!(e.segments[0].text.contains("walnut shelves"), "{:?}", e.segments);
    }

    #[tokio::test]
    async fn html_disguised_as_doc_is_not_opened_as_html() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("invoice.doc");
        std::fs::write(&p, r#"<html><body><p>Pay now</p><img src="http://127.0.0.1:9/pixel.png"></body></html>"#).unwrap();
        // Forced to read it as Word, textutil either fails or returns no HTML text.
        if let Ok(e) = extract(&p, Priority::Document).await {
            assert!(!words(&e).iter().any(|(_, t)| t == "Pay now"), "{:?}", words(&e));
        }
    }

    #[tokio::test]
    async fn a_pem_key_file_is_not_read_as_keynote() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("server.key");
        std::fs::write(&p, "-----BEGIN PRIVATE KEY-----\nMIIEvQ\n-----END PRIVATE KEY-----\n").unwrap();
        assert!(extract(&p, Priority::Document).await.unwrap_err().starts_with("Not a valid KEY"));
    }

    #[test]
    fn zip_parts_over_the_cap_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("big.docx");
        write_zip(&p, vec![part("word/document.xml", "x".repeat(5000))]);
        let mut zip = open_zip(&p).unwrap();
        assert!(zip_entry(&mut zip, "word/document.xml", 4096).unwrap_err().contains("too large"));
        assert_eq!(zip_entry(&mut zip, "word/document.xml", 5000).unwrap().len(), 5000);
        // The document-wide budget is spent by every read, including repeats
        // and refused ones.
        zip.left = 7000;
        assert!(zip_entry(&mut zip, "word/document.xml", MAX_ZIP_PART_BYTES).is_ok());
        assert!(zip_entry(&mut zip, "word/document.xml", MAX_ZIP_PART_BYTES).unwrap_err().contains("too large"));
        assert_eq!(zip.left, 0);
    }

    #[test]
    fn cells_pointing_at_one_huge_string_hit_the_text_budget() {
        let shared = vec!["x".repeat(1000)];
        let cells = r#"<c t="s"><v>0</v></c>"#.repeat(200);
        let xml = format!("<worksheet><sheetData><row>{cells}</row></sheetData></worksheet>");
        assert_eq!(sheet_rows(&xml, &shared, 1_000_000).unwrap().len(), 200 * 1001);
        assert!(sheet_rows(&xml, &shared, 50_000).unwrap_err().contains("too large"));
    }

    #[test]
    fn blank_shared_strings_keep_their_place_but_not_their_size() {
        let xml = format!("<sst><si><t>{}</t></si><si><t>kiln</t></si></sst>", " ".repeat(1000));
        assert_eq!(shared_strings(&xml).unwrap(), ["", "kiln"]);
    }

    #[test]
    fn huge_sheet_names_and_docx_text_hit_the_text_budget() {
        let dir = tempfile::tempdir().unwrap();
        let huge = "x".repeat(MAX_TEXT_BYTES as usize + 1);
        let xlsx = dir.path().join("names.xlsx");
        write_zip(
            &xlsx,
            vec![
                part("xl/workbook.xml", format!(r#"<workbook><sheets><sheet name="{huge}" r:id="r1"/></sheets></workbook>"#)),
                part("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="r1" Target="s1.xml"/></Relationships>"#),
                part("xl/s1.xml", "<worksheet><sheetData><row><c><v>1</v></c></row></sheetData></worksheet>"),
            ],
        );
        assert!(xlsx_sheets(&xlsx).err().unwrap().contains("too large"));
        let docx = dir.path().join("huge.docx");
        write_zip(&docx, vec![part("word/document.xml", format!("<w:p><w:r><w:t>{huge}</w:t></w:r></w:p>"))]);
        assert!(docx_text(&docx).unwrap_err().contains("too large"));
    }

    #[test]
    fn docx_xml_paragraphs_entities_and_tabs() {
        let xml = r#"<w:document><w:body>
            <w:p><w:r><w:t>Q3 budget</w:t></w:r><w:r><w:tab/><w:t xml:space="preserve"> &amp; plan</w:t></w:r></w:p>
            <w:p><w:r><w:t>caf&#233;</w:t></w:r></w:p>
            <w:p><w:r><w:instrText>IGNORED</w:instrText></w:r></w:p>
        </w:body></w:document>"#;
        assert_eq!(runs_text(xml, "w:t", "w:p").unwrap(), "Q3 budget\t & plan\ncafé");
    }
}
