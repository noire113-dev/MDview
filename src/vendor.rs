use std::borrow::Cow;
use std::io::Read;

use flate2::read::GzDecoder;
use wry::http::{Response, StatusCode, header};

const MERMAID_JS_GZ: &[u8] = include_bytes!("../assets/vendor/mermaid.min.js.gz");
const KATEX_JS_GZ: &[u8] = include_bytes!("../assets/vendor/katex.min.js.gz");
const KATEX_CSS_GZ: &[u8] = include_bytes!("../assets/vendor/katex.min.css.gz");

const FONT_AMS_REGULAR: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_AMS-Regular.woff2");
const FONT_CAL_BOLD: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Caligraphic-Bold.woff2");
const FONT_CAL_REGULAR: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Caligraphic-Regular.woff2");
const FONT_FRAK_BOLD: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Fraktur-Bold.woff2");
const FONT_FRAK_REGULAR: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Fraktur-Regular.woff2");
const FONT_MAIN_BOLD: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Main-Bold.woff2");
const FONT_MAIN_BOLDITALIC: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Main-BoldItalic.woff2");
const FONT_MAIN_ITALIC: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Main-Italic.woff2");
const FONT_MAIN_REGULAR: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Main-Regular.woff2");
const FONT_MATH_BOLDITALIC: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Math-BoldItalic.woff2");
const FONT_MATH_ITALIC: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Math-Italic.woff2");
const FONT_SANS_BOLD: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_SansSerif-Bold.woff2");
const FONT_SANS_ITALIC: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_SansSerif-Italic.woff2");
const FONT_SANS_REGULAR: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_SansSerif-Regular.woff2");
const FONT_SCRIPT_REGULAR: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Script-Regular.woff2");
const FONT_SIZE1_REGULAR: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Size1-Regular.woff2");
const FONT_SIZE2_REGULAR: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Size2-Regular.woff2");
const FONT_SIZE3_REGULAR: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Size3-Regular.woff2");
const FONT_SIZE4_REGULAR: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Size4-Regular.woff2");
const FONT_TYPEWRITER_REGULAR: &[u8] = include_bytes!("../assets/vendor/fonts/KaTeX_Typewriter-Regular.woff2");

/// Serve embedded offline Mermaid 11 & KaTeX 0.16 vendor assets lazily on demand.
/// Decompresses `.gz` payloads host-side because WebView2 `CreateWebResourceResponse`
/// does not apply Chromium's `Content-Encoding: gzip` decoder to custom-protocol responses.
pub fn serve_vendor_asset(uri_path: &str) -> Option<Response<Cow<'static, [u8]>>> {
    let tail = uri_path.strip_prefix("/__mdview_vendor__/")?;
    let (content_type, gzipped, bytes): (&str, bool, &'static [u8]) = match tail {
        "mermaid.min.js" => ("application/javascript; charset=utf-8", true, MERMAID_JS_GZ),
        "katex.min.js" => ("application/javascript; charset=utf-8", true, KATEX_JS_GZ),
        "katex.min.css" => ("text/css; charset=utf-8", true, KATEX_CSS_GZ),
        "fonts/KaTeX_AMS-Regular.woff2" => ("font/woff2", false, FONT_AMS_REGULAR),
        "fonts/KaTeX_Caligraphic-Bold.woff2" => ("font/woff2", false, FONT_CAL_BOLD),
        "fonts/KaTeX_Caligraphic-Regular.woff2" => ("font/woff2", false, FONT_CAL_REGULAR),
        "fonts/KaTeX_Fraktur-Bold.woff2" => ("font/woff2", false, FONT_FRAK_BOLD),
        "fonts/KaTeX_Fraktur-Regular.woff2" => ("font/woff2", false, FONT_FRAK_REGULAR),
        "fonts/KaTeX_Main-Bold.woff2" => ("font/woff2", false, FONT_MAIN_BOLD),
        "fonts/KaTeX_Main-BoldItalic.woff2" => ("font/woff2", false, FONT_MAIN_BOLDITALIC),
        "fonts/KaTeX_Main-Italic.woff2" => ("font/woff2", false, FONT_MAIN_ITALIC),
        "fonts/KaTeX_Main-Regular.woff2" => ("font/woff2", false, FONT_MAIN_REGULAR),
        "fonts/KaTeX_Math-BoldItalic.woff2" => ("font/woff2", false, FONT_MATH_BOLDITALIC),
        "fonts/KaTeX_Math-Italic.woff2" => ("font/woff2", false, FONT_MATH_ITALIC),
        "fonts/KaTeX_SansSerif-Bold.woff2" => ("font/woff2", false, FONT_SANS_BOLD),
        "fonts/KaTeX_SansSerif-Italic.woff2" => ("font/woff2", false, FONT_SANS_ITALIC),
        "fonts/KaTeX_SansSerif-Regular.woff2" => ("font/woff2", false, FONT_SANS_REGULAR),
        "fonts/KaTeX_Script-Regular.woff2" => ("font/woff2", false, FONT_SCRIPT_REGULAR),
        "fonts/KaTeX_Size1-Regular.woff2" => ("font/woff2", false, FONT_SIZE1_REGULAR),
        "fonts/KaTeX_Size2-Regular.woff2" => ("font/woff2", false, FONT_SIZE2_REGULAR),
        "fonts/KaTeX_Size3-Regular.woff2" => ("font/woff2", false, FONT_SIZE3_REGULAR),
        "fonts/KaTeX_Size4-Regular.woff2" => ("font/woff2", false, FONT_SIZE4_REGULAR),
        "fonts/KaTeX_Typewriter-Regular.woff2" => ("font/woff2", false, FONT_TYPEWRITER_REGULAR),
        _ => return None,
    };

    let body: Cow<'static, [u8]> = if gzipped {
        let mut decoder = GzDecoder::new(bytes);
        let mut out = Vec::new();
        decoder.read_to_end(&mut out).ok()?;
        Cow::Owned(out)
    } else {
        Cow::Borrowed(bytes)
    };

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "public, max-age=86400, immutable")
        .body(body)
        .ok()
}
