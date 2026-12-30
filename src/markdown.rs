use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fmt::{self, Write as FmtWrite};
use std::io::Read;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::OnceLock;

use comrak::adapters::{SyntaxHighlightMeta, SyntaxHighlighterAdapter};
use comrak::nodes::NodeValue;
use comrak::options::Plugins;
use comrak::{Anchorizer, Arena, Options, format_html_with_plugins, parse_document};
use encoding_rs::{EUC_KR, UTF_16BE, UTF_16LE};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};

const PATH_SEG_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'&')
    .add(b'\'')
    .add(b'/')
    .add(b':')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'\\')
    .add(b'`')
    .add(b'{')
    .add(b'}');
use serde::Serialize;
use syntect::highlighting::ThemeSet;
use syntect::html::{ClassStyle, ClassedHTMLGenerator, css_for_theme_with_class_style};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

#[derive(Debug, Clone, Serialize)]
pub struct TocItem {
    pub level: u8,
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RenderedDoc {
    pub title: String,
    pub path_display: String,
    pub encoding: String,
    pub body_html: String,
    pub toc: Vec<TocItem>,
    pub line_count: usize,
    pub byte_size: usize,
    #[serde(skip)]
    pub allowed_abs_assets: HashSet<PathBuf>,
}

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static THEME_CSS: OnceLock<(String, String)> = OnceLock::new();

fn syntax_set() -> &'static SyntaxSet {
    SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

pub fn syntax_theme_css() -> &'static (String, String) {
    THEME_CSS.get_or_init(|| {
        let ts = ThemeSet::load_defaults();
        let style = ClassStyle::SpacedPrefixed { prefix: "sy-" };
        let light = ts
            .themes
            .get("InspiredGitHub")
            .and_then(|t| css_for_theme_with_class_style(t, style).ok())
            .unwrap_or_default();
        let dark = ts
            .themes
            .get("base16-ocean.dark")
            .and_then(|t| css_for_theme_with_class_style(t, style).ok())
            .unwrap_or_default();
        (light, dark)
    })
}

pub const CODE_HIGHLIGHT_MAX_BYTES: usize = 512 * 1024;
pub const TEXT_FILE_MAX_BYTES: usize = 10 * 1024 * 1024;
const MAX_TOC_HEADINGS: usize = 2000;

pub const TEXT_CODE_EXTENSIONS: &[&str] = &[
    "js", "mjs", "cjs", "ts", "mts", "cts", "jsx", "tsx", "json", "jsonc", "jsonl", "py", "pyw",
    "pyi", "rs", "toml", "yaml", "yml", "xml", "html", "htm", "css", "scss", "sass", "less",
    "sql", "sh", "bash", "zsh", "fish", "ps1", "psm1", "psd1", "bat", "cmd", "ini", "cfg",
    "conf", "env", "properties", "log", "csv", "tsv", "c", "h", "cpp", "cc", "cxx", "hpp", "hh",
    "cs", "java", "kt", "kts", "go", "rb", "php", "lua", "swift", "dart", "r", "pl", "zig",
    "nim", "vue", "svelte", "astro", "graphql", "gql", "proto", "diff", "patch", "txt",
    "gitignore", "gitattributes", "editorconfig", "dockerignore", "lock",
];

pub fn is_text_code_ext(path: &Path) -> bool {
    if let Some(ext) = path.extension().and_then(|e| e.to_str())
        && TEXT_CODE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
    {
        return true;
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        return matches!(
            lower.as_str(),
            "makefile"
                | "dockerfile"
                | "license"
                | "readme"
                | ".gitignore"
                | ".gitattributes"
                | ".editorconfig"
                | ".env"
                | ".env.local"
                | ".env.example"
                | ".dockerignore"
        );
    }
    false
}

fn resolve_syntax_token(token: &str) -> &str {
    match token.to_ascii_lowercase().as_str() {
        "ts" | "mts" | "cts" | "tsx" | "jsx" | "mjs" | "cjs" => "js",
        "jsonc" | "jsonl" => "json",
        "toml" | "cfg" | "conf" | "env" | "editorconfig" | "properties" => "ini",
        "scss" | "sass" | "less" => "css",
        "ps1" | "psm1" | "psd1" | "zsh" | "fish" => "sh",
        "pyw" | "pyi" => "py",
        "vue" | "svelte" | "astro" | "htm" => "html",
        "kts" => "java",
        "cmd" => "bat",
        "cc" | "cxx" | "hpp" | "hh" => "cpp",
        _ => token,
    }
}

struct ClassedSyntectAdapter {
    highlighted_bytes: std::sync::atomic::AtomicUsize,
}

impl ClassedSyntectAdapter {
    fn new() -> Self {
        Self {
            highlighted_bytes: std::sync::atomic::AtomicUsize::new(0),
        }
    }
}

const DOC_FENCE_HIGHLIGHT_BUDGET: usize = 1024 * 1024;

impl SyntaxHighlighterAdapter for ClassedSyntectAdapter {
    fn write_highlighted(
        &self,
        output: &mut dyn fmt::Write,
        highlight: &SyntaxHighlightMeta<'_>,
    ) -> fmt::Result {
        if highlight.code.len() > CODE_HIGHLIGHT_MAX_BYTES {
            return write_escaped_html(output, highlight.code);
        }
        let ss = syntax_set();
        let token = highlight
            .lang
            .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
            .next()
            .unwrap_or("")
            .trim();

        let syntax = if token.is_empty() {
            None
        } else {
            let mapped = resolve_syntax_token(token);
            ss.find_syntax_by_token(token)
                .or_else(|| ss.find_syntax_by_extension(token))
                .or_else(|| ss.find_syntax_by_token(mapped))
                .or_else(|| ss.find_syntax_by_extension(mapped))
        };

        if let Some(syntax) = syntax {
            use std::sync::atomic::Ordering::Relaxed;
            if self
                .highlighted_bytes
                .try_update(Relaxed, Relaxed, |used| {
                    let next = used.saturating_add(highlight.code.len());
                    (next <= DOC_FENCE_HIGHLIGHT_BUDGET).then_some(next)
                })
                .is_err()
            {
                return write_escaped_html(output, highlight.code);
            }
            let mut generator = ClassedHTMLGenerator::new_with_class_style(
                syntax,
                ss,
                ClassStyle::SpacedPrefixed { prefix: "sy-" },
            );
            let mut ok = true;
            for line in LinesWithEndings::from(highlight.code) {
                if generator
                    .parse_html_for_line_which_includes_newline(line)
                    .is_err()
                {
                    ok = false;
                    break;
                }
            }
            if ok {
                let html = generator.finalize();
                output.write_str(&html)?;
                return Ok(());
            }
        }

        write_escaped_html(output, highlight.code)
    }

    fn write_pre_tag(
        &self,
        output: &mut dyn fmt::Write,
        _highlight: &SyntaxHighlightMeta<'_>,
        attributes: BTreeMap<&str, Cow<'_, str>>,
    ) -> fmt::Result {
        output.write_str("<pre")?;
        for (k, v) in attributes {
            write!(output, " {}=\"{}\"", k, escape_attr(&v))?;
        }
        output.write_str(">")
    }

    fn write_code_tag(
        &self,
        output: &mut dyn fmt::Write,
        _highlight: &SyntaxHighlightMeta<'_>,
        attributes: BTreeMap<&str, Cow<'_, str>>,
    ) -> fmt::Result {
        output.write_str("<code")?;
        for (k, v) in attributes {
            write!(output, " {}=\"{}\"", k, escape_attr(&v))?;
        }
        output.write_str(">")
    }
}

fn write_escaped_html(output: &mut dyn fmt::Write, s: &str) -> fmt::Result {
    for ch in s.chars() {
        match ch {
            '&' => output.write_str("&amp;")?,
            '<' => output.write_str("&lt;")?,
            '>' => output.write_str("&gt;")?,
            '"' => output.write_str("&quot;")?,
            _ => output.write_char(ch)?,
        }
    }
    Ok(())
}

fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Detect encoding and decode bytes into UTF-8 string without garbled Korean text.
pub fn decode_text(bytes: &[u8]) -> (String, &'static str) {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return match std::str::from_utf8(rest) {
            Ok(s) => (s.to_owned(), "UTF-8 BOM"),
            Err(_) => (String::from_utf8_lossy(rest).into_owned(), "UTF-8 (lossy)"),
        };
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (cow, _) = UTF_16LE.decode_without_bom_handling(rest);
        return (cow.into_owned(), "UTF-16 LE");
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (cow, _) = UTF_16BE.decode_without_bom_handling(rest);
        return (cow.into_owned(), "UTF-16 BE");
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return (s.to_owned(), "UTF-8");
    }
    let (cow, _, had_errors) = EUC_KR.decode(bytes);
    if !had_errors {
        return (cow.into_owned(), "CP949 / EUC-KR");
    }
    (String::from_utf8_lossy(bytes).into_owned(), "UTF-8 (lossy)")
}

pub(crate) fn verify_regular_disk_file(path: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("파일을 찾을 수 없습니다: {}", path.display())
        } else {
            format!("파일을 열 수 없습니다: {} ({e})", path.display())
        }
    })?;
    if !meta.is_file() {
        return Err(format!("일반 파일만 열 수 있습니다: {}", path.display()));
    }
    let file = std::fs::File::open(path)
        .map_err(|e| format!("파일을 열 수 없습니다: {} ({e})", path.display()))?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_DISK, GetFileType};
        if unsafe { GetFileType(file.as_raw_handle()) } != FILE_TYPE_DISK {
            return Err(format!("일반 파일만 열 수 있습니다: {}", path.display()));
        }
    }
    let _ = file;
    Ok(())
}

fn read_text_file(path: &Path) -> Result<Vec<u8>, String> {
    let read_error = |e| format!("파일을 읽을 수 없습니다: {} ({})", path.display(), e);
    let too_large = || {
        format!(
            "파일이 너무 커서 텍스트 뷰어로 열 수 없습니다 (최대 10 MB): {}",
            path.display()
        )
    };
    let not_regular = || format!("일반 파일만 열 수 있습니다: {}", path.display());
    let metadata = std::fs::metadata(path).map_err(read_error)?;
    if !metadata.is_file() {
        return Err(not_regular());
    }
    let len = metadata.len();
    if len > TEXT_FILE_MAX_BYTES as u64 {
        return Err(too_large());
    }

    let file = std::fs::File::open(path).map_err(read_error)?;
    #[cfg(windows)]
    {
        // A DOS device may have a file-like name and non-directory attributes.
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_DISK, GetFileType};
        if unsafe { GetFileType(file.as_raw_handle()) } != FILE_TYPE_DISK {
            return Err(not_regular());
        }
    }

    // Bound the read even if the file grows after the metadata check.
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(TEXT_FILE_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(read_error)?;
    if bytes.len() > TEXT_FILE_MAX_BYTES {
        return Err(too_large());
    }
    Ok(bytes)
}

