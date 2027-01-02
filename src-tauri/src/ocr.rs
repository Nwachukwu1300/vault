//! Text recognition with Apple's Vision framework: built into macOS, runs on
//! device, needs no model download. Used for images and for PDF pages that
//! have no text layer (scans).

use objc2::rc::autoreleasepool;
use objc2::AnyThread;
use objc2_core_foundation::{CFURL, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImageAlphaInfo, CGPDFBox,
    CGPDFDocument, CGPDFPage,
};
use objc2_foundation::{NSArray, NSDictionary, NSURL};
use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel};
use std::path::Path;

/// Argument that makes the app binary act as the one-shot PDF OCR helper.
pub const OCR_HELPER_ARG: &str = "--ocr";
/// Lines Vision is less sure of than this are dropped as noise.
const MIN_CONFIDENCE: f32 = 0.5;
/// Fewer letters or digits than this is stray noise (a sign in a holiday
/// photo, a logo), not text worth indexing.
const MIN_ALNUM: usize = 4;
/// Pages are rendered at twice PDF resolution, longest side capped here.
const RENDER_SCALE: f64 = 2.0;
const MAX_RENDER_SIDE: f64 = 4000.0;

/// Text in an image file. ImageIO reads JPEG, PNG, WebP and HEIC directly.
pub fn image_text(path: &Path) -> Result<String, String> {
    autoreleasepool(|_| {
        let url = NSURL::from_file_path(path).ok_or("Bad image path")?;
        let handler = unsafe {
            VNImageRequestHandler::initWithURL_options(VNImageRequestHandler::alloc(), &url, &NSDictionary::new())
        };
        recognize(&handler)
    })
}

/// Text of the given 1-based PDF pages, in the same order. A page that
/// can't be rendered comes back empty.
pub fn pdf_pages_text(path: &Path, pages: &[u32]) -> Result<Vec<String>, String> {
    let url = CFURL::from_file_path(path).ok_or("Bad PDF path")?;
    let doc = CGPDFDocument::with_url(Some(&url)).ok_or("Unreadable PDF")?;
    let count = CGPDFDocument::number_of_pages(Some(&doc));
    pages
        .iter()
        .map(|&n| {
            autoreleasepool(|_| {
                let Some(page) = (n as usize <= count).then(|| CGPDFDocument::page(Some(&doc), n as usize)).flatten()
                else {
                    return Ok(String::new());
                };
                match render(&page) {
                    Some(image) => {
                        let handler = unsafe {
                            VNImageRequestHandler::initWithCGImage_options(
                                VNImageRequestHandler::alloc(),
                                &image,
                                &NSDictionary::new(),
                            )
                        };
                        recognize(&handler)
                    }
                    None => Ok(String::new()),
                }
            })
        })
        .collect()
}

/// Draw a PDF page onto a white RGB bitmap.
fn render(page: &CGPDFPage) -> Option<objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>> {
    let rect = CGPDFPage::box_rect(Some(page), CGPDFBox::CropBox);
    let rotated = CGPDFPage::rotation_angle(Some(page)).rem_euclid(180) == 90;
    let (w, h) = if rotated { (rect.size.height, rect.size.width) } else { (rect.size.width, rect.size.height) };
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let scale = RENDER_SCALE.min(MAX_RENDER_SIDE / w.max(h));
    let (pw, ph) = ((w * scale).round() as usize, (h * scale).round() as usize);
    let space = CGColorSpace::new_device_rgb()?;
    // Null data: CoreGraphics owns the pixel buffer.
    let ctx = unsafe {
        CGBitmapContextCreate(std::ptr::null_mut(), pw, ph, 8, 0, Some(&space), CGImageAlphaInfo::NoneSkipLast.0)
    }?;
    let full = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(pw as f64, ph as f64));
    CGContext::set_rgb_fill_color(Some(&ctx), 1.0, 1.0, 1.0, 1.0);
    CGContext::fill_rect(Some(&ctx), full);
    // The drawing transform only scales down, so scale up first, then fit
    // the page (with its rotation) into the unscaled rect.
    CGContext::scale_ctm(Some(&ctx), scale, scale);
    let fit = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, h));
    let transform = CGPDFPage::drawing_transform(Some(page), CGPDFBox::CropBox, fit, 0, true);
    CGContext::concat_ctm(Some(&ctx), transform);
    CGContext::draw_pdf_page(Some(&ctx), Some(page));
    CGBitmapContextCreateImage(Some(&ctx))
}

fn recognize(handler: &VNImageRequestHandler) -> Result<String, String> {
    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setUsesLanguageCorrection(true);
    request.setAutomaticallyDetectsLanguage(true);
    let requests = NSArray::from_retained_slice(&[objc2::rc::Retained::into_super(objc2::rc::Retained::into_super(
        request.clone(),
    ))]);
    let requests: &NSArray<VNRequest> = &requests;
    handler
        .performRequests_error(requests)
        .map_err(|e| format!("OCR failed: {}", e.localizedDescription()))?;
    let lines: Vec<String> = request
        .results()
        .map(|obs| {
            obs.iter()
                .filter_map(|o| o.topCandidates(1).firstObject())
                .filter(|t| t.confidence() >= MIN_CONFIDENCE)
                .map(|t| t.string().to_string())
                .collect()
        })
        .unwrap_or_default();
    let text = lines.join("\n");
    Ok(if text.chars().filter(|c| c.is_alphanumeric()).count() < MIN_ALNUM { String::new() } else { text })
}

/// Body of the OCR helper process: print the requested pages' text as a
/// JSON array of strings and return the exit code.
pub fn ocr_helper_main(path: &Path, pages: Option<&str>) -> i32 {
    // No page list: an image. A page list: those pages of a PDF.
    let result = match pages.map(|p| p.split(',').map(str::parse).collect::<Result<Vec<u32>, _>>()) {
        None => image_text(path).map(|t| vec![t]),
        Some(Ok(p)) => pdf_pages_text(path, &p),
        Some(Err(e)) => Err(format!("Bad page list: {e}")),
    };
    match result.and_then(|t| serde_json::to_writer(std::io::stdout().lock(), &t).map_err(|e| e.to_string())) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(name)
    }

    fn squash(s: &str) -> String {
        s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
    }

    #[test]
    fn reads_text_in_a_screenshot() {
        let text = squash(&image_text(&fixture("screenshot_0914.png")).unwrap());
        assert!(text.contains("saffron delivery van"), "{text}");
    }

    #[test]
    fn photo_without_text_gives_nothing() {
        // A photo of people at a table: any stray letters are under the noise floor.
        let text = image_text(&fixture("IMG_4821.jpg")).unwrap();
        assert!(text.chars().filter(|c| c.is_alphanumeric()).count() < 40, "{text}");
    }

    #[test]
    fn reads_a_scanned_pdf_page() {
        let pages = pdf_pages_text(&fixture("scanned_letter.pdf"), &[2, 9]).unwrap();
        assert!(squash(&pages[0]).contains("brass telescope"), "{:?}", pages[0]);
        assert_eq!(pages[1], "", "a page past the end is empty");
    }

    #[test]
    fn missing_file_is_an_error() {
        assert!(image_text(Path::new("/nonexistent/x.png")).is_err());
        assert!(pdf_pages_text(Path::new("/nonexistent/x.pdf"), &[1]).is_err());
    }
}