pub fn render_markdown_file(path: &Path) -> Result<RenderedDoc, String> {
    let bytes = read_text_file(path)?;
    let byte_size = bytes.len();
    let (decoded_text, encoding) = decode_text(&bytes);
    let raw_text: Cow<'_, str> = if decoded_text.contains('\r') {
        Cow::Owned(decoded_text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(&decoded_text)
    };
    let line_count = raw_text.lines().count();

    let (body_html, toc, allowed_abs_assets) = render_markdown_str_with_doc_path(&raw_text, Some(path));
    let title = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Untitled.md")
        .to_owned();

    Ok(RenderedDoc {
        title,
        path_display: path.display().to_string(),
        encoding: encoding.to_owned(),
        body_html,
        toc,
        line_count,
        byte_size,
        allowed_abs_assets,
    })
}

pub fn render_code_file(path: &Path) -> Result<RenderedDoc, String> {
    let bytes = read_text_file(path)?;
    let byte_size = bytes.len();
    let (decoded_text, encoding) = decode_text(&bytes);
    let raw_text: Cow<'_, str> = if decoded_text.contains('\r') {
        Cow::Owned(decoded_text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(&decoded_text)
    };
    let line_count = raw_text.lines().count().max(1);

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let lang_label = if ext.is_empty() {
        "TEXT".to_owned()
    } else {
        ext.to_ascii_uppercase()
    };

    let highlighted_html = if byte_size <= CODE_HIGHLIGHT_MAX_BYTES && !ext.is_empty() {
        let ss = syntax_set();
        let mapped = resolve_syntax_token(&ext);
        let syntax = ss
            .find_syntax_by_token(&ext)
            .or_else(|| ss.find_syntax_by_extension(&ext))
            .or_else(|| ss.find_syntax_by_token(mapped))
            .or_else(|| ss.find_syntax_by_extension(mapped));
        if let Some(syntax) = syntax {
            let mut generator = ClassedHTMLGenerator::new_with_class_style(
                syntax,
                ss,
                ClassStyle::SpacedPrefixed { prefix: "sy-" },
            );
            let mut ok = true;
            for line in LinesWithEndings::from(&raw_text) {
                if generator
                    .parse_html_for_line_which_includes_newline(line)
                    .is_err()
                {
                    ok = false;
                    break;
                }
            }
            if ok { Some(generator.finalize()) } else { None }
        } else {
            None
        }
    } else {
        None
    };

    let code_inner = match highlighted_html {
        Some(h) => h,
        None => {
            let mut escaped = String::with_capacity(raw_text.len() + 64);
            let _ = write_escaped_html(&mut escaped, &raw_text);
            escaped
        }
    };

    // Cap line-number gutter at 100k lines to prevent 80+ MiB memory amplification on pathological newline files.
    const MAX_GUTTER_LINES: usize = 100_000;
    let gutter_html = if line_count <= MAX_GUTTER_LINES {
        let mut gutter = String::with_capacity(line_count * 5);
        for i in 1..=line_count {
            let _ = writeln!(gutter, "{i}");
        }
        format!("<div class=\"code-gutter\" aria-hidden=\"true\">{gutter}</div>")
    } else {
        String::new()
    };

    let body_html = format!(
        "<div class=\"code-viewer\"><button type=\"button\" class=\"copy-code-btn code-copy-btn\">복사</button>{gutter_html}<pre class=\"code-pre\"><code>{code_inner}</code></pre></div>"
    );

    let title = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Untitled")
        .to_owned();

    let encoding_label = if byte_size > CODE_HIGHLIGHT_MAX_BYTES {
        format!("{lang_label} · {encoding} · 대형 파일")
    } else {
        format!("{lang_label} · {encoding}")
    };

    Ok(RenderedDoc {
        title,
        path_display: path.display().to_string(),
        encoding: encoding_label,
        body_html,
        toc: Vec::new(),
        line_count,
        byte_size,
        allowed_abs_assets: HashSet::new(),
    })
}

fn has_yaml_front_matter(input: &str) -> bool {
    let Some(rest) = input
        .strip_prefix("---\n")
        .or_else(|| input.strip_prefix("---\r\n"))
    else {
        return false;
    };

    let mut has_key = false;
    let mut accepts_list = false;
    for line in rest.lines() {
        let line = line.trim_end_matches([' ', '\t']);
        if line == "---" {
            return has_key;
        }
        if line.is_empty() {
            continue;
        }
        if has_key && line.starts_with([' ', '\t']) {
            continue;
        }
        // An empty key can introduce an indentless YAML sequence. After a
        // scalar, prefer keeping an ambiguous Markdown heading or list visible.
        if has_key && line.starts_with('#') {
            let rest = line.trim_start_matches('#');
            if !accepts_list && (rest.is_empty() || rest.starts_with([' ', '\t'])) {
                return false;
            }
            continue;
        }
        if line == "-" || line.starts_with("- ") || line.starts_with("-\t") {
            if !accepts_list {
                return false;
            }
            continue;
        }
        let Some((raw_key, value)) = line.split_once(':') else {
            return false;
        };
        let key = raw_key.trim_end();
        let unquoted = key
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| key.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(key);
        if unquoted.is_empty()
            || !unquoted
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
            || (!value.is_empty() && !value.starts_with([' ', '\t']))
        {
            return false;
        }
        has_key = true;
        accepts_list = value.trim().is_empty() || value.trim_start().starts_with('#');
    }
    false
}

#[cfg(test)]
pub fn render_markdown_str(input: &str) -> (String, Vec<TocItem>, HashSet<PathBuf>) {
    render_markdown_str_with_doc_path(input, None)
}

pub fn render_markdown_str_with_doc_path(
    input: &str,
    doc_path: Option<&Path>,
) -> (String, Vec<TocItem>, HashSet<PathBuf>) {
    let mut options = Options::default();
    options.extension.strikethrough = true;
    options.extension.table = true;
    options.extension.autolink = true;
    options.extension.tasklist = true;
    options.extension.superscript = false;
    options.extension.footnotes = true;
    options.extension.description_lists = true;
    options.extension.shortcodes = true;
    options.extension.alerts = true;
    options.extension.math_dollars = true;
    options.extension.math_dollars_block = true;
    options.extension.math_code = true;
    options.extension.cjk_friendly_emphasis = true;
    options.extension.header_id_prefix = Some(String::new());
    if has_yaml_front_matter(input) {
        options.extension.front_matter_delimiter = Some("---".to_owned());
    }

    options.parse.smart = false;
    options.render.r#unsafe = true;
    options.render.tasklist_classes = true;
    options.render.github_pre_lang = true;

    let arena = Arena::new();
    let root = parse_document(&arena, input, &options);

    // Rewrite local absolute / file:// image & link URLs into custom protocol URLs before HTML sanitization,
    // block cross-share/untrusted UNC image auto-loading (prevents zero-click SMB/NTLM leaks),
    // and guard inline dollar-math against currency/shell-variable false positives.
    let mut allowed_abs_assets: HashSet<PathBuf> = HashSet::new();
    let mut footnote_ids = HashSet::new();
    for node in root.descendants() {
        let mut data = node.data.borrow_mut();
        match &mut data.value {
            NodeValue::FootnoteDefinition(def) => {
                let mut id = String::from("fn-");
                let _ = comrak::html::escape_href(&mut id, &def.name, options.parse.relaxed_autolinks);
                footnote_ids.insert(id);
            }
            NodeValue::FootnoteReference(reference) => {
                let mut id = String::from("fnref-");
                let _ = comrak::html::escape_href(&mut id, &reference.name, options.parse.relaxed_autolinks);
                if reference.ref_num > 1 {
                    let _ = write!(id, "-{}", reference.ref_num);
                }
                footnote_ids.insert(id);
            }
            NodeValue::Image(link) => {
                if let Some((abs_path, rewritten)) = rewrite_local_abs_url(&link.url) {
                    if is_allowed_unc_asset(&abs_path, doc_path) {
                        allowed_abs_assets.insert(normalize_abs_key(&abs_path));
                        link.url = rewritten;
                    } else {
                        link.url.clear();
                    }
                } else if let Some(url) = normalize_relative_destination(&link.url) {
                    link.url = url;
                }
            }
            NodeValue::Link(link) => {
                if let Some((_abs_path, rewritten)) = rewrite_local_abs_url(&link.url) {
                    link.url = rewritten;
                } else if let Some(url) = normalize_relative_destination(&link.url) {
                    link.url = url;
                }
            }
            NodeValue::Math(math)
                if math.dollar_math
                    && !math.display_math
                    && !is_valid_inline_math_expr(&math.literal) =>
            {
                let literal = format!("${}$", math.literal);
                data.value = NodeValue::Text(literal.into());
            }
            _ => {}
        }
    }

    // Every heading reserves an ID, including empty headings and levels 5 and 6.
    let mut toc = Vec::new();
    let mut anchorizer = Anchorizer::new();
    for node in root.descendants() {
        if let NodeValue::Heading(ref h) = node.data.borrow().value {
            // Match Comrak's untrimmed anchor input. Its 1.4 renderer omits
            // shortcodes here, while the visible TOC label includes their emoji.
            let anchor_text = node.collect_text();
            let mut id = anchorizer.anchorize(&anchor_text);
            // Comrak reserves footnote IDs before generating any heading IDs.
            while footnote_ids.contains(&id) {
                id = anchorizer.anchorize(&anchor_text);
            }
            if h.level <= 4 {
                let mut text = String::new();
                collect_plain_text(node, &mut text);
                let text = text.trim().to_owned();
                if !text.is_empty() && !id.is_empty() {
                    toc.push(TocItem {
                        level: h.level,
                        id,
                        text,
                    });
                    if toc.len() == MAX_TOC_HEADINGS {
                        break;
                    }
                }
            }
        }
    }

    let adapter = ClassedSyntectAdapter::new();
    let mut plugins = Plugins::default();
    plugins.render.codefence_syntax_highlighter = Some(&adapter);

    let mut raw_html = String::new();
    let _ = format_html_with_plugins(root, &options, &mut raw_html, &plugins);

    // Also rewrite raw HTML <img src="Z:/..."> and <a href="C:/..."> attributes
    let raw_html = rewrite_inline_html_urls(&raw_html, doc_path, &mut allowed_abs_assets);

    // Wrap top-level tables BEFORE sanitization (quote-aware, zero post-sanitizer HTML mutation)
    let wrapped_html = wrap_tables(&raw_html);

    // Sanitize HTML while keeping safe Markdown/GFM/syntect elements & attributes
    let safe_html = sanitize_html(&wrapped_html);
    let final_html = add_lazy_loading_to_imgs(&safe_html);

    (final_html, toc, allowed_abs_assets)
}

fn unc_share_root_lower(path: &Path) -> Option<String> {
    let cleaned = strip_verbatim(path);
    let s = cleaned.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    let rest = s.strip_prefix(r"\\")?;
    let mut parts = rest.split('\\').filter(|p| !p.is_empty());
    let server = parts.next()?;
    let share = parts.next()?;
    Some(format!(r"\\{server}\{share}"))
}

fn is_allowed_unc_asset(asset: &Path, doc_path: Option<&Path>) -> bool {
    let clean = strip_verbatim(asset);
    if !has_network_prefix(&clean) {
        return true;
    }
    let Some(asset_share) = unc_share_root_lower(&clean) else {
        return false;
    };
    doc_path
        .and_then(|d| unc_share_root_lower(&strip_verbatim(d)))
        .is_some_and(|doc_share| doc_share == asset_share)
}

pub fn normalize_abs_key(path: &Path) -> PathBuf {
    // Skip filesystem canonicalize on UNC and mapped network drives to avoid SMB auth / 45s offline stalls.
    let canonical = if has_network_prefix(path)
        || crate::config::is_potentially_remote_path(&path.to_string_lossy())
    {
        None
    } else {
        std::fs::canonicalize(path).ok()
    };
    resolved_abs_key(canonical.as_deref().unwrap_or(path))
}

/// Normalize an already resolved path without following links again.
pub(crate) fn resolved_abs_key(path: &Path) -> PathBuf {
    let cleaned = strip_verbatim(path);
    let normalized = lexical_abs_path(&cleaned).unwrap_or(cleaned);
    PathBuf::from(normalized.to_string_lossy().to_ascii_lowercase())
}

// Normalize only the path, before Comrak percent-encodes literal backslashes.
// Leave schemes, drives, rooted/UNC paths and already encoded bytes alone.
fn normalize_relative_destination(raw: &str) -> Option<String> {
    let end = raw.find(['?', '#']).unwrap_or(raw.len());
    let path = &raw[..end];
    if !path.contains('\\') || path.trim_start().starts_with(['/', '\\']) || path.contains(':') {
        return None;
    }
    let mut normalized = path.replace('\\', "/");
    normalized.push_str(&raw[end..]);
    Some(normalized)
}

fn has_network_prefix(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    matches!(
        crate::config::strip_verbatim_drive_prefix(&raw).as_bytes(),
        [b'\\' | b'/', b'\\' | b'/', ..]
    )
}

/// Detect Windows absolute paths (`Z:/...`, `C:\...`, `\\server\...`) or `file:///...` URIs
/// and rewrite them to `http://mdlocal.localhost/__mdview_abs__/...`, preserving any `#fragment`.
pub fn rewrite_local_abs_url(raw: &str) -> Option<(PathBuf, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:")
        || trimmed.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("data:"))
        || trimmed.starts_with('#')
    {
        return None;
    }

    let (local_path, fragment): (PathBuf, Option<String>) = if trimmed
        .as_bytes()
        .get(..7)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"file://"))
    {
        let after_scheme = &trimmed[7..];
        let (before_frag, frag) = split_uri_fragment(after_scheme);
        let before_query = before_frag.split('?').next().unwrap_or(before_frag);
        let decoded = percent_decode_str(before_query).decode_utf8().ok()?;
        let normalized = decoded.replace('/', "\\");
        if normalized.starts_with(r"\\") {
            // 4-slash UNC URI (`file:////server/share/...`) -> preserve UNC prefix.
            (PathBuf::from(normalized), frag)
        } else if let Some(local_rest) = normalized.strip_prefix('\\') {
            (PathBuf::from(local_rest), frag)
        } else if normalized
            .as_bytes()
            .get(..10)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"localhost\\"))
        {
            (PathBuf::from(&normalized[10..]), frag)
        } else {
            (
                PathBuf::from(format!(r"\\{}", normalized.trim_start_matches('\\'))),
                frag,
            )
        }
    } else if is_windows_drive_abs(trimmed) {
        let (path_part, frag) = split_bare_windows_fragment(trimmed);
        let decoded = percent_decode_str(path_part)
            .decode_utf8()
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| path_part.to_owned());
        (PathBuf::from(decoded.replace('/', "\\")), frag)
    } else if trimmed.starts_with(r"\\") {
        let (path_part, frag) = split_bare_windows_fragment(trimmed);
        let decoded = percent_decode_str(path_part)
            .decode_utf8()
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| path_part.to_owned());
        (PathBuf::from(decoded.replace('/', "\\")), frag)
    } else {
        return None;
    };

    let mut url = path_to_abs_protocol_url(&local_path)?;
    if let Some(frag) = fragment {
        url.push('#');
        for ch in frag.chars() {
            match ch {
                '"' => url.push_str("%22"),
                '\'' => url.push_str("%27"),
                '<' => url.push_str("%3C"),
                '>' => url.push_str("%3E"),
                _ => url.push(ch),
            }
        }
    }
    Some((local_path, url))
}

fn split_uri_fragment(s: &str) -> (&str, Option<String>) {
    match s.split_once('#') {
        Some((head, frag)) if !frag.is_empty() => (head, Some(frag.to_owned())),
        Some((head, _)) => (head, None),
        None => (s, None),
    }
}

fn split_bare_windows_fragment(s: &str) -> (&str, Option<String>) {
    // A literal '#' can be part of a real Windows filename. Never probe a network
    // path to disambiguate it. A slash after a fragment belongs to the fragment.
    let (before_fragment, fragment) = if s.contains('#') {
        let decoded = percent_decode_str(s).decode_utf8_lossy();
        let path = Path::new(&*decoded);
        if !has_network_prefix(path)
            && !crate::config::is_potentially_remote_path(&decoded)
            && path.exists()
        {
            (s, None)
        } else {
            // Skip `#` immediately followed by `/` or `\` ONLY when it looks like a directory name
            // (e.g. `C:/C#/notes.md`: no `?` before `#` and no `.` in the segment before `#`),
            // preserving URI fragments like `C:/guide.md?v=1#/intro` and `C:/guide.md#/intro`.
            let mut split = (s, None);
            for (hash_idx, _) in s.match_indices('#') {
                let before = &s[..hash_idx];
                let after = &s[hash_idx + 1..];
                let before_clean = before.strip_prefix(r"\\?\").unwrap_or(before);
                let last_seg = before_clean.rsplit(['/', '\\']).next().unwrap_or("");
                if after.starts_with(['/', '\\'])
                    && !before_clean.contains('?')
                    && !last_seg.contains('.')
                {
                    continue;
                }
                split = (before, (!after.is_empty()).then(|| after.to_owned()));
                break;
            }
            split
        }
    } else {
        (s, None)
    };

    // Leave the '?' in a verbatim path prefix alone.
    let tail = before_fragment.strip_prefix(r"\\?\").unwrap_or(before_fragment);
    let before_query = match tail.split_once('?') {
        Some((_, query)) => &before_fragment[..before_fragment.len() - query.len() - 1],
        None => before_fragment,
    };
    (before_query, fragment)
}

fn is_windows_drive_abs(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\')
}

fn lexical_abs_path(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // A drive root or a UNC server/share prefix has no parent.
                if !normalized.pop() {
                    return None;
                }
            }
            // Never let a nested drive prefix reset the path on push.
            Component::Normal(name) if name.as_encoded_bytes().contains(&b':') => return None,
            _ => normalized.push(component.as_os_str()),
        }
    }
    Some(normalized)
}

pub fn path_to_abs_protocol_url(path: &Path) -> Option<String> {
    let cleaned = lexical_abs_path(&strip_verbatim(path))?;
    let encode = |part: &std::ffi::OsStr| {
        utf8_percent_encode(&part.to_string_lossy(), PATH_SEG_SET).to_string()
    };
    let mut segments = Vec::new();
    let mut is_unc = false;
    for comp in cleaned.components() {
        match comp {
            Component::Prefix(prefix) => match prefix.kind() {
                Prefix::UNC(server, share) => {
                    is_unc = true;
                    for part in [server, share] {
                        if part.is_empty() || part == "." || part == ".." {
                            return None;
                        }
                        segments.push(encode(part));
                    }
                }
                Prefix::Disk(_) => segments.push(encode(prefix.as_os_str())),
                _ => return None,
            },
            Component::RootDir => {}
            Component::Normal(os) => segments.push(encode(os)),
            _ => return None,
        }
    }
    if segments.is_empty() {
        return None;
    }
    let kind = if is_unc {
        "__mdview_abs_unc__"
    } else {
        "__mdview_abs__"
    };
    Some(format!(
        "http://mdlocal.localhost/{}/{}",
        kind,
        segments.join("/")
    ))
}

fn strip_verbatim(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        if rest
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case(r"UNC\"))
        {
            return PathBuf::from(format!(r"\\{}", &rest[4..]));
        }
        if is_windows_drive_abs(rest) {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

#[derive(Default)]
struct TagAttributes {
    src: Option<std::ops::Range<usize>>,
    href: Option<std::ops::Range<usize>>,
    loading: bool,
    decoding: bool,
}

// Scan through complete attributes so quoted '>' and tag-like text in values
// never start or end a tag. All slice boundaries are ASCII delimiters.
fn scan_tag(tag: &str) -> Option<(&str, usize, TagAttributes)> {
    let bytes = tag.as_bytes();
    let name_start = if tag.starts_with("</") { 2 } else { 1 };
    let mut i = name_start;
    while !bytes.get(i)?.is_ascii_whitespace() && !matches!(bytes[i], b'/' | b'>') {
        i += 1;
    }
    let name = &tag[name_start..i];
    let mut attrs = TagAttributes::default();
    let mut seen_src = false;
    let mut seen_href = false;
    loop {
        while bytes.get(i)?.is_ascii_whitespace() || bytes[i] == b'/' {
            i += 1;
        }
        if bytes[i] == b'>' {
            return Some((name, i + 1, attrs));
        }
        let start = i;
        while !bytes.get(i)?.is_ascii_whitespace() && !matches!(bytes[i], b'=' | b'/' | b'>') {
            i += 1;
        }
        let key = &tag[start..i];
        attrs.loading |= key.eq_ignore_ascii_case("loading");
        attrs.decoding |= key.eq_ignore_ascii_case("decoding");
        let src = !seen_src && key.eq_ignore_ascii_case("src");
        seen_src |= src;
        let href = !seen_href && key.eq_ignore_ascii_case("href");
        seen_href |= href;
        while bytes.get(i)?.is_ascii_whitespace() {
            i += 1;
        }
        if bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while bytes.get(i)?.is_ascii_whitespace() {
            i += 1;
        }
        if let quote @ (b'"' | b'\'') = bytes[i] {
            i += 1;
            let end = i + tag[i..].find(quote as char)?;
            if src {
                attrs.src = Some(i..end);
            } else if href {
                attrs.href = Some(i..end);
            }
            i = end + 1;
        } else {
            let val_start = i;
            while !bytes.get(i)?.is_ascii_whitespace() && bytes[i] != b'>' {
                i += 1;
            }
            if src {
                attrs.src = Some(val_start..i);
            } else if href {
                attrs.href = Some(val_start..i);
            }
        }
    }
}

/// Single-pass HTML entity decoder (named basics + numeric/hex references) without double-decoding.
fn decode_basic_html_entities(raw: &str) -> Cow<'_, str> {
    if !raw.contains('&') {
        return Cow::Borrowed(raw);
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            // Bound ';' search to the max supported entity length (12 chars) to prevent O(n^2) scans.
            let window_end = bytes.len().min(i + 14);
            if let Some(semi_rel) = bytes[i + 1..window_end].iter().position(|&b| b == b';') {
                if semi_rel > 0 && semi_rel <= 12 {
                    let ent = &raw[i + 1..i + 1 + semi_rel];
                    let decoded = match ent {
                        "amp" => Some('&'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        _ if ent.starts_with('#') => {
                            let num = &ent[1..];
                            let code = if let Some(hex) =
                                num.strip_prefix('x').or_else(|| num.strip_prefix('X'))
                            {
                                u32::from_str_radix(hex, 16).ok()
                            } else {
                                num.parse::<u32>().ok()
                            };
                            code.and_then(|c| if c == 0 { None } else { char::from_u32(c) })
                        }
                        _ => None,
                    };
                    if let Some(ch) = decoded {
                        out.push(ch);
                        i += semi_rel + 2;
                        continue;
                    }
                }
            }
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    Cow::Owned(out)
}

fn escape_html_attr(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

// URL rewriting and table wrapping must agree on which tags are outside comments
// and raw text. Scan closing tags with the same quote and name rules as opening tags.
fn scan_html_tags(
    html: &str,
    mut visit: impl FnMut(&str, bool, std::ops::Range<usize>, TagAttributes),
) {
    let mut cursor = 0;
    let mut raw_text: Option<&str> = None;
    while let Some(offset) = html[cursor..].find('<') {
        let start = cursor + offset;
        cursor = start + 1;
        let rest = &html[cursor..];
        if let Some(raw) = raw_text {
            let Some(close) = rest.strip_prefix('/') else {
                continue;
            };
            if !close.get(..raw.len()).is_some_and(|s| s.eq_ignore_ascii_case(raw))
                || !close.as_bytes().get(raw.len())
                    .is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'))
            {
                continue;
            }
            let Some((_, len, _)) = scan_tag(&html[start..]) else {
                break;
            };
            raw_text = None;
            cursor = start + len;
            continue;
        }
        if let Some(comment) = rest.strip_prefix("!--") {
            let len = if comment.starts_with('>') {
                1
            } else if comment.starts_with("->") {
                2
            } else if let Some(end) = comment.find("-->") {
                end + 3
            } else {
                break;
            };
            cursor += 3 + len;
            continue;
        }
        let closing = rest.starts_with('/');
        if !rest.strip_prefix('/').unwrap_or(rest).as_bytes().first().is_some_and(u8::is_ascii_alphabetic) {
            continue;
        }
        let Some((name, len, attrs)) = scan_tag(&html[start..]) else {
            break;
        };
        cursor = start + len;
        if !closing {
            if name.eq_ignore_ascii_case("plaintext") {
                break;
            }
            if [
                "script", "style", "title", "textarea", "iframe", "xmp", "noembed", "noframes",
                "noscript",
            ]
            .iter()
            .any(|tag| name.eq_ignore_ascii_case(tag))
            {
                raw_text = Some(name);
                continue;
            }
        }
        visit(name, closing, start..cursor, attrs);
    }
}

fn map_html_tags(
    html: &str,
    mut write_tag: impl FnMut(&str, &str, TagAttributes, &mut String),
) -> String {
    let mut out = String::with_capacity(html.len());
    let mut copied = 0;
    scan_html_tags(html, |name, closing, range, attrs| {
        if !closing && (name.eq_ignore_ascii_case("img") || name.eq_ignore_ascii_case("a")) {
            out.push_str(&html[copied..range.start]);
            copied = range.end;
            write_tag(name, &html[range], attrs, &mut out);
        }
    });
    out.push_str(&html[copied..]);
    out
}

fn rewrite_inline_html_urls(
    html: &str,
    doc_path: Option<&Path>,
    allowed: &mut HashSet<PathBuf>,
) -> String {
    map_html_tags(html, |name, tag, attrs, out| {
        let image = name.eq_ignore_ascii_case("img");
        let Some(range) = (if image { attrs.src } else { attrs.href }) else {
            out.push_str(tag);
            return;
        };
        let raw = &tag[range.clone()];
        out.push_str(&tag[..range.start]);
        if let Some((path, rewritten)) = rewrite_local_abs_url(&decode_basic_html_entities(raw)) {
            if image && !is_allowed_unc_asset(&path, doc_path) {
                if !tag[..range.start].ends_with(['"', '\'']) {
                    out.push_str("\"\"");
                }
            } else {
                if image {
                    allowed.insert(normalize_abs_key(&path));
                }
                out.push_str(&escape_html_attr(&rewritten));
            }
        } else if let Some(url) = normalize_relative_destination(raw) {
            // Only literal separators changed. Preserve the attribute's original escaping.
            out.push_str(&url);
        } else {
            out.push_str(raw);
        }
        out.push_str(&tag[range.end..]);
    })
}

fn add_lazy_loading_to_imgs(html: &str) -> String {
    map_html_tags(html, |name, tag, attrs, out| {
        if !name.eq_ignore_ascii_case("img") {
            out.push_str(tag);
            return;
        }
        out.push_str(&tag[..4]);
        if !attrs.loading {
            out.push_str(" loading=\"lazy\"");
        }
        if !attrs.decoding {
            out.push_str(" decoding=\"async\"");
        }
        out.push_str(&tag[4..]);
    })
}

fn collect_plain_text<'a>(node: &'a comrak::nodes::AstNode<'a>, out: &mut String) {
    const MAX_DEPTH: usize = 64;
    let mut stack = vec![(node, 0)];
    while let Some((node, depth)) = stack.pop() {
        // Keep at most one pending sibling per level, even for very wide headings.
        if depth > 0
            && let Some(next) = node.next_sibling()
        {
            stack.push((next, depth));
        }
        match &node.data.borrow().value {
            NodeValue::Text(t) => out.push_str(t),
            NodeValue::Code(c) => out.push_str(&c.literal),
            NodeValue::Math(m) => out.push_str(&m.literal),
            NodeValue::ShortCode(sc) => out.push_str(&sc.emoji),
            NodeValue::SoftBreak | NodeValue::LineBreak => out.push(' '),
            _ if depth < MAX_DEPTH => {
                if let Some(child) = node.first_child() {
                    stack.push((child, depth + 1));
                }
            }
            _ => {}
        }
    }
}

fn sanitize_html(html: &str) -> String {
    let mut builder = ammonia::Builder::default();
    builder.add_tags([
        "input",
        "details",
        "summary",
        "kbd",
        "mark",
        "section",
        "figure",
        "figcaption",
        "picture",
        "source",
        "svg",
        "path",
        "span",
        "div",
        "sup",
        "sub",
    ]);

    let mut generic_attrs: HashSet<&str> = HashSet::new();
    generic_attrs.insert("id");
    generic_attrs.insert("class");
    generic_attrs.insert("align");
    generic_attrs.insert("title");
    generic_attrs.insert("dir");
    generic_attrs.insert("lang");
    builder.add_generic_attributes(generic_attrs);

    builder.add_tag_attributes("input", ["type", "checked", "disabled"]);
    builder.add_tag_attributes("details", ["open"]);
    builder.add_tag_attributes(
        "img",
        ["src", "alt", "width", "height", "loading", "decoding"],
    );
    builder.add_tag_attributes(
        "a",
        [
            "href",
            "name",
            "aria-hidden",
            "data-footnote-ref",
            "data-footnote-backref",
        ],
    );
    builder.add_tag_attributes("th", ["colspan", "rowspan", "align"]);
    builder.add_tag_attributes("td", ["colspan", "rowspan", "align"]);
    builder.add_tag_attributes("ol", ["start", "type"]);
    builder.add_tag_attributes("pre", ["lang"]);
    builder.add_tag_attributes("code", ["data-meta", "data-math-style"]);
    builder.add_tag_attributes("span", ["data-math-style"]);
    builder.add_tag_attributes("div", ["data-math-style"]);
    builder.add_tag_attributes("source", ["srcset", "media", "type"]);
    builder.add_tag_attributes("svg", ["viewBox", "width", "height", "fill", "aria-hidden"]);
    builder.add_tag_attributes("path", ["d", "fill-rule", "clip-rule"]);

    // Restrict `class` tokens to safe Markdown/GFM/syntect classes so untrusted documents
    // cannot hijack app chrome classes (e.g. `drop-overlay`, `ctx-menu`, `find-bar`, `toast`).
    // Restrict `<input>` strictly to disabled GFM checkboxes (never file/text/password controls).
    builder.set_tag_attribute_value("input", "type", "checkbox");
    builder.set_tag_attribute_value("input", "disabled", "");
    builder.attribute_filter(|element, attribute, value| {
        if element == "input" && attribute == "type" {
            return if value.eq_ignore_ascii_case("checkbox") {
                Some(Cow::Borrowed("checkbox"))
            } else {
                None
            };
        }
        if attribute != "class" {
            return Some(Cow::Borrowed(value));
        }
        let safe: Vec<&str> = value
            .split_ascii_whitespace()
            .filter(|tok| is_safe_markdown_class(tok))
            .collect();
        if safe.is_empty() {
            None
        } else {
            Some(Cow::Owned(safe.join(" ")))
        }
    });

    builder.add_url_schemes(["http", "https", "mailto", "data"]);
    builder.url_relative(ammonia::UrlRelative::PassThrough);
    builder.link_rel(Some("noopener noreferrer"));

    builder.clean(html).to_string()
}

/// Wrap top-level `<table>...</table>` in `<div class="table-wrap">` using quote-aware tag scanning
/// (never mutating inside HTML attribute values, comments, or raw-text tags).
fn wrap_tables(html: &str) -> String {
    let mut out = String::with_capacity(html.len() + 64);
    let mut copied = 0;
    let mut depth: usize = 0;
    scan_html_tags(html, |name, closing, range, _| {
        if !name.eq_ignore_ascii_case("table") {
            return;
        }
        if !closing {
            if depth == 0 {
                out.push_str(&html[copied..range.start]);
                out.push_str("<div class=\"table-wrap\">");
                copied = range.start;
            }
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
            if depth == 0 {
                out.push_str(&html[copied..range.end]);
                out.push_str("</div>");
                copied = range.end;
            }
        }
    });
    out.push_str(&html[copied..]);
    if depth > 0 {
        out.push_str("</div>");
    }
    out
}

fn is_safe_markdown_class(token: &str) -> bool {
    token.starts_with("sy-")
        || token.starts_with("markdown-alert")
        || token.starts_with("octicon")
        || token.starts_with("task-list-item")
        || token.starts_with("footnote")
        || token.starts_with("language-")
        || token.starts_with("align-")
        || token.starts_with("source-")
        || matches!(token, "contains-task-list" | "anchor" | "footnotes" | "table-wrap")
}

fn is_shell_var_or_path(trimmed: &str) -> bool {
    let bytes = trimmed.as_bytes();
    // Reject shell/PHP variable & path patterns:
    // - "$HOME/bin:$PATH" -> inner "HOME/bin:"
    // - "$HOME/$USER" -> inner "HOME/"
    // - "${HOME}/${USER}" -> inner "{HOME}/"
    // - "$MY_VAR$", "$foo_bar$", "$user_id,$post_id" -> inner "user_id,"
    // - "$HOME-$USER" -> inner "HOME-"
    if trimmed.ends_with([':', '/', ',']) || (trimmed.ends_with('-') && !trimmed.ends_with("^-")) {
        return true;
    }
    if trimmed.starts_with('{') && (trimmed.contains("}/") || trimmed.contains("}\\")) {
        return true;
    }
    // Pure identifier containing underscore (e.g. MY_VAR, foo_bar, user_id) when base before '_' is > 2 chars
    // (allows real math subscripts like x_i, T_0, a_1, v_max)
    if bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_') && trimmed.contains('_') {
        if let Some((head, _)) = trimmed.split_once('_') {
            if head.len() >= 2 && head.chars().all(|c| c.is_ascii_uppercase()) {
                return true;
            }
            if head.len() >= 3 {
                return true;
            }
        }
    }
    // Check leading ALL_CAPS environment variable followed by '/' or ':' or '\\'
    if bytes.len() >= 3 && bytes[0].is_ascii_uppercase() {
        let mut i = 0;
        while i < bytes.len()
            && (bytes[i].is_ascii_uppercase() || bytes[i].is_ascii_digit() || bytes[i] == b'_')
        {
            i += 1;
        }
        if i >= 2 && matches!(bytes.get(i), Some(b'/' | b':' | b'\\')) {
            // AB\cdot CD and AB\frac{x}{y} have a TeX operand. A bare
            // backslash followed by letters is also a Windows path separator.
            if bytes[i] == b'\\' {
                let command = &trimmed[i + 1..];
                let tail = command.trim_start_matches(|c: char| c.is_ascii_alphabetic());
                if tail.len() < command.len() && tail.starts_with([' ', '{', '(', '^', '_']) {
                    return false;
                }
            }
            // A ratio of two line segments such as AB/CD is common in geometry.
            if i == 2
                && bytes.len() == 5
                && bytes[i] == b'/'
                && bytes[..i].iter().chain(&bytes[i + 1..]).all(u8::is_ascii_uppercase)
            {
                return false;
            }
            return true;
        }
    }
    false
}

fn contains_unescaped_dollar(s: &str) -> bool {
    let bytes = s.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'$' {
            let mut bs = 0usize;
            let mut k = idx;
            while k > 0 && bytes[k - 1] == b'\\' {
                bs += 1;
                k -= 1;
            }
            if bs % 2 == 0 {
                return true;
            }
        }
    }
    false
}

fn is_math_variable(ch: char) -> bool {
    ch.is_ascii_alphabetic()
        || (ch.is_alphabetic() && matches!(ch, '\u{0370}'..='\u{03ff}' | '\u{1d400}'..='\u{1d7cb}'))
}

fn is_coeff_var_term(s: &str) -> bool {
    // A number followed by a short product of variables, optionally grouped.
    let mut tail = s.trim_start_matches(|c: char| c.is_ascii_digit());
    if tail.len() == s.len() {
        return false;
    }
    if let Some(fraction) = tail.strip_prefix('.') {
        tail = fraction.trim_start_matches(|c: char| c.is_ascii_digit());
        if tail.len() == fraction.len() {
            return false;
        }
    }
    let parenthesized = tail.starts_with('(') && tail.ends_with(')');
    if let Some(inner) = tail.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        tail = inner;
    }
    let mut chars = tail.chars();
    let Some(ch) = chars.next() else {
        return false;
    };
    if !chars.as_str().is_empty() {
        return tail.chars().take(5).count() <= 4
            && tail.chars().all(is_math_variable)
            && (parenthesized
                || !matches!(
                    tail.to_ascii_lowercase().as_str(),
                    "usd" | "krw"
                        | "eur"
                        | "jpy"
                        | "gbp"
                        | "cad"
                        | "aud"
                        | "cny"
                        | "btc"
                        | "eth"
                        | "kb"
                        | "mb"
                        | "gb"
                        | "tb"
                        | "pb"
                        | "mm"
                        | "cm"
                        | "km"
                        | "kg"
                        | "mg"
                        | "ml"
                        | "ms"
                        | "us"
                        | "ns"
                        | "px"
                        | "em"
                        | "pt"
                        | "vh"
                        | "vw"
                        | "am"
                        | "pm"
                        | "st"
                        | "nd"
                        | "rd"
                        | "th"
                        | "hr"
                        | "hz"
                        | "min"
                        | "sec"
                        | "fps"
                        | "mhz"
                        | "ghz"
                        | "rem"
                        | "dpi"
                ));
    }
    // Exclude common abbreviated currency amounts such as 100k and 50m (unless grouped like 2(m)).
    (is_math_variable(ch) || ch == '∞')
        && (parenthesized || !matches!(ch.to_ascii_lowercase(), 'k' | 'm' | 'b' | 't'))
}

fn is_valid_inline_math_expr(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 240 {
        return false;
    }
    if raw.starts_with(char::is_whitespace) || raw.ends_with(char::is_whitespace) {
        return false;
    }
    if raw.contains('\n') || raw.contains('\r') {
        return false;
    }
    // Reject literals containing an unescaped `$` (e.g. Comrak pairing across `$100 and $E = mc^2$`)
    // or ending in a dangling binary operator / opening delimiter (e.g. `$5+$10` -> `"5+"`),
    // while allowing standard superscript operators like `$A^*$`, `$\mathbb{R}^+$`, `$0^-$`.
    let ends_sup_op = trimmed.ends_with("^+")
        || trimmed.ends_with("^-")
        || trimmed.ends_with("^*")
        || trimmed.ends_with("^{+}")
        || trimmed.ends_with("^{-}")
        || trimmed.ends_with("^{*}");
    if contains_unescaped_dollar(trimmed)
        || (!ends_sup_op && trimmed.ends_with(['+', '-', '*', '/', '=', '(', '[']))
    {
        return false;
    }
    // A pair of explicit groups distinguishes {x}/{y} from shell substitution.
    if let Some((lhs, rhs)) = trimmed
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .and_then(|s| s.split_once("}/{"))
        && [lhs, rhs]
            .iter()
            .all(|s| !s.is_empty() && s.chars().all(|c| is_math_variable(c) || c.is_ascii_digit()))
    {
        return true;
    }
    if is_shell_var_or_path(trimmed) {
        return false;
    }
    // Reject strings containing Hangul/CJK unless inside explicit LaTeX \text{...}
    let has_cjk = trimmed
        .chars()
        .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c) || ('\u{3131}'..='\u{318E}').contains(&c));
    if has_cjk && !trimmed.contains(r"\text") && !trimmed.contains(r"\mathrm") {
        return false;
    }
    let has_strong_math_symbol = trimmed.contains('\\')
        || trimmed.chars().any(|c| {
            matches!(
                c,
                '=' | '+' | '*' | '^' | '_' | '<' | '>' | '±' | '×' | '÷' | '≤' | '≥' | '≠' | '≈' | '∞' | '∑' | '∫' | '√' | 'π' | 'α' | 'β' | 'γ' | 'θ' | 'λ' | 'σ'
            )
        });
    // Reject currency ranges/amounts (e.g. "100~", "123원", "10.50", "50,000", "50 (USD)")
    // while allowing valid arithmetic & algebra like "$2-1$", "$2x$", "$2x-1$", "$2×3$", "$2≤3$", "$2π$", "$1/2$".
    let coeff_var = is_coeff_var_term(trimmed);
    if trimmed.starts_with(|c: char| c.is_ascii_digit())
        && !has_strong_math_symbol
        && !coeff_var
    {
        let simple_arith = (trimmed.contains('/') || trimmed.contains('-'))
            && !trimmed.ends_with('-')
            && !trimmed.contains(',')
            && trimmed.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '.' | '(' | ')' | ' ')
            });
        let simple_factorial = trimmed.ends_with('!')
            && trimmed.len() >= 2
            && trimmed[..trimmed.len() - 1]
                .chars()
                .all(|c| c.is_ascii_digit());
        if !simple_arith && !simple_factorial {
            return false;
        }
    }
    // Require either a LaTeX backslash command, clear math operator/script, algebraic term, or standard math syntax.
    // Note: standalone '/' or '{'/'}' without math context are excluded to avoid shell paths.
    if has_strong_math_symbol || trimmed.contains('-') || coeff_var {
        return true;
    }
    // Absolute value / norm bars: $|x|$, $|0|$, $||v||$
    if trimmed.starts_with('|') && trimmed.ends_with('|') {
        return !trimmed.trim_matches('|').trim().is_empty();
    }
    // Factorial ($n!$, $5!$) or prime derivative ($x'$, $y''$)
    if let Some(base) = trimmed.strip_suffix('!') {
        let is_single_var = base.len() == 1 && base.as_bytes()[0].is_ascii_alphabetic();
        let is_digits = !base.is_empty()
            && base.len() <= 6
            && base.bytes().all(|b| b.is_ascii_digit());
        if is_single_var || is_digits {
            return true;
        }
    }
    if let Some(base) = trimmed.strip_suffix('\'') {
        let core = base.trim_end_matches('\'');
        if core.len() == 1 && core.as_bytes()[0].is_ascii_alphabetic() {
            return true;
        }
    }
    // Tuples / intervals like $(x, y)$, $[0, 1]$, $(a, b]$, $[a, b)$
    if trimmed.len() >= 5
        && matches!(trimmed.as_bytes()[0], b'(' | b'[')
        && matches!(trimmed.as_bytes()[trimmed.len() - 1], b')' | b']')
    {
        let inner = &trimmed[1..trimmed.len() - 1];
        if inner.contains(',') && inner.split(',').all(|item| !item.trim().is_empty()) {
            return true;
        }
    }
    // Function call notation like f(x), f'(x), g(x, y), argmax(x)
    if let Some((fname, rest)) = trimmed.split_once('(') {
        let fname_clean = fname.trim_end_matches('\'');
        if rest.ends_with(')')
            && !fname_clean.is_empty()
            && fname_clean.len() <= 8
            && fname_clean.chars().all(|c| c.is_ascii_alphabetic())
        {
            return true;
        }
    }
    // Simple fraction like a/b, 1/2, or x / y (short tokens, no path/colon)
    if let Some((lhs_raw, rhs_raw)) = trimmed.split_once('/') {
        let lhs = lhs_raw.trim();
        let rhs = rhs_raw.trim();
        if !lhs.is_empty()
            && !rhs.is_empty()
            && !rhs.contains('/')
            && !trimmed.contains(':')
            && lhs.len() <= 4
            && rhs.len() <= 4
            && lhs.chars().all(|c| c.is_ascii_alphanumeric())
            && rhs.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return true;
        }
    }
    let mut chars = trimmed.chars();
    chars.next().is_some_and(is_math_variable) && chars.next().is_none()
}

pub fn format_bytes(bytes: usize) -> String {
    let mut s = String::new();
    if bytes < 1024 {
        let _ = write!(s, "{} B", bytes);
    } else if bytes < 1024 * 1024 {
        let _ = write!(s, "{:.1} KB", bytes as f64 / 1024.0);
    } else {
        let _ = write!(s, "{:.2} MB", bytes as f64 / (1024.0 * 1024.0));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_rejects_files_over_the_text_limit() {
        let path = std::env::temp_dir().join(format!("mdview-size-{}.md", std::process::id()));
        let file = std::fs::File::create_new(&path).unwrap();
        file.set_len(TEXT_FILE_MAX_BYTES as u64).unwrap();
        let at_limit = read_text_file(&path).map(|bytes| bytes.len());
        file.set_len(TEXT_FILE_MAX_BYTES as u64 + 1).unwrap();
        drop(file);
        let result = render_markdown_file(&path);
        std::fs::remove_file(path).unwrap();
        assert_eq!(at_limit.unwrap(), TEXT_FILE_MAX_BYTES);
        assert!(result.unwrap_err().contains("10 MB"));
    }

    #[test]
    fn bom_is_consumed_exactly_once() {
        let (text, encoding) = decode_text(b"\xef\xbb\xbfok\xff");
        assert_eq!(text, "ok\u{fffd}");
        assert_eq!(encoding, "UTF-8 (lossy)");
        assert_eq!(decode_text(b"\xff\xfe\xff\xfeA\0").0, "\u{feff}A");
        assert_eq!(decode_text(b"\xfe\xff\xfe\xff\0A").0, "\u{feff}A");
    }

    #[test]
    fn toc_caps_entries_without_truncating_the_document() {
        let mut md = String::from("##### hidden\n\n#\n\n");
        for i in 1..=MAX_TOC_HEADINGS + 1 {
            writeln!(md, "## Section {i}").unwrap();
        }
        let (html, toc, _) = render_markdown_str(&md);
        assert_eq!(toc.len(), 2000);
        assert_eq!(toc[0].text, "Section 1");
        assert_eq!(toc.last().unwrap().text, "Section 2000");
        assert!(html.contains("Section 2001"));
    }

    #[test]
    fn scalar_before_a_heading_or_list_is_markdown() {
        for body in ["# Heading", "- item", "# Heading\n- item"] {
            let md = format!("---\nNote: prose\n{body}\n---\n");
            assert!(!has_yaml_front_matter(&md));
            let (html, _, _) = render_markdown_str(&md);
            assert!(html.contains("Note: prose"), "{html}");
        }
        assert!(has_yaml_front_matter(
            "---\ntitle: Hidden\ntags: # list\n- a\n- b\n---\n"
        ));
        assert!(has_yaml_front_matter(
            "---\ntext: |\n  # content\n  - item\n---\n"
        ));
    }

    #[test]
    fn relative_windows_destinations_use_url_separators() {
        let md = r#"[guide](..\docs\guide.md#top) ![icon](assets\icons\x.svg#view)

[ref][dest]

[dest]: sub\dir\file.md

<a href="manual\sub\guide.md">raw</a> <img src='pics\R&amp;D\one.png'>

[literal](a%5Cb.md)"#;
        let (html, _, allowed) = render_markdown_str(md);
        for url in [
            "../docs/guide.md#top",
            "assets/icons/x.svg#view",
            "sub/dir/file.md",
            "manual/sub/guide.md",
            "pics/R&amp;D/one.png",
            "a%5Cb.md",
        ] {
            assert!(html.contains(url), "missing {url} in {html}");
        }
        assert!(allowed.is_empty());
        for raw in [
            r"HTTP://host\a",
            r"https://host\a",
            r"mailto:user\name",
            r"data:image/png,a\b",
            r"C:\a\b",
            r"C:dir\file",
            r"\\server\share\a",
            r"//server/share\a",
            r"#id\name",
        ] {
            assert!(normalize_relative_destination(raw).is_none(), "{raw}");
        }
        assert_eq!(
            normalize_relative_destination(r"doc\one.md?x=a\b#c\d").as_deref(),
            Some(r"doc/one.md?x=a\b#c\d")
        );
    }

    #[test]
    fn inline_math_distinguishes_products_and_grouped_fractions_from_shell_paths() {
        for math in [
            r"$2xy$",
            r"$3.5xyz$",
            r"$2(xy)$",
            r"$2(st)$",
            r"${x}/{y}$",
            r"$AB\cdot CD$",
        ] {
            let (html, _, _) = render_markdown_str(math);
            assert!(
                html.contains(r#"data-math-style="inline""#),
                "{math}: {html}"
            );
        }
        for text in [
            r"$HOME\bin$",
            r"$HOME\bin:$PATH",
            r"$MY_VAR\dir\name$",
            r"${HOME}/bin$",
            "$100USD$",
            "$50mb$",
            "$20px$",
        ] {
            let (html, _, _) = render_markdown_str(text);
            assert!(!html.contains("data-math-style"), "{text}: {html}");
        }
    }

    #[test]
    fn toc_reserves_ids_for_all_heading_levels() {
        let (html, toc, _) =
            render_markdown_str("##### Repeat\n\n## Repeat\n\n###### Repeat\n\n# Repeat");
        assert_eq!(toc.len(), 2);
        assert_eq!(toc[0].id, "repeat-1");
        assert_eq!(toc[1].id, "repeat-3");
        for item in toc {
            assert!(html.contains(&format!("<h{} id=\"{}\"", item.level, item.id)));
        }
    }

    #[test]
    fn mixed_encoding_footnotes_keep_matching_ids_and_href_punctuation() {
        let (html, _, _) =
            render_markdown_str("notes [^주:1] and [^é+1]\n\n[^주:1]: First\n\n[^é+1]: Second\n");
        for label in ["%EC%A3%BC:1", "%C3%A9+1"] {
            for prefix in ["fn", "fnref"] {
                let id = format!("{prefix}-{label}");
                assert!(html.contains(&format!("id=\"{id}\"")), "{html}");
                assert!(html.contains(&format!("href=\"#{id}\"")), "{html}");
            }
        }
    }

    #[test]
    fn footnote_ids_are_reserved_before_headings_and_repeated_references() {
        let (html, toc, _) = render_markdown_str(
            "# fn-1\n\n# fnref-1\n\n## fnref-1-2\n\nA[^1] and B[^1].\n\n[^1]: Note",
        );
        assert_eq!(
            toc.iter().map(|it| it.id.as_str()).collect::<Vec<_>>(),
            ["fn-1-1", "fnref-1-1", "fnref-1-2-1"]
        );
        for item in toc {
            assert!(html.contains(&format!("<h{} id=\"{}\"", item.level, item.id)), "{html}");
        }
    }

    #[test]
    fn only_accepted_syntax_highlighting_consumes_the_fence_budget() {
        use std::sync::atomic::Ordering::Relaxed;
        let adapter = ClassedSyntectAdapter::new();
        let remaining = 12;
        let used = DOC_FENCE_HIGHLIGHT_BUDGET - remaining;
        adapter.highlighted_bytes.store(used, Relaxed);
        for (lang, code) in [("", "plain"), ("unknown-mdview-xyz", "unknown"), ("rs", "fn too_long() {}")] {
            let mut html = String::new();
            adapter.write_highlighted(&mut html, &SyntaxHighlightMeta::new(lang, "", code)).unwrap();
            assert_eq!(html, code);
            assert_eq!(adapter.highlighted_bytes.load(Relaxed), used);
        }
        let mut html = String::new();
        let code = "fn main() {}";
        adapter.write_highlighted(&mut html, &SyntaxHighlightMeta::new("rust", "", code)).unwrap();
        assert!(html.contains("sy-"), "{html}");
        assert_eq!(adapter.highlighted_bytes.load(Relaxed), DOC_FENCE_HIGHLIGHT_BUDGET);
    }

    #[test]
    fn shortcode_labels_link_to_comrak_ids() {
        let (html, toc, _) =
            render_markdown_str("# :rabbit: *Hello* :one:\n\n## :rabbit: Hello :one:");
        assert_eq!(toc.len(), 2);
        assert!(toc[0].text.starts_with("🐰 Hello "));
        for item in toc {
            assert!(html.contains(&format!("<h{} id=\"{}\"", item.level, item.id)));
        }
    }

    #[test]
    fn heading_depth_limit_keeps_following_siblings_in_order() {
        let arena = Arena::new();
        let root = arena.alloc(NodeValue::Paragraph.into());
        root.append(arena.alloc(NodeValue::Text("before".into()).into()));
        let mut parent = &*root;
        for _ in 0..1_000 {
            let child = arena.alloc(NodeValue::Emph(Default::default()).into());
            parent.append(child);
            parent = child;
        }
        parent.append(arena.alloc(NodeValue::Text("too deep".into()).into()));
        root.append(arena.alloc(NodeValue::Text("after".into()).into()));
        let mut text = String::new();
        collect_plain_text(root, &mut text);
        assert_eq!(text, "beforeafter");
    }

    #[test]
    fn leading_rule_does_not_swallow_the_first_section() {
        let md = "---\n\n# Introduction\n\nFirst paragraph.\n\n---\n\n## More";
        let (html, toc, _) = render_markdown_str(md);
        assert_eq!(html.matches("<hr").count(), 2);
        assert!(html.contains("First paragraph."));
        assert_eq!(toc.len(), 2);
        assert!(!has_yaml_front_matter("---\n# Title\n\nNote: prose\n---\n"));
        assert!(!has_yaml_front_matter("---\nhttps://example.org\n---\n"));
        assert!(!has_yaml_front_matter(
            "---\ntitle: text\nordinary prose\n---\n"
        ));
        assert!(!has_yaml_front_matter("---\ntitle: missing end"));
        for newline in ["\n", "\r\n"] {
            let md =
                "---\ntitle: Hidden\ntags:\n  - example\n---\n# Visible".replace('\n', newline);
            let (html, toc, _) = render_markdown_str(&md);
            assert!(!html.contains("Hidden"));
            assert_eq!(toc[0].text, "Visible");
        }
    }

    #[test]
    fn prose_src_is_not_an_image_or_an_allowed_asset() {
        let prose = r#"Example src="C:/a.png" and src='C:/b.png'"#;
        let (html, _, allowed) = render_markdown_str(prose);
        assert!(html.contains(prose));
        assert!(allowed.is_empty());

        let other = r#"<img-extra src="C:/c.png"><div title="<img src='C:/d.png'>"></div>
<!-- > <img src="C:/e.png"> --><script>"<img src='C:/f.png'>"</script>"#;
        let mut allowed = HashSet::new();
        assert_eq!(rewrite_inline_html_urls(other, None, &mut allowed), other);
        assert_eq!(add_lazy_loading_to_imgs(other), other);
        assert!(allowed.is_empty());
    }

    #[test]
    fn html_scanners_skip_raw_end_tag_attributes_and_recover_from_short_comments() {
        for prefix in [
            "<!-->",
            "<!--->",
            r#"<script>ignored</script data-x="> <img src='C:/fake.png'><table>">"#,
            r#"<style>ignored</STYLE data-x='> <img src="C:/fake.png"><table>'>"#,
        ] {
            let input = format!(r#"{prefix}<img src="C:/ok.png"><table></table-cell></table>after"#);
            let mut allowed = HashSet::new();
            let urls = rewrite_inline_html_urls(&input, None, &mut allowed);
            assert!(urls.starts_with(prefix), "{urls}");
            assert!(urls.contains("__mdview_abs__/C%3A/ok.png"), "{urls}");
            assert_eq!(allowed.len(), 1);
            let lazy = add_lazy_loading_to_imgs(&input);
            assert!(lazy.starts_with(prefix));
            assert_eq!(lazy.matches("loading=\"lazy\"").count(), 1);
            let wrapped = wrap_tables(&input);
            assert!(wrapped.starts_with(prefix), "{wrapped}");
            assert!(wrapped.ends_with(r#"<div class="table-wrap"><table></table-cell></table></div>after"#));
        }
    }

    #[test]
    fn blocked_unquoted_unc_image_does_not_swallow_next_attribute() {
        let mut allowed = HashSet::new();
        let rewritten = rewrite_inline_html_urls(
            r#"<img src=file://other/share/p.png alt="text"><img src='\\other\share\p.png' alt=x>"#,
            None,
            &mut allowed,
        );
        assert_eq!(rewritten, r#"<img src="" alt="text"><img src='' alt=x>"#);
        assert!(allowed.is_empty());
    }

    #[test]
    fn img_attributes_respect_quotes_case_and_existing_defaults() {
        let input = r#"<IMG alt='a > src="C:/not.png"' data-src="C:/other.png" SRC = 'C:/a.png' LoAdInG = "eager">"#;
        let mut allowed = HashSet::new();
        let rewritten = rewrite_inline_html_urls(input, None, &mut allowed);
        assert_eq!(allowed.len(), 1);
        assert_eq!(
            rewritten,
            input.replace(
                "C:/a.png",
                "http://mdlocal.localhost/__mdview_abs__/C%3A/a.png"
            )
        );
        let lazy = add_lazy_loading_to_imgs(&rewritten);
        assert!(!lazy.contains("loading=\"lazy\""));
        assert!(lazy.contains("decoding=\"async\""));
        assert_eq!(add_lazy_loading_to_imgs(&lazy), lazy);
        assert_eq!(
            add_lazy_loading_to_imgs("<img\nDECODING = 'sync'/>"),
            "<img loading=\"lazy\"\nDECODING = 'sync'/>"
        );

        let (html, _, allowed) = render_markdown_str(
            r#"<ImG src = 'file:///C:/a%20b.png' LoaDing="eager" DECODING = 'sync'>"#,
        );
        assert_eq!(allowed.len(), 1);
        assert!(html.contains("__mdview_abs__/C%3A/a%20b.png"));
        assert_eq!(html.matches("loading=").count(), 1);
        assert_eq!(html.matches("decoding=").count(), 1);
        assert!(html.contains("loading=\"eager\""));
        assert!(html.contains("decoding=\"sync\""));
    }

    #[test]
    fn parent_dir_is_resolved_without_crossing_drive_or_share_roots() {
        assert_eq!(
            path_to_abs_protocol_url(Path::new(r"C:\folder\.\draft\..\a b.png")).unwrap(),
            "http://mdlocal.localhost/__mdview_abs__/C%3A/folder/a%20b.png"
        );
        for path in [
            r"C:\..\x",
            r"C:\a\..\..\x",
            r"\\host\share\..\x",
            r"\\?\UNC\host\share\a\..\..\x",
        ] {
            assert!(
                path_to_abs_protocol_url(Path::new(path)).is_none(),
                "{path}"
            );
        }
        assert!(rewrite_local_abs_url("file:///C:/%2E%2E/secret").is_none());
    }

    #[test]
    fn unc_keys_and_fragments_are_normalized_lexically() {
        for raw in [
            r"\\HOST\Share\dir\..\pic.png#view",
            r"\\?\UNC\HOST\Share\dir\..\pic.png#view",
            "file://HOST/Share/dir/../pic.png#view",
        ] {
            let (path, url) = rewrite_local_abs_url(raw).unwrap();
            assert_eq!(
                url,
                "http://mdlocal.localhost/__mdview_abs_unc__/HOST/Share/pic.png#view"
            );
            assert_eq!(
                normalize_abs_key(&path),
                PathBuf::from(r"\\host\share\pic.png")
            );
        }
        // Same-share UNC document is allowed to embed images from its own share
        let (html, _, allowed) = render_markdown_str_with_doc_path(
            "![share](file://HOST/Share/dir/../pic.png#view)",
            Some(Path::new(r"\\HOST\Share\docs\readme.md")),
        );
        assert!(html.contains("__mdview_abs_unc__/HOST/Share/pic.png#view"));
        assert_eq!(
            allowed,
            HashSet::from([PathBuf::from(r"\\host\share\pic.png")])
        );
        // Untrusted local document MUST NOT allowlist or embed remote UNC images (prevents NTLM leak)
        let (blocked_html, _, blocked_allowed) = render_markdown_str_with_doc_path(
            "![evil](file://attacker/share/steal.png)",
            Some(Path::new(r"C:\Downloads\untrusted.md")),
        );
        assert!(!blocked_html.contains("attacker"));
        assert!(blocked_allowed.is_empty());
    }

    #[test]
    fn test_encoding_detection_korean() {
        let utf8 = "안녕하세요 마크다운".as_bytes();
        let (s, enc) = decode_text(utf8);
        assert_eq!(s, "안녕하세요 마크다운");
        assert_eq!(enc, "UTF-8");

        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(utf8);
        let (s2, enc2) = decode_text(&bom);
        assert_eq!(s2, "안녕하세요 마크다운");
        assert_eq!(enc2, "UTF-8 BOM");

        let (cp949, _, _) = EUC_KR.encode("한글 CP949 테스트");
        let (s3, enc3) = decode_text(&cp949);
        assert_eq!(s3, "한글 CP949 테스트");
        assert_eq!(enc3, "CP949 / EUC-KR");
    }

    #[test]
    fn test_markdown_gfm_sanitize_and_highlight() {
        let md = r#"# 한글 제목 테스트

| 컬럼1 | 컬럼2 |
| --- | --- |
| 값1 | 값2 |

- [x] 완료됨
- [ ] 미완료

```rust
fn main() { println!("hi"); }
```

<script>alert('xss')</script>
<details><summary>펼치기</summary>내용</details>
"#;
        let (html, toc, _abs) = render_markdown_str(md);
        assert_eq!(toc.len(), 1);
        assert_eq!(toc[0].text, "한글 제목 테스트");
        assert!(html.contains("<div class=\"table-wrap\"><table>"));
        assert!(html.contains("sy-"));
        assert!(html.contains("<details><summary>펼치기</summary>"));
        assert!(!html.contains("<script>"));
    }

    #[test]
    fn test_windows_abs_and_file_uri_image_rewrite() {
        let md =
            "![a](Z:/models/.gemini/sample/img.png)\n\n![b](file:///C:/Users/User/pic%201.jpg)";
        let (html, _toc, abs) = render_markdown_str(md);
        assert!(html.contains("http://mdlocal.localhost/__mdview_abs__/Z%3A/models/"));
        assert!(
            html.contains("http://mdlocal.localhost/__mdview_abs__/C%3A/Users/User/pic%201.jpg")
        );
        assert!(html.contains("loading=\"lazy\""));
        assert_eq!(abs.len(), 2);
    }

    #[test]
    fn windows_fragments_preserve_slashes_after_queries() {
        for (input, fragment) in [
            ("C:/guide.md#section/sub", "section/sub"),
            ("C:/guide.md?v=1#chapter/2", "chapter/2"),
            ("C:/guide.md?v=1#/intro", "/intro"),
            ("C:/guide.md#/intro", "/intro"),
            ("file:///C:/guide.md?x=2#chapter/2", "chapter/2"),
        ] {
            let (path, url) = rewrite_local_abs_url(input).unwrap();
            assert_eq!(path, PathBuf::from(r"C:\guide.md"));
            assert_eq!(url, format!("http://mdlocal.localhost/__mdview_abs__/C%3A/guide.md#{fragment}"));
        }
        let (p_cs, u_cs) = rewrite_local_abs_url("C:/C#/notes.md").unwrap();
        assert_eq!(p_cs, PathBuf::from(r"C:\C#\notes.md"));
        assert!(!u_cs.contains('#'), "u_cs={u_cs}");
    }

    #[test]
    fn test_windows_abs_and_file_uri_link_with_fragment() {
        let (p1, u1) = rewrite_local_abs_url("file:///C:/Users/alice/guide.md#section-2")
            .expect("file uri with fragment");
        assert_eq!(p1, PathBuf::from(r"C:\Users\alice\guide.md"));
        assert_eq!(
            u1,
            "http://mdlocal.localhost/__mdview_abs__/C%3A/Users/alice/guide.md#section-2"
        );

        let (p2, u2) = rewrite_local_abs_url("D:/docs/project/README.md#overview")
            .expect("drive path with fragment");
        assert_eq!(p2, PathBuf::from(r"D:\docs\project\README.md"));
        assert_eq!(
            u2,
            "http://mdlocal.localhost/__mdview_abs__/D%3A/docs/project/README.md#overview"
        );

        let v_url = path_to_abs_protocol_url(Path::new(r"\\?\C:\Users\alice\shot.png"))
            .expect("verbatim path");
        assert_eq!(
            v_url,
            "http://mdlocal.localhost/__mdview_abs__/C%3A/Users/alice/shot.png"
        );
    }

    #[test]
    fn test_text_code_ext_and_syntax_mapping() {
        assert!(is_text_code_ext(Path::new("app.js")));
        assert!(is_text_code_ext(Path::new("index.tsx")));
        assert!(is_text_code_ext(Path::new("Cargo.toml")));
        assert!(is_text_code_ext(Path::new("notes.txt")));
        assert!(is_text_code_ext(Path::new(".gitignore")));
        assert!(!is_text_code_ext(Path::new("README.md")));
        assert!(!is_text_code_ext(Path::new("photo.png")));
        assert!(!is_text_code_ext(Path::new("archive.zip")));
        assert_eq!(resolve_syntax_token("ts"), "js");
        assert_eq!(resolve_syntax_token("toml"), "ini");
    }

    #[test]
    fn test_math_dollars_preserves_latex_and_guards_currency() {
        let md = "가격은 $100~$200 이고 $123원$ 입니다.\n\n인라인: $E = mc^2$ 및 $\\sum_{i=1}^{n} i = \\frac{n(n+1)}{2}$.\n\n$$\n\\int_{-\\infty}^{\\infty} e^{-x^2}\\,dx = \\sqrt{\\pi}\n$$\n";
        let (html, _toc, _abs) = render_markdown_str(md);
        // Currency must stay literal text (no data-math-style wrapping)
        assert!(html.contains("$100~$200"), "html={html}");
        assert!(html.contains("$123원$"), "html={html}");
        // Inline and display math must preserve ^, _, and \, without <sup> or <em> corruption
        assert!(
            html.contains(r#"data-math-style="inline">E = mc^2<"#),
            "html={html}"
        );
        assert!(
            html.contains(r#"data-math-style="inline">\sum_{i=1}^{n} i = \frac{n(n+1)}{2}<"#),
            "html={html}"
        );
        assert!(
            html.contains(r#"data-math-style="display""#) && html.contains(r#"\,dx = \sqrt{\pi}"#),
            "html={html}"
        );
        assert!(!html.contains("<sup>"), "html={html}");
    }

    #[test]
    fn test_claude_5way_markdown_security_and_parsing_regressions() {
        // Shell variables must NOT be rendered as KaTeX math
        let (html_sh, _, _) = render_markdown_str("PATH=$HOME/bin:$PATH and $HOME/$USER and ${HOME}/${USER}");
        assert!(!html_sh.contains("data-math-style"), "html_sh={html_sh}");

        // Ordinary carets must NOT become <sup>
        let (html_caret, _, _) = render_markdown_str("2^10 and 2^20");
        assert!(!html_caret.contains("<sup>"), "html_caret={html_caret}");
        assert!(html_caret.contains("2^10 and 2^20"), "html_caret={html_caret}");

        // Multi-line $$ block with '-' and '=' lines must remain intact display math
        let (html_blk, _, _) = render_markdown_str("$$\na\n- b\n=\nc\n$$\n");
        assert!(html_blk.contains(r#"data-math-style="display""#), "html_blk={html_blk}");
        assert!(!html_blk.contains("<ul>"), "html_blk={html_blk}");

        // Unindented YAML front matter list must be stripped as metadata
        let (html_yaml, _, _) = render_markdown_str("---\ntitle: Demo\ntags:\n- rust\n- md\n---\n\n# Body\n");
        assert!(!html_yaml.contains("tags:"), "html_yaml={html_yaml}");
        assert!(html_yaml.contains(">Body<"), "html_yaml={html_yaml}");

        // Arbitrary app chrome classes in raw HTML must be stripped
        let (html_cls, _, _) = render_markdown_str(r#"<div class="drop-overlay ctx-menu open toast">hi</div>"#);
        assert!(!html_cls.contains("drop-overlay"), "html_cls={html_cls}");
        assert!(!html_cls.contains("ctx-menu"), "html_cls={html_cls}");

        // Raw HTML <img src="C:/R&amp;D/x.png"> and <a href="C:/docs/a.md"> must rewrite properly
        let (html_raw, _, abs_raw) = render_markdown_str(
            r#"<img src="C:/R&amp;D/x.png"><a href="C:/docs/a.md">link</a>"#,
        );
        assert!(
            html_raw.contains("__mdview_abs__/C%3A/R&amp;D/x.png")
                || html_raw.contains("__mdview_abs__/C%3A/R%26D/x.png"),
            "html_raw={html_raw}"
        );
        assert!(html_raw.contains("__mdview_abs__/C%3A/docs/a.md"), "html_raw={html_raw}");
        assert!(abs_raw.contains(&PathBuf::from(r"c:\r&d\x.png")));

        // Korean CJK-friendly emphasis
        let (html_cjk, _, _) = render_markdown_str("**중요(important)**은 확인 필요");
        assert!(html_cjk.contains("<strong>중요(important)</strong>은"), "html_cjk={html_cjk}");
    }

    #[test]
    fn test_audit_8way_markdown_security_and_edge_cases() {
        // Critical #2: wrap_tables MUST NOT corrupt quoted attributes or re-introduce XSS post-sanitizer
        let xss_md = r#"<span title="<table></table><img src=x onerror=alert(1)>">safe</span>"#;
        let (html_xss, _, _) = render_markdown_str(xss_md);
        assert!(!html_xss.contains("<img"), "XSS element broke out of attribute: {html_xss}");
        assert!(
            html_xss.contains(r#"title="&lt;table&gt;&lt;/table&gt;&lt;img src=x onerror=alert(1)&gt;""#),
            "attribute corrupted: {html_xss}"
        );
        assert!(!html_xss.contains(r#"<div class="table-wrap">"#), "quoted table wrapped: {html_xss}");

        // Real GFM table still wrapped in .table-wrap after sanitization
        let (html_tbl, _, _) = render_markdown_str("| A | B |\n|---|---|\n| 1 | 2 |\n");
        assert!(html_tbl.contains(r#"<div class="table-wrap"><table>"#), "html_tbl={html_tbl}");
        assert!(html_tbl.contains("</table></div>"), "html_tbl={html_tbl}");

        // Medium #15: single-pass entity decoding (no double-unescape of &amp;apos;), numeric refs, and '&'/' escaping
        let (html_ent, _, abs_ent) = render_markdown_str(
            r#"<img src="C:/caf&#233;/R&amp;D/a&apos;b.png"><a href="C:/docs/a&amp;apos;b.md">x</a>"#,
        );
        assert!(html_ent.contains("caf%C3%A9/R%26D/a%27b.png"), "html_ent={html_ent}");
        assert!(abs_ent.contains(&PathBuf::from(r"c:\café\r&d\a'b.png")), "abs_ent={abs_ent:?}");
        assert!(html_ent.contains("a%26apos;b.md"), "double-unescape occurred: {html_ent}");

        // Medium #8: bare Windows path with query + fragment preserves #fragment
        let (p_qf, u_qf) = rewrite_local_abs_url("C:/docs/guide.md?v=1#topic").unwrap();
        assert_eq!(p_qf, PathBuf::from(r"C:\docs\guide.md"));
        assert_eq!(
            u_qf,
            "http://mdlocal.localhost/__mdview_abs__/C%3A/docs/guide.md#topic"
        );

        // Medium #16: shell vars with underscores or hyphen/comma rejected, math `$2-1$` allowed
        let (html_vars, _, _) = render_markdown_str("$MY_VAR$ and $foo_bar$ and $user_id,$post_id and $HOME-$USER");
        assert!(!html_vars.contains("data-math-style"), "html_vars={html_vars}");
        let (html_num, _, _) = render_markdown_str("value is $2-1$");
        assert!(html_num.contains(r#"data-math-style="inline">2-1<"#), "html_num={html_num}");

        // Low: no TOC item may ever emit an empty anchor id
        let (_h_punct, toc_punct, _) = render_markdown_str("# !!!\n\n#     \n\n## Real Heading\n");
        assert!(toc_punct.iter().all(|it| !it.id.is_empty()), "empty TOC id: {toc_punct:?}");
        assert!(toc_punct.iter().any(|it| it.text == "Real Heading"), "missing Real Heading: {toc_punct:?}");
    }

    #[test]
    fn test_audit_8way_v2_regressions() {
        // High #6: linear-time HTML entity decoding with many unterminated '&'
        let spam = "&".repeat(20_000);
        assert_eq!(decode_basic_html_entities(&spam), spam);

        // Medium #3: algebraic/Unicode numeric math accepted; '$5+$10' and embedded '$' rejected
        for ok_math in ["$2x$", "$2x-1$", "$2×3$", "$2≤3$", "$2π$"] {
            let (h, _, _) = render_markdown_str(ok_math);
            assert!(h.contains(r#"data-math-style="inline""#), "expected math for {ok_math}: {h}");
        }
        let (h_mix, _, _) = render_markdown_str("Cost is $100 and formula is $E = mc^2$.");
        assert!(h_mix.contains("Cost is $100 and formula is "), "currency corrupted: {h_mix}");
        assert!(h_mix.contains(r#"data-math-style="inline">E = mc^2<"#), "math missing: {h_mix}");
        let (h_add, _, _) = render_markdown_str("$5+$10");
        assert!(!h_add.contains("data-math-style"), "corrupted $5+$10: {h_add}");

        // Low #1: bare UNC percent-decode + file://localhost/C:/... + mixed-case File://
        let (p_unc, u_unc) = rewrite_local_abs_url(r"\\nas\share\my%20folder\pic.png").unwrap();
        assert_eq!(p_unc, PathBuf::from(r"\\nas\share\my folder\pic.png"));
        assert!(u_unc.ends_with("/my%20folder/pic.png"), "double-encoded: {u_unc}");

        let (p_lh, u_lh) = rewrite_local_abs_url("File://localhost/C:/docs/a.md#s1").unwrap();
        assert_eq!(p_lh, PathBuf::from(r"C:\docs\a.md"));
        assert_eq!(u_lh, "http://mdlocal.localhost/__mdview_abs__/C%3A/docs/a.md#s1");

        // Low #2: <input type="file"> forced to disabled checkbox
        let (h_inp, _, _) = render_markdown_str(r#"<input type="file"><input type="password">"#);
        assert!(!h_inp.contains("file") && !h_inp.contains("password"), "unsafe input: {h_inp}");
        assert!(h_inp.contains(r#"type="checkbox""#) && h_inp.contains("disabled"), "h_inp={h_inp}");
    }

    #[test]
    fn test_audit_8way_v3_regressions() {
        // Item 6: refined inline $...$ math guard (LaTeX commands, superscript trailing ops, abs/fact/prime/tuples/ratios)
        for ok_math in [
            r"$AB\cdot CD$",
            r"$A^*$",
            r"$\mathbb{R}^+$",
            r"$0^-$",
            r"$|x|$",
            r"$|0|$",
            r"$||v||$",
            r"$n!$",
            r"$5!$",
            r"$x'$",
            r"$f'(x)$",
            r"$(x, y)$",
            r"$[0, 1]$",
            r"$(0, 1]$",
            r"$x / y$",
            r"$AB/CD$",
            r"$1.5x$",
            r"$δ$",
            r"$𝑥$",
            r"$2(x)$",
        ] {
            let (h, _, _) = render_markdown_str(ok_math);
            assert!(
                h.contains(r#"data-math-style="inline""#),
                "expected inline math for {ok_math}: {h}"
            );
        }
        // Currency, prose, & shell vars must remain rejected
        for rejected in [
            "$5+$10",
            "$100~$200",
            "$123원$",
            "$HOME/$USER",
            "$HOME-$USER",
            "$MY_VAR$",
            "$foo_bar$",
            "$Hello!$",
            "$HOME!$",
            "$don'$",
            "$1.50$",
            "$100k$",
            "$50 (USD)$",
            "$HOME/bin$",
        ] {
            let (h, _, _) = render_markdown_str(rejected);
            assert!(
                !h.contains("data-math-style"),
                "expected non-math for {rejected}: {h}"
            );
        }

        // Item 11: 4-slash file:////server/share/..., verbatim local path, and Windows DOS device rejection
        let (p_unc4, u_unc4) = rewrite_local_abs_url("file:////nas/share/pic%201.png#top").unwrap();
        assert_eq!(p_unc4, PathBuf::from(r"\\nas\share\pic 1.png"));
        assert_eq!(
            u_unc4,
            "http://mdlocal.localhost/__mdview_abs_unc__/nas/share/pic%201.png#top"
        );
        assert!(!has_network_prefix(Path::new(r"\\?\C:\docs\a.md")));
        assert!(has_network_prefix(Path::new(r"\\?\UNC\nas\share\a.md")));
        assert!(has_network_prefix(Path::new(r"\\?\unc\nas\share\a.md")));
        assert!(has_network_prefix(Path::new(r"\\nas\share\a.md")));
        #[cfg(windows)]
        {
            assert!(read_text_file(Path::new("NUL")).is_err());
            assert!(read_text_file(Path::new("NUL.md")).is_err());
            assert!(verify_regular_disk_file(Path::new("NUL")).is_err());
            assert!(verify_regular_disk_file(Path::new("NUL.md")).is_err());
        }
    }
}
