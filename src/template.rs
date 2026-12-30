use crate::config::{EditorInfo, RecentFileItem};
use crate::markdown::{RenderedDoc, format_bytes, syntax_theme_css};

const UX_CSS: &str = include_str!("../assets/ux_patch/ux.css");
const UX_JS: &str = include_str!("../assets/ux_patch/ux.js");

pub struct ImageViewInfo {
    pub title: String,
    pub meta: String,
    pub src_url: String,
    pub path_display: String,
    pub is_local: bool,
    pub image_gallery: Vec<String>,
    pub gallery_id: u64,
    pub image_gallery_index: usize,
}

pub enum InitialContent<'a> {
    Empty,
    Markdown {
        doc: &'a RenderedDoc,
        base_href: Option<&'a str>,
        fragment: Option<&'a str>,
    },
    Code {
        doc: &'a RenderedDoc,
    },
    Image(&'a ImageViewInfo),
}

pub fn build_document_html(
    initial: InitialContent<'_>,
    editor_info: &EditorInfo,
    has_local_file: bool,
    tabs: &[crate::TabSummary],
    recent_files: &[RecentFileItem],
    startup_toast: Option<&str>,
    start_maximized: bool,
) -> String {
    let (light_sy, dark_sy) = syntax_theme_css();
    let init_gallery_id = match &initial {
        InitialContent::Image(img) => img.gallery_id,
        _ => 0,
    };

    let (
        base_tag,
        title_text,
        meta_text,
        body_html,
        toc_html,
        doc_class,
        init_img_src,
        init_img_path,
        init_img_local,
        init_img_gallery,
        init_img_gallery_index,
        init_fragment_json,
    ) = match initial {
        InitialContent::Markdown {
            doc,
            base_href,
            fragment,
        } => {
            let base = match base_href {
                Some(href) => format!(
                    "<base id=\"mdview-ui-base\" href=\"{}\">",
                    escape_html(href)
                ),
                None => "<base id=\"mdview-ui-base\">".to_owned(),
            };
            let meta = format!(
                "{} · {} lines · {}",
                doc.encoding,
                doc.line_count,
                format_bytes(doc.byte_size)
            );
            let toc = render_toc_html(&doc.toc);
            let frag_json = json_for_inline_script(&fragment);
            (
                base,
                escape_html(&doc.title),
                escape_html(&meta),
                doc.body_html.clone(),
                toc,
                "has-doc",
                String::new(),
                String::new(),
                false,
                Vec::new(),
                0usize,
                frag_json,
            )
        }
        InitialContent::Code { doc } => {
            let meta = format!(
                "{} · {} lines · {}",
                doc.encoding,
                doc.line_count,
                format_bytes(doc.byte_size)
            );
            (
                "<base id=\"mdview-ui-base\">".to_owned(),
                escape_html(&doc.title),
                escape_html(&meta),
                doc.body_html.clone(),
                String::new(),
                "has-doc is-code-tab",
                String::new(),
                String::new(),
                false,
                Vec::new(),
                0usize,
                "null".to_owned(),
            )
        }
        InitialContent::Image(img) => (
            "<base id=\"mdview-ui-base\">".to_owned(),
            escape_html(&img.title),
            escape_html(&img.meta),
            String::new(),
            String::new(),
            "has-doc is-image-tab",
            img.src_url.clone(),
            img.path_display.clone(),
            img.is_local,
            img.image_gallery.clone(),
            img.image_gallery_index,
            "null".to_owned(),
        ),
        InitialContent::Empty => (
            "<base id=\"mdview-ui-base\">".to_owned(),
            "mdview".to_owned(),
            "Local Markdown Viewer".to_owned(),
            welcome_html().to_owned(),
            String::new(),
            "empty-doc",
            String::new(),
            String::new(),
            false,
            Vec::new(),
            0usize,
            "null".to_owned(),
        ),
    };

    let init_img_src_json = json_for_inline_script(&init_img_src);
    let init_img_path_json = json_for_inline_script(&init_img_path);
    let init_img_gallery_json = json_for_inline_script(&init_img_gallery);
    let init_editor_json = json_for_inline_script(editor_info);
    let init_tabs_json = json_for_inline_script(&tabs);
    let init_recent_json = json_for_inline_script(&recent_files);
    let init_toast_json = json_for_inline_script(&startup_toast);
    let init_kind = if doc_class.contains("is-image-tab") {
        "image"
    } else if doc_class.contains("is-code-tab") {
        "code"
    } else if doc_class.contains("has-doc") {
        "markdown"
    } else {
        "empty"
    };
    let active_tab_id_json = json_for_inline_script(&tabs.iter().find(|t| t.active).map(|t| t.id));
    let active_path_raw = tabs
        .iter()
        .find(|tab| tab.active)
        .map(|tab| tab.path_display.as_str())
        .unwrap_or("");
    let init_path_display_json = json_for_inline_script(&active_path_raw);
    let path_title = escape_html(active_path_raw);
    let edit_disabled_attr = if has_local_file { "" } else { " disabled" };
    let body_class = if start_maximized {
        format!("{doc_class} maximized")
    } else {
        doc_class.to_owned()
    };
    let max_icon_inner = if start_maximized {
        r#"<path d="M2.5 3.5h5v5h-5zM3.5 3.5V1.5h5v5h-1" stroke="currentColor" stroke-width="1.1"/>"#
    } else {
        r#"<rect x="1.5" y="1.5" width="7" height="7" stroke="currentColor" stroke-width="1.1"/>"#
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="ko">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src http://mdlocal.localhost https://mdlocal.localhost https: http: data: blob:; style-src 'unsafe-inline' http://mdlocal.localhost; script-src 'unsafe-inline' http://mdlocal.localhost; font-src http://mdlocal.localhost data:;">
{base_tag}
<title>{title_text}</title>
<script>
const readSetting = (key) => {{
  try {{ return localStorage.getItem(key); }} catch {{ return null; }}
}};
(() => {{
  const root = document.documentElement;
  const theme = readSetting('mdview_theme');
  if (theme === 'light' || theme === 'dark') root.dataset.theme = theme;
  const zoom = parseFloat(readSetting('mdview_zoom'));
  if (Number.isFinite(zoom)) {{
    root.style.setProperty('--doc-zoom', String(Math.min(1.8, Math.max(0.7, Math.round(zoom * 10) / 10))));
  }}
}})();
</script>
<style>
:root {{
  color-scheme: light dark;
  --bg: #ffffff;
  --bg-elevated: #f6f7f9;
  --bg-subtle: #f1f3f6;
  --fg: #1b1f24;
  --fg-muted: #59636e;
  --border: #dfe4ea;
  --accent: #0969da;
  --accent-soft: rgba(9, 105, 218, 0.10);
  --code-bg: #f4f6f8;
  --quote-border: #cfd7e0;
  --table-stripe: #f8fafc;
  --note: #0969da;
  --tip: #1a7f37;
  --important: #8250df;
  --warning: #9a6700;
  --caution: #cf222e;
  --shadow: 0 1px 2px rgba(0,0,0,0.05);
  --font-sans: "Segoe UI Variable Text", "Segoe UI", "Malgun Gothic", "Apple SD Gothic Neo", -apple-system, sans-serif;
  --font-mono: "Cascadia Mono", "JetBrains Mono", "Consolas", "D2Coding", monospace;
  --doc-zoom: 1;
  --toc-width: 248px;
}}

@media (prefers-color-scheme: dark) {{
  :root:not([data-theme="light"]) {{
    --bg: #111317;
    --bg-elevated: #171a20;
    --bg-subtle: #1e222a;
    --fg: #e6edf3;
    --fg-muted: #8b949e;
    --border: #2a303a;
    --accent: #58a6ff;
    --accent-soft: rgba(88, 166, 255, 0.14);
    --code-bg: #181c23;
    --quote-border: #3a4250;
    --table-stripe: #151921;
    --note: #58a6ff;
    --tip: #3fb950;
    --important: #a371f7;
    --warning: #d29922;
    --caution: #f85149;
    --shadow: 0 1px 3px rgba(0,0,0,0.35);
  }}
}}

:root[data-theme="dark"] {{
  color-scheme: dark;
  --bg: #111317;
  --bg-elevated: #171a20;
  --bg-subtle: #1e222a;
  --fg: #e6edf3;
  --fg-muted: #8b949e;
  --border: #2a303a;
  --accent: #58a6ff;
  --accent-soft: rgba(88, 166, 255, 0.14);
  --code-bg: #181c23;
  --quote-border: #3a4250;
  --table-stripe: #151921;
  --note: #58a6ff;
  --tip: #3fb950;
  --important: #a371f7;
  --warning: #d29922;
  --caution: #f85149;
  --shadow: 0 1px 3px rgba(0,0,0,0.35);
}}

:root[data-theme="light"] {{
  color-scheme: light;
}}

* {{ box-sizing: border-box; }}

html, body {{
  margin: 0;
  padding: 0;
  height: 100%;
  overflow: hidden;
  display: flex;
  flex-direction: column;
  background: var(--bg);
  color: var(--fg);
  font-family: var(--font-sans);
  -webkit-font-smoothing: antialiased;
  text-rendering: optimizeLegibility;
}}

/* Top Windows 11 Fluent 2 unified header (Row 1: 38px global + integrated TabView, Row 2: 32px seamless doc tools) */
.topbar {{
  position: relative;
  flex-shrink: 0;
  z-index: 50;
  display: flex;
  align-items: stretch;
  justify-content: space-between;
  height: 38px;
  padding: 0 0 0 6px;
  background: var(--bg-elevated);
  border-bottom: 1px solid var(--border);
  user-select: none;
  cursor: default;
}}

.topbar-left {{
  display: flex;
  align-items: stretch;
  min-width: 0;
  flex: 1;
  overflow-x: clip;
  overflow-y: visible;
  padding-right: 16px;
}}

.r1-band {{
  height: 37px;
  padding-top: 5px;
  display: inline-flex;
  align-items: center;
  gap: 2px;
  flex-shrink: 0;
}}

.r1-nav {{
  margin-right: 6px;
}}

.r1-open {{
  margin-left: 2px;
}}

.topbar-right {{
  display: flex;
  align-items: stretch;
  flex-shrink: 0;
}}

.r1-right-band {{
  gap: 4px;
}}

.win-sep {{
  width: 1px;
  height: 16px;
  background: var(--border);
  margin: 0 2px 0 6px;
  flex-shrink: 0;
}}

.win-controls {{
  display: inline-flex;
  align-items: stretch;
  height: 37px;
}}

.win-btn {{
  appearance: none;
  border: 0;
  background: transparent;
  color: var(--fg-muted);
  width: 40px;
  height: 37px;
  padding-top: 5px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  transition: background 0.12s ease, color 0.12s ease;
}}

.win-btn svg {{ display: block; }}

.win-btn:hover {{
  background: var(--bg-subtle);
  color: var(--fg);
}}

.win-btn-close:hover {{
  background: #c42b1c;
  color: #ffffff;
}}

/* Frameless window 8-way resize edges */
.resize-edge {{
  position: fixed;
  z-index: 999;
}}
body.maximized .resize-edge {{ display: none; }}
.resize-n  {{ top: 0; left: 6px; right: 3px; height: 3px; cursor: ns-resize; }}
.resize-s  {{ bottom: 0; left: 6px; right: 6px; height: 5px; cursor: ns-resize; }}
.resize-w  {{ left: 0; top: 6px; bottom: 6px; width: 5px; cursor: ew-resize; }}
.resize-e  {{ right: 0; top: 3px; bottom: 6px; width: 3px; cursor: ew-resize; }}
.resize-nw {{ top: 0; left: 0; width: 8px; height: 8px; cursor: nwse-resize; }}
.resize-ne {{ top: 0; right: 0; width: 3px; height: 3px; cursor: nesw-resize; }}
.resize-sw {{ bottom: 0; left: 0; width: 8px; height: 8px; cursor: nesw-resize; }}
.resize-se {{ bottom: 0; right: 0; width: 8px; height: 8px; cursor: nwse-resize; }}

body {{
  overflow: hidden;
}}

body::after {{
  content: "";
  position: fixed;
  inset: 0;
  pointer-events: none;
  z-index: 998;
  border: 1px solid var(--border);
}}

body.maximized::after {{ display: none; }}

.mem-badge {{
  font-size: 11px;
  line-height: 1;
  height: 26px;
  display: inline-flex;
  align-items: center;
  font-family: var(--font-mono);
  color: var(--fg-muted);
  opacity: 0.8;
  border-radius: 6px;
  padding: 1px 6px 0;
  white-space: nowrap;
  flex-shrink: 0;
  cursor: help;
  transition: background 0.12s ease, color 0.12s ease, opacity 0.12s ease;
}}

.mem-badge:hover {{
  background: var(--bg-subtle);
  color: var(--fg);
  opacity: 1;
}}

.btn {{
  appearance: none;
  border: 0;
  background: transparent;
  color: var(--fg-muted);
  font-family: var(--font-sans);
  font-size: 12px;
  font-weight: 500;
  line-height: 1;
  height: 26px;
  min-width: 26px;
  padding: 0 6px;
  border-radius: 6px;
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 2px;
  flex-shrink: 0;
  white-space: nowrap;
  transition: background 0.12s ease, color 0.12s ease;
}}

.btn svg {{ display: block; flex-shrink: 0; }}

.btn:hover {{
  background: var(--bg-subtle);
  color: var(--fg);
}}

.btn:active {{
  transform: scale(0.97);
}}

.btn:disabled {{
  opacity: 0.34;
  cursor: default;
  pointer-events: none;
}}

.btn.active {{
  color: var(--accent);
  background: var(--accent-soft);
}}

.btn-zoom {{
  padding: 0 4px;
}}

.btn-theme-toggle {{
  min-width: 26px;
  padding: 0 6px;
}}

/* Seamless Row 2 Document Toolbar (no bottom border, merged into document canvas) */
.docbar {{
  position: relative;
  flex-shrink: 0;
  height: 32px;
  background: var(--bg);
  display: flex;
  align-items: center;
  justify-content: flex-end;
  padding: 0 10px;
  user-select: none;
  z-index: 40;
}}

body.is-image-tab .docbar {{
  position: absolute;
  top: 38px;
  right: 0;
  height: 34px;
  background: transparent;
  pointer-events: none;
}}

body.is-image-tab .docbar .doc-tools {{
  pointer-events: auto;
}}

.doc-tools {{
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}}

.zoom-pair {{
  display: inline-flex;
  align-items: center;
  gap: 1px;
  flex-shrink: 0;
}}

body.empty-doc .doc-only,
body.is-image-tab .doc-only {{
  display: none !important;
}}

@media (max-width: 560px) {{
  .mem-badge {{ display: none; }}
}}

/* Integrated Windows 11 Fluent 2 TabView inside Row 1 */
.tabs-wrap {{
  position: relative;
  display: none;
  align-items: stretch;
  min-width: 0;
  flex: 0 1 auto;
}}

.tabs-wrap.has-any-tab {{
  display: flex;
}}

.tabs-track {{
  position: absolute;
  top: 3px;
  left: 8px;
  right: 8px;
  height: 6px;
  display: none;
  cursor: pointer;
  z-index: 120;
}}

.tabs-wrap.overflows .tabs-track {{
  display: block;
}}

.tabs-thumb {{
  position: absolute;
  top: 1px;
  left: 0;
  height: 2px;
  border-radius: 999px;
  background: color-mix(in srgb, var(--fg-muted) 48%, transparent);
  cursor: grab;
  transition: height 0.12s ease, top 0.12s ease, background 0.12s ease;
}}

.tabs-track:hover .tabs-thumb,
.tabs-wrap.scrubbing .tabs-thumb {{
  top: 0;
  height: 3.5px;
  background: color-mix(in srgb, var(--fg) 68%, transparent);
}}

.tabs-wrap.scrubbing .tabs-thumb {{
  cursor: grabbing;
}}

.tabbar {{
  position: relative;
  height: 38px;
  margin-bottom: -1px;
  padding: 5px 8px 0;
  display: flex;
  align-items: flex-end;
  gap: 2px;
  min-width: 0;
  flex: 0 1 auto;
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: none;
  user-select: none;
  z-index: 2;
}}

.tabbar::-webkit-scrollbar {{
  display: none;
}}

.tabbar.fade-r {{
  -webkit-mask-image: linear-gradient(to right, #000 calc(100% - 48px), transparent 100%);
  mask-image: linear-gradient(to right, #000 calc(100% - 48px), transparent 100%);
}}

.tabbar.fade-l {{
  -webkit-mask-image: linear-gradient(to right, transparent 0, #000 48px);
  mask-image: linear-gradient(to right, transparent 0, #000 48px);
}}

.tabbar.fade-l.fade-r {{
  -webkit-mask-image: linear-gradient(to right, transparent 0, #000 48px, #000 calc(100% - 48px), transparent 100%);
  mask-image: linear-gradient(to right, transparent 0, #000 48px, #000 calc(100% - 48px), transparent 100%);
}}

.tab-item {{
  position: relative;
  height: 28px;
  margin-bottom: 3px;
  padding: 0 11px;
  border-radius: 6px;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  max-width: 176px;
  flex: 0 0 auto;
  font-family: var(--font-sans);
  font-size: 12px;
  font-weight: 500;
  line-height: 1;
  color: var(--fg-muted);
  cursor: pointer;
  transition: background 0.12s ease, color 0.12s ease;
}}

.tab-item:not(.active):hover {{
  color: var(--fg);
  background: var(--bg-subtle);
}}

.tab-item.active {{
  height: 33px;
  margin-bottom: 0;
  padding: 0 8px 1px 11px;
  background: var(--bg);
  color: var(--fg);
  font-weight: 600;
  border-radius: 8px 8px 0 0;
  border: 1px solid var(--border);
  border-bottom: 1px solid var(--bg);
  z-index: 2;
}}

.tab-item.single-tab {{
  padding: 0 12px 1px 12px;
}}

.tab-item.active::before,
.tab-item.active::after {{
  content: "";
  position: absolute;
  bottom: -1px;
  width: 8px;
  height: 8px;
  pointer-events: none;
}}

.tab-item.active::before {{
  left: -8px;
  background: radial-gradient(circle at 0 0, transparent 6.6px, var(--border) 7.05px, var(--border) 7.95px, var(--bg) 8.35px);
}}

.tab-item.active::after {{
  right: -8px;
  background: radial-gradient(circle at 100% 0, transparent 6.6px, var(--border) 7.05px, var(--border) 7.95px, var(--bg) 8.35px);
}}

.tab-item.dragging-tab {{
  opacity: 0.94;
  z-index: 25;
  cursor: grabbing;
  box-shadow: 0 3px 12px rgba(0, 0, 0, 0.28);
}}

.tab-label {{
  display: block;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  line-height: 1.35;
  padding: 1px 0;
  transform: translateY(-0.5px);
}}

.tab-close {{
  appearance: none;
  border: 0;
  background: transparent;
  color: var(--fg-muted);
  width: 18px;
  height: 18px;
  padding: 0;
  border-radius: 4px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  flex-shrink: 0;
  transition: opacity 0.1s ease, background 0.1s ease, color 0.1s ease;
}}

.tab-close svg {{ display: block; }}

.tab-item:not(.active) .tab-close {{
  position: absolute;
  right: 4px;
  opacity: 0;
  pointer-events: none;
  background: var(--bg-subtle);
}}

.tab-item:not(.active):hover .tab-close {{
  opacity: 0.92;
  pointer-events: auto;
}}

.tab-item:not(.active) .tab-close:focus-visible {{
  opacity: 1;
  pointer-events: auto;
  outline: 1px solid var(--accent);
}}

.tab-item.active .tab-close {{
  opacity: 0.72;
}}

.tab-close:hover {{
  opacity: 1 !important;
  background: var(--bg-subtle);
  color: var(--fg);
}}

/* Antigravity-style instant pill tooltip */
.pill-tip {{
  position: fixed;
  z-index: 500;
  pointer-events: none;
  display: inline-flex;
  align-items: center;
  gap: 8px;
  max-width: min(380px, calc(100vw - 16px));
  overflow: hidden;
  text-overflow: ellipsis;
  padding: 5px 11px;
  border-radius: 999px;
  background: var(--bg-elevated);
  color: var(--fg);
  border: 1px solid var(--border);
  box-shadow: 0 6px 20px rgba(0, 0, 0, 0.22);
  font-family: var(--font-sans);
  font-size: 12px;
  font-weight: 500;
  line-height: 1.2;
  white-space: nowrap;
  opacity: 0;
  transform: translateY(-2px);
  transition: opacity 0.1s ease, transform 0.1s ease;
}}

.pill-tip.multiline {{
  white-space: pre-line;
  border-radius: 10px;
  max-width: min(360px, calc(100vw - 16px));
  line-height: 1.45;
  overflow: visible;
  text-overflow: clip;
}}

.pill-tip.show {{
  opacity: 1;
  transform: translateY(0);
}}

.pill-tip kbd {{
  font-family: inherit;
  font-size: 11.5px;
  color: var(--fg-muted);
  font-weight: 400;
}}

/* Layout */
.layout {{
  flex: 1;
  min-height: 0;
  overflow: hidden;
  display: flex;
}}

.toc-sidebar {{
  width: var(--toc-width);
  flex-shrink: 0;
  border-right: 1px solid var(--border);
  background: var(--bg-elevated);
  padding: 18px 12px 32px;
  height: 100%;
  overflow-y: auto;
  display: none;
}}

.toc-resizer {{
  position: relative;
  height: 100%;
  width: 7px;
  margin-left: 0;
  margin-right: -6px;
  flex-shrink: 0;
  cursor: col-resize;
  z-index: 30;
  display: none;
  touch-action: none;
}}

.toc-resizer::after {{
  content: "";
  position: absolute;
  top: 0;
  bottom: 0;
  left: 3px;
  width: 2px;
  background: var(--accent);
  opacity: 0;
  transition: opacity 0.14s ease;
}}

.toc-resizer:hover::after,
body.resizing-toc .toc-resizer::after {{
  opacity: 0.7;
}}

body.resizing-toc {{
  user-select: none;
  cursor: col-resize !important;
}}

body.resizing-toc * {{
  cursor: col-resize !important;
}}

body.toc-open.has-doc .toc-sidebar,
body.toc-open.has-doc .toc-resizer {{
  display: block;
}}

.toc-heading {{
  font-size: 11px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.06em;
  color: var(--fg-muted);
  margin: 0 8px 10px;
}}

.toc-list {{
  list-style: none;
  margin: 0;
  padding: 0;
}}

.toc-item a {{
  display: block;
  padding: 4px 8px;
  border-radius: 5px;
  color: var(--fg-muted);
  text-decoration: none;
  font-size: 12.5px;
  line-height: 1.45;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}}

.toc-item a:hover {{
  background: var(--bg-subtle);
  color: var(--fg);
}}

.toc-l2 {{ padding-left: 12px; }}
.toc-l3 {{ padding-left: 24px; }}
.toc-l4 {{ padding-left: 36px; }}

.main-scroll {{
  flex: 1;
  min-width: 0;
  height: 100%;
  overflow-y: auto;
  overflow-x: hidden;
  padding: 14px 28px 80px;
}}

.main-scroll:focus {{
  outline: none;
}}

body.find-open .main-scroll {{
  padding-top: 56px;
}}

.markdown-body {{
  max-width: 860px;
  margin: 0 auto;
  font-size: calc(15.5px * var(--doc-zoom));
  line-height: 1.72;
  word-break: keep-all;
  overflow-wrap: break-word;
}}

.markdown-body > :first-child {{
  margin-top: 0;
}}

/* Typography */
.markdown-body h1,
.markdown-body h2,
.markdown-body h3,
.markdown-body h4,
.markdown-body h5,
.markdown-body h6 {{
  margin: 1.55em 0 0.6em;
  font-weight: 700;
  line-height: 1.3;
  letter-spacing: -0.015em;
}}

.markdown-body [id],
.markdown-body a.anchor {{
  scroll-margin-top: 20px;
}}

.markdown-body h1 {{
  font-size: 1.95em;
  padding-bottom: 0.3em;
  border-bottom: 1px solid var(--border);
  margin-top: 0.2em;
}}

.markdown-body h2 {{
  font-size: 1.48em;
  padding-bottom: 0.25em;
  border-bottom: 1px solid var(--border);
}}

.markdown-body h3 {{ font-size: 1.22em; }}
.markdown-body h4 {{ font-size: 1.05em; }}
.markdown-body h5 {{ font-size: 0.95em; color: var(--fg-muted); }}
.markdown-body h6 {{ font-size: 0.88em; color: var(--fg-muted); }}

.markdown-body p {{ margin: 0 0 1em; }}

.markdown-body a {{
  color: var(--accent);
  text-decoration: none;
}}

.markdown-body a:hover {{ text-decoration: underline; }}

.markdown-body hr {{
  border: 0;
  border-top: 1px solid var(--border);
  margin: 1.8em 0;
}}

.markdown-body ul,
.markdown-body ol {{
  margin: 0 0 1em;
  padding-left: 1.8em;
}}

.markdown-body li {{ margin: 0.28em 0; }}
.markdown-body li > p {{ margin-bottom: 0.45em; }}

.markdown-body ul.contains-task-list,
.markdown-body li.task-list-item {{
  list-style: none;
}}

.markdown-body li.task-list-item {{
  margin-left: -1.35em;
}}

.markdown-body li.task-list-item input[type="checkbox"] {{
  margin: 0 0.5em 0 0;
  vertical-align: middle;
  accent-color: var(--accent);
}}

/* Blockquote & GitHub Alerts */
.markdown-body blockquote {{
  margin: 0 0 1.1em;
  padding: 0.35em 1em;
  border-left: 3.5px solid var(--quote-border);
  color: var(--fg-muted);
  background: color-mix(in srgb, var(--bg-subtle) 45%, transparent);
  border-radius: 0 6px 6px 0;
}}

.markdown-body blockquote > :last-child {{ margin-bottom: 0; }}

.markdown-body .markdown-alert {{
  padding: 0.75em 1.05em;
  margin: 0 0 1.1em;
  border-left: 3.5px solid var(--note);
  background: var(--bg-elevated);
  border-radius: 0 8px 8px 0;
}}

.markdown-body .markdown-alert > :last-child {{ margin-bottom: 0; }}

.markdown-body .markdown-alert-title {{
  display: flex;
  align-items: center;
  gap: 6px;
  font-weight: 600;
  font-size: 0.92em;
  margin-bottom: 0.4em;
}}

.markdown-body .markdown-alert-note {{ border-left-color: var(--note); }}
.markdown-body .markdown-alert-note .markdown-alert-title {{ color: var(--note); }}
.markdown-body .markdown-alert-tip {{ border-left-color: var(--tip); }}
.markdown-body .markdown-alert-tip .markdown-alert-title {{ color: var(--tip); }}
.markdown-body .markdown-alert-important {{ border-left-color: var(--important); }}
.markdown-body .markdown-alert-important .markdown-alert-title {{ color: var(--important); }}
.markdown-body .markdown-alert-warning {{ border-left-color: var(--warning); }}
.markdown-body .markdown-alert-warning .markdown-alert-title {{ color: var(--warning); }}
.markdown-body .markdown-alert-caution {{ border-left-color: var(--caution); }}
.markdown-body .markdown-alert-caution .markdown-alert-title {{ color: var(--caution); }}

/* Code */
.markdown-body code {{
  font-family: var(--font-mono);
  font-size: 0.87em;
  background: var(--code-bg);
  padding: 0.16em 0.4em;
  border-radius: 5px;
}}

.markdown-body pre {{
  position: relative;
  margin: 0 0 1.15em;
  padding: 14px 16px;
  background: var(--code-bg);
  border: 1px solid var(--border);
  border-radius: 8px;
  overflow-x: auto;
  line-height: 1.55;
}}

.markdown-body pre code {{
  background: transparent;
  padding: 0;
  border-radius: 0;
  font-size: 0.86em;
  white-space: pre;
}}

.code-block-wrap {{
  position: relative;
  margin: 0 0 1.15em;
}}

.code-block-wrap > pre {{
  margin: 0;
}}

.copy-code-btn {{
  position: absolute;
  top: 8px;
  right: 8px;
  z-index: 2;
  border: 1px solid var(--border);
  background: var(--bg-elevated);
  color: var(--fg-muted);
  font-family: var(--font-sans);
  font-size: 11px;
  padding: 3px 8px;
  border-radius: 5px;
  cursor: pointer;
  opacity: 0;
  transition: opacity 0.15s ease, color 0.12s ease, background 0.12s ease;
}}

.markdown-body pre:hover .copy-code-btn,
.code-block-wrap:hover > .copy-code-btn,
.copy-code-btn:focus {{
  opacity: 1;
}}

.copy-code-btn:hover {{
  background: var(--bg-subtle);
  color: var(--fg);
}}

/* Tables (overflow-safe) */
.table-wrap {{
  width: 100%;
  overflow-x: auto;
  margin: 0 0 1.2em;
  border: 1px solid var(--border);
  border-radius: 8px;
}}

.markdown-body table {{
  width: 100%;
  border-collapse: collapse;
  font-size: 0.93em;
  margin: 0;
}}

.markdown-body th,
.markdown-body td {{
  padding: 8px 12px;
  border-bottom: 1px solid var(--border);
  border-right: 1px solid var(--border);
  vertical-align: top;
}}

:where(.markdown-body th, .markdown-body td) {{ text-align: left; }}
:where(.markdown-body th, .markdown-body td)[align="center"] {{ text-align: center; }}
:where(.markdown-body th, .markdown-body td)[align="right"] {{ text-align: right; }}

.markdown-body th:last-child,
.markdown-body td:last-child {{ border-right: 0; }}
.markdown-body tr:last-child td {{ border-bottom: 0; }}

.markdown-body thead th {{
  background: var(--bg-elevated);
  font-weight: 600;
  overflow-wrap: anywhere;
}}

.markdown-body tbody tr:nth-child(even) {{
  background: var(--table-stripe);
}}

/* Images & Media */
.markdown-body img {{
  max-width: 100%;
  height: auto;
  border-radius: 6px;
  vertical-align: middle;
  cursor: zoom-in;
}}

/* Built-in Code/Text Viewer Tab */
body.is-code-tab .toc-sidebar,
body.is-code-tab .toc-resizer {{
  display: none !important;
}}

body.is-code-tab .markdown-body {{
  max-width: 1120px;
}}

.code-viewer {{
  position: relative;
  display: flex;
  align-items: stretch;
  background: var(--code-bg);
  border: 1px solid var(--border);
  border-radius: 8px;
  overflow: hidden;
}}

.code-gutter {{
  flex-shrink: 0;
  min-width: 44px;
  padding: 14px 12px 14px 14px;
  border-right: 1px solid var(--border);
  background: color-mix(in srgb, var(--bg-elevated) 72%, var(--code-bg));
  color: var(--fg-muted);
  font-family: var(--font-mono);
  font-size: calc(13.5px * var(--doc-zoom));
  line-height: 1.55;
  text-align: right;
  white-space: pre;
  user-select: none;
}}

.markdown-body .code-viewer .code-pre {{
  flex: 1;
  min-width: 0;
  margin: 0;
  padding: 14px 16px;
  border: 0;
  border-radius: 0;
  background: transparent;
  overflow-x: auto;
  font-family: var(--font-mono);
  font-size: calc(13.5px * var(--doc-zoom));
  line-height: 1.55;
}}

.markdown-body .code-viewer .code-pre code {{
  font-size: 1em;
  line-height: 1.55;
  white-space: pre;
}}

.code-viewer .code-copy-btn {{
  position: absolute;
  top: 8px;
  right: 10px;
  z-index: 5;
  opacity: 0;
}}

.code-viewer:hover .code-copy-btn,
.code-viewer .code-copy-btn:focus {{
  opacity: 1;
}}

/* Built-in Image Viewer Tab (minimal stage, no nested boxes) */
body.is-image-tab .toc-sidebar,
body.is-image-tab .toc-resizer,
body.is-image-tab .main-scroll {{
  display: none !important;
}}

.image-stage {{
  display: none;
  position: relative;
  flex: 1;
  min-width: 0;
  height: 100%;
  overflow: hidden;
  background: var(--bg);
  user-select: none;
}}

body.is-image-tab .image-stage {{
  display: flex;
  align-items: center;
  justify-content: center;
}}

.image-viewport {{
  position: relative;
  width: 100%;
  height: 100%;
  padding-bottom: 58px;
  overflow: hidden;
  display: flex;
  align-items: center;
  justify-content: center;
  cursor: grab;
}}

.image-viewport.dragging {{
  cursor: grabbing;
}}

.image-error {{
  color: var(--fg-muted);
  padding: 16px;
  text-align: center;
  font-size: 14px;
}}

.image-stage.image-failed .image-viewport {{ cursor: default; }}
.image-stage.image-failed .image-controls > :not(.mdview-img-gallery-group) {{ display: none; }}
.image-stage.image-failed .image-controls .mdview-img-gallery-group > .img-dock-gap {{ display: none; }}
.image-stage.image-failed .image-controls:has(> .mdview-img-gallery-group.hidden) {{ display: none; }}

.image-viewport > #mdview-ui-image-view-el {{
  flex: none;
  max-width: none;
  max-height: none;
  transform-origin: center center;
  will-change: transform;
  image-rendering: auto;
  box-shadow: 0 2px 16px rgba(0, 0, 0, 0.22);
}}

/* Responsive SVGs can have a viewBox without intrinsic pixel dimensions. */
.image-viewport > #mdview-ui-image-view-el.responsive-image {{
  width: calc(100% - 40px);
  height: calc(100% - 30px);
  object-fit: contain;
}}

.image-controls {{
  position: absolute;
  bottom: 16px;
  left: 50%;
  transform: translateX(-50%);
  width: max-content;
  max-width: calc(100% - 16px);
  overflow-x: auto;
  scrollbar-width: none;
  display: inline-flex;
  align-items: center;
  gap: 2px;
  height: 34px;
  padding: 0 6px;
  border-radius: 10px;
  border: 1px solid var(--border);
  background: color-mix(in srgb, var(--bg-elevated) 90%, transparent);
  backdrop-filter: blur(12px);
  box-shadow: 0 6px 20px rgba(0, 0, 0, 0.2);
  z-index: 20;
}}

.image-controls::-webkit-scrollbar {{
  display: none;
}}

.image-controls .btn {{
  white-space: nowrap;
  flex-shrink: 0;
}}

.img-zoom-label {{
  font-size: 11.5px;
  line-height: 1;
  height: 26px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 1px 4px 0;
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  color: var(--fg);
  min-width: 48px;
  white-space: nowrap;
  flex-shrink: 0;
}}

.img-dock-gap {{
  width: 8px;
  flex-shrink: 0;
}}

.img-ext-wrap {{
  display: inline-flex;
  align-items: center;
}}

/* Left/Right clickable stage edge zones + subtle hover side chevrons */
.img-edge-zone {{
  position: absolute;
  top: 0;
  bottom: 58px;
  width: 18%;
  min-width: 56px;
  max-width: 120px;
  display: flex;
  align-items: center;
  padding: 0 14px;
  cursor: pointer;
  z-index: 15;
}}

.img-edge-zone.left {{ left: 0; justify-content: flex-start; }}
.img-edge-zone.right {{ right: 0; justify-content: flex-end; }}
.img-edge-zone.hidden {{ display: none; }}
.img-edge-zone.disabled {{ cursor: default; pointer-events: none; }}

.img-edge-pill {{
  width: 34px;
  height: 34px;
  border-radius: 999px;
  border: 1px solid var(--border);
  background: color-mix(in srgb, var(--bg-elevated) 84%, transparent);
  backdrop-filter: blur(10px);
  color: var(--fg);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  box-shadow: 0 4px 16px rgba(0, 0, 0, 0.2);
  opacity: 0.26;
  transform: scale(0.95);
  transition: opacity 0.14s ease, transform 0.14s ease, background 0.12s ease;
}}

.img-edge-pill svg {{ display: block; }}

.img-edge-zone:hover .img-edge-pill {{
  opacity: 1;
  transform: scale(1);
  background: var(--bg-elevated);
}}

.img-edge-zone.disabled .img-edge-pill {{
  opacity: 0;
}}

/* Floating link hover tooltip (near cursor) */
.link-tooltip {{
  position: fixed;
  z-index: 300;
  pointer-events: none;
  max-width: 440px;
  padding: 4px 9px;
  border-radius: 6px;
  border: 1px solid var(--border);
  background: color-mix(in srgb, var(--bg-elevated) 96%, transparent);
  backdrop-filter: blur(10px);
  color: var(--fg);
  font-family: var(--font-mono);
  font-size: 11.5px;
  line-height: 1.35;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  box-shadow: 0 4px 14px rgba(0, 0, 0, 0.18);
  opacity: 0;
  visibility: hidden;
  transition: opacity 0.08s ease;
}}

.link-tooltip.show {{
  opacity: 1;
  visibility: visible;
}}

/* Custom Fluent/HIG context menu */
.ctx-menu {{
  position: fixed;
  z-index: 400;
  min-width: 176px;
  max-width: 260px;
  max-height: calc(100vh - 56px);
  overflow-y: auto;
  padding: 4px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: color-mix(in srgb, var(--bg-elevated) 96%, transparent);
  backdrop-filter: blur(14px);
  box-shadow: 0 8px 28px rgba(0, 0, 0, 0.24);
  display: none;
  flex-direction: column;
  gap: 1px;
  user-select: none;
}}

.ctx-menu.open {{
  display: flex;
}}

.ctx-item {{
  appearance: none;
  border: 0;
  background: transparent;
  color: var(--fg);
  font-family: var(--font-sans);
  font-size: 12.5px;
  text-align: left;
  padding: 6px 10px;
  border-radius: 5px;
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 14px;
  transition: background 0.08s ease;
}}

.ctx-item:hover:not(:disabled) {{
  background: var(--bg-subtle);
}}

.ctx-item:disabled {{
  color: var(--fg-muted);
  opacity: 0.45;
  cursor: default;
}}

.ctx-item .ctx-hint {{
  font-size: 11px;
  color: var(--fg-muted);
  font-family: var(--font-mono);
}}

.ctx-sep {{
  height: 1px;
  background: var(--border);
  margin: 4px 6px;
}}

.ctx-section {{
  font-size: 11px;
  font-weight: 600;
  color: var(--fg-muted);
  padding: 5px 10px 3px;
}}

.ctx-item.danger {{
  color: var(--caution);
}}

/* Windows 11 Notepad Fluent 2 Find Bar */
.find-bar {{
  position: fixed;
  top: 74px;
  right: 16px;
  z-index: 250;
  width: min(460px, calc(100vw - 32px));
  display: none;
  align-items: center;
  gap: 4px;
  padding: 6px 8px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: color-mix(in srgb, var(--bg-elevated) 96%, transparent);
  backdrop-filter: blur(16px);
  box-shadow: 0 8px 28px rgba(0, 0, 0, 0.28);
  user-select: none;
}}

.find-bar.open {{
  display: flex;
}}

.find-input-wrap {{
  flex: 1;
  min-width: 140px;
  height: 32px;
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 0 6px 0 10px;
  border-radius: 5px;
  background: var(--bg);
  border: 1px solid var(--border);
  border-bottom: 2px solid color-mix(in srgb, var(--fg-muted) 45%, var(--border));
  transition: border-color 0.12s ease;
}}

.find-input-wrap:focus-within {{
  border-bottom-color: var(--accent);
}}

.find-input {{
  flex: 1;
  min-width: 0;
  border: 0;
  outline: 0;
  background: transparent;
  color: var(--fg);
  font-family: var(--font-sans);
  font-size: 13px;
  line-height: 1.3;
}}

.find-input::placeholder {{
  color: var(--fg-muted);
}}

.find-count {{
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--fg-muted);
  white-space: nowrap;
  padding: 0 2px;
}}

.find-count.no-match {{
  color: var(--caution);
}}

.find-inner-btn {{
  appearance: none;
  border: 0;
  background: transparent;
  color: var(--fg-muted);
  width: 22px;
  height: 22px;
  padding: 0;
  border-radius: 4px;
  display: none;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  flex-shrink: 0;
}}

.find-inner-btn.visible {{
  display: inline-flex;
}}

.find-inner-btn:hover {{
  background: var(--bg-subtle);
  color: var(--fg);
}}

.find-search-icon {{
  width: 20px;
  height: 20px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  color: var(--fg-muted);
  flex-shrink: 0;
}}

.find-icon-btn {{
  appearance: none;
  border: 0;
  background: transparent;
  color: var(--fg-muted);
  width: 30px;
  height: 30px;
  padding: 0;
  border-radius: 5px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  flex-shrink: 0;
  transition: background 0.1s ease, color 0.1s ease;
}}

.find-icon-btn:hover:not(:disabled) {{
  background: var(--bg-subtle);
  color: var(--fg);
}}

.find-icon-btn:disabled {{
  opacity: 0.35;
  cursor: default;
}}

.find-icon-btn.active {{
  color: var(--accent);
  background: var(--accent-soft);
}}

.find-opts-pop {{
  position: fixed;
  z-index: 260;
  min-width: 176px;
  padding: 4px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: color-mix(in srgb, var(--bg-elevated) 96%, transparent);
  backdrop-filter: blur(14px);
  box-shadow: 0 8px 24px rgba(0, 0, 0, 0.24);
  display: none;
  flex-direction: column;
  gap: 2px;
  user-select: none;
}}

.find-opts-pop.open {{
  display: flex;
}}

.find-opt-item {{
  appearance: none;
  border: 0;
  background: transparent;
  color: var(--fg);
  font-family: var(--font-sans);
  font-size: 12.5px;
  padding: 6px 10px;
  border-radius: 5px;
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}}

.find-opt-item:hover {{
  background: var(--bg-subtle);
}}

.find-opt-check {{
  width: 14px;
  text-align: center;
  color: var(--accent);
  font-weight: 700;
}}

::highlight(mdview-find) {{
  background-color: rgba(245, 190, 40, 0.32);
  color: inherit;
}}

::highlight(mdview-find-active) {{
  background-color: rgba(255, 160, 20, 0.78);
  color: #111317;
}}

.markdown-body kbd {{
  font-family: var(--font-mono);
  font-size: 0.82em;
  padding: 2px 6px;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--bg-elevated);
  box-shadow: inset 0 -1px 0 var(--border);
}}

.markdown-body details {{
  margin: 0 0 1em;
  padding: 10px 14px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--bg-elevated);
}}

.markdown-body summary {{
  cursor: pointer;
  font-weight: 600;
}}

.markdown-body .footnotes {{
  margin-top: 2.5em;
  padding-top: 1em;
  border-top: 1px solid var(--border);
  font-size: 0.88em;
  color: var(--fg-muted);
}}

/* Minimal Flat Welcome Screen (zero nested boxes) */
.welcome {{
  max-width: 480px;
  margin: 14vh auto 0;
  padding: 16px 20px;
  text-align: center;
}}

.welcome h1 {{
  border: 0;
  margin: 0 0 8px;
  font-size: 20px;
  font-weight: 700;
  letter-spacing: -0.02em;
}}

.welcome p {{
  color: var(--fg-muted);
  font-size: 13.5px;
  margin: 0 0 28px;
}}

.welcome .shortcuts {{
  max-width: 400px;
  margin: 0 auto;
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 9px 30px;
  text-align: left;
  font-size: 12.5px;
}}

.welcome .shortcut-row {{
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  color: var(--fg-muted);
}}

.welcome .shortcut-row kbd {{
  font-family: var(--font-mono);
  font-size: 11.5px;
  line-height: 1;
  color: var(--fg);
  opacity: 0.72;
  padding: 0;
  border: 0;
  background: transparent;
  box-shadow: none;
  white-space: nowrap;
}}

/* Drag overlay */
.drop-overlay {{
  position: fixed;
  inset: 0;
  z-index: 200;
  background: color-mix(in srgb, var(--bg) 82%, transparent);
  backdrop-filter: blur(6px);
  display: none;
  align-items: center;
  justify-content: center;
  pointer-events: none;
}}

body.dragging .drop-overlay {{
  display: flex;
}}

.drop-box {{
  padding: 28px 44px;
  border: 2px dashed var(--accent);
  border-radius: 14px;
  background: var(--bg-elevated);
  color: var(--accent);
  font-size: 16px;
  font-weight: 600;
}}

/* Toast */
.toast {{
  position: fixed;
  bottom: 18px;
  right: 18px;
  z-index: 150;
  background: var(--bg-elevated);
  color: var(--fg);
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 8px 14px;
  max-width: calc(100vw - 36px);
  overflow-wrap: anywhere;
  font-size: 12.5px;
  box-shadow: var(--shadow);
  opacity: 0;
  transform: translateY(8px);
  transition: opacity 0.18s ease, transform 0.18s ease;
  pointer-events: none;
}}

.toast.show {{
  opacity: 1;
  transform: translateY(0);
}}

/* Syntect light & dark syntax colors (isolated by effective theme to prevent auto+dark leak) */
:root[data-theme="light"] {{
{light_sy}
}}

@media (prefers-color-scheme: light) {{
  :root:not([data-theme="dark"]) {{
{light_sy}
  }}
}}

@media (prefers-color-scheme: dark) {{
  :root:not([data-theme="light"]) {{
{dark_sy}
  }}
}}

:root[data-theme="dark"] {{
{dark_sy}
}}

@media print {{
  :root, :root[data-theme="dark"], :root[data-theme="light"] {{
    color-scheme: light;
    --bg: #ffffff;
    --bg-elevated: #f6f7f9;
    --bg-subtle: #f1f3f6;
    --fg: #1b1f24;
    --fg-muted: #59636e;
    --border: #dfe4ea;
    --code-bg: #f4f6f8;
    --table-stripe: #f8fafc;
{light_sy}
  }}
  body::after, .topbar, .docbar, .tabbar, .toc-sidebar, .toc-resizer, .resize-edge,
  .find-bar, .find-opts-pop, .copy-code-btn, .code-gutter, .toast, .ctx-menu, .link-tooltip, .pill-tip,
  .image-controls, .img-edge-zone, .drop-overlay {{ display: none !important; }}
  html, body, .layout, .main-scroll {{ height: auto !important; min-height: 0 !important; overflow: visible !important; display: block !important; background: #ffffff; color: #1b1f24; }}
  .main-scroll {{ padding: 0; }}
  .markdown-body {{ max-width: none; }}
  .table-wrap, .code-viewer {{ overflow: visible !important; }}
  .image-stage, body.has-tabs .image-stage {{ height: auto !important; overflow: visible !important; }}
  .image-viewport {{ padding: 0 !important; overflow: visible !important; }}
  #mdview-ui-image-view-el {{ transform: none !important; max-width: 100% !important; max-height: 95vh !important; box-shadow: none !important; }}
  .markdown-body pre, .markdown-body pre code,
  .markdown-body .code-viewer .code-pre, .markdown-body .code-viewer .code-pre code {{ white-space: pre-wrap !important; overflow-wrap: anywhere !important; }}
}}
{UX_CSS}
</style>
</head>
<body class="{body_class}">
  <div class="resize-edge resize-n" data-resize="n"></div>
  <div class="resize-edge resize-s" data-resize="s"></div>
  <div class="resize-edge resize-w" data-resize="w"></div>
  <div class="resize-edge resize-e" data-resize="e"></div>
  <div class="resize-edge resize-nw" data-resize="nw"></div>
  <div class="resize-edge resize-ne" data-resize="ne"></div>
  <div class="resize-edge resize-sw" data-resize="sw"></div>
  <div class="resize-edge resize-se" data-resize="se"></div>

  <header class="topbar" id="mdview-ui-topbar">
    <div class="topbar-left" id="mdview-ui-drag-region">
      <div class="r1-band r1-nav">
        <button class="btn" id="mdview-ui-btn-toc" data-tip="목차 토글" data-key="Ctrl+B" aria-label="목차 토글">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><rect x="2" y="2.8" width="12" height="10.4" rx="1.6" stroke="currentColor" stroke-width="1.3"/><path d="M5.8 2.8v10.4" stroke="currentColor" stroke-width="1.3"/></svg>
        </button>
        <button class="btn" id="mdview-ui-btn-back" data-tip-mode="pill" data-tip="이전 문서" data-key="Alt+←" aria-label="이전 문서" disabled>
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M10 3.5 5.5 8l4.5 4.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>
        </button>
        <button class="btn" id="mdview-ui-btn-forward" data-tip-mode="pill" data-tip="다음 문서" data-key="Alt+→" aria-label="다음 문서" disabled>
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M6 3.5 10.5 8 6 12.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>
        </button>
      </div>
      <div class="tabs-wrap" id="mdview-ui-tabs-wrap">
        <nav class="tabbar" id="mdview-ui-tabbar" aria-label="열린 문서 탭"></nav>
        <div class="tabs-track" id="mdview-ui-tabs-track"><div class="tabs-thumb" id="mdview-ui-tabs-thumb"></div></div>
      </div>
      <div class="r1-band r1-open">
        <button class="btn" id="mdview-ui-btn-open" data-tip="열기" data-key="Ctrl+O" aria-label="파일 열기">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M8 3.2v9.6M3.2 8h9.6" stroke="currentColor" stroke-width="1.45" stroke-linecap="round"/></svg>
        </button>
      </div>
      <span class="doc-title" id="mdview-ui-doc-title" title="{path_title}" hidden>{title_text}</span>
      <span class="doc-meta" id="mdview-ui-doc-meta" hidden>{meta_text}</span>
    </div>
    <div class="topbar-right">
      <div class="r1-band r1-right-band">
        <span class="mem-badge" id="mdview-ui-mem-badge" data-tip="총 메모리 (본체 + WebView2)" data-key="">RAM --</span>
        <span class="win-sep"></span>
      </div>
      <div class="win-controls">
        <button class="win-btn" id="mdview-ui-btn-win-min" aria-label="최소화">
          <svg width="10" height="10" viewBox="0 0 10 10"><path d="M1 5h8" stroke="currentColor" stroke-width="1.1"/></svg>
        </button>
        <button class="win-btn" id="mdview-ui-btn-win-max" aria-label="최대화">
          <svg id="mdview-ui-ico-max" width="10" height="10" viewBox="0 0 10 10" fill="none">{max_icon_inner}</svg>
        </button>
        <button class="win-btn win-btn-close" id="mdview-ui-btn-win-close" aria-label="닫기">
          <svg width="10" height="10" viewBox="0 0 10 10"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7" stroke="currentColor" stroke-width="1.15"/></svg>
        </button>
      </div>
    </div>
  </header>

  <div class="docbar" id="mdview-ui-docbar">
    <div class="doc-tools">
      <div class="zoom-pair doc-only">
        <button class="btn btn-zoom" id="mdview-ui-btn-zoom-out" data-tip="축소" data-key="Ctrl+-" aria-label="축소">
          <svg width="20" height="14" viewBox="0 0 20 14" fill="none"><path d="M2.4 11.4 6.1 2.6l3.7 8.8M3.7 8.6h4.8M12.3 7h5.3" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>
        </button>
        <button class="btn btn-zoom" id="mdview-ui-btn-zoom-in" data-tip="확대" data-key="Ctrl++" aria-label="확대">
          <svg width="20" height="14" viewBox="0 0 20 14" fill="none"><path d="M2.4 11.4 6.1 2.6l3.7 8.8M3.7 8.6h4.8M12.3 7h5.3M14.95 4.35v5.3" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>
        </button>
      </div>
      <button class="btn doc-only" id="mdview-ui-btn-find" data-tip="문서 내 찾기" data-key="Ctrl+F" aria-label="문서 내 찾기">
        <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><circle cx="7.3" cy="7.5" r="4.2" stroke="currentColor" stroke-width="1.35"/><path d="M10.4 10.6 13.5 13.7" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/></svg>
      </button>
      <button class="btn doc-only" id="mdview-ui-btn-reload" data-tip="새로고침" data-key="Ctrl+R" aria-label="새로고침">
        <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M12.9 8a4.9 4.9 0 1 1-1.3-3.35M12.9 2.8v2.6h-2.6" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>
      </button>
      <button class="btn btn-theme-toggle" id="mdview-ui-btn-theme" data-tip-mode="pill" data-tip="테마 전환" data-key="Ctrl+T" aria-label="테마 전환">
        <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M12.6 9.8A5.4 5.4 0 0 1 6.2 3.4a5.4 5.4 0 1 0 6.4 6.4Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/></svg>
      </button>
      <button class="btn doc-only" id="mdview-ui-btn-edit" data-tip="수정" data-key="Ctrl+E" aria-label="수정"{edit_disabled_attr}>
        <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M9.5 2.5H4.2A1.7 1.7 0 0 0 2.5 4.2v7.6a1.7 1.7 0 0 0 1.7 1.7h7.6a1.7 1.7 0 0 0 1.7-1.7V6.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/><path d="M11.8 2.2a1.35 1.35 0 0 1 1.9 1.9L8.1 9.7 5.8 10.2l.5-2.3 5.5-5.7Z" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>
        <svg width="8" height="8" viewBox="0 0 8 8" fill="none" style="opacity:0.7"><path d="M1.8 3 4 5.2 6.2 3" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/></svg>
      </button>
    </div>
  </div>

  <div class="layout">
    <aside class="toc-sidebar" id="mdview-ui-toc-sidebar">
      <div class="toc-heading">Contents</div>
      <ul class="toc-list" id="mdview-ui-toc-list">{toc_html}</ul>
    </aside>
    <div class="toc-resizer" id="mdview-ui-toc-resizer" title="드래그하여 목차 너비 조절 (더블클릭: 기본값)"></div>
    <main class="main-scroll" id="mdview-ui-main-scroll" tabindex="-1">
      <article class="markdown-body" id="mdview-ui-md-content">{body_html}</article>
    </main>
    <section class="image-stage" id="mdview-ui-image-stage" aria-label="이미지 뷰어">
      <div class="img-edge-zone left hidden" id="mdview-ui-img-edge-prev" aria-label="이전 이미지">
        <span class="img-edge-pill"><svg width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M10.2 3.2 5.4 8l4.8 4.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg></span>
      </div>
      <div class="img-edge-zone right hidden" id="mdview-ui-img-edge-next" aria-label="다음 이미지">
        <span class="img-edge-pill"><svg width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M5.8 3.2 10.6 8l-4.8 4.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg></span>
      </div>
      <div class="image-viewport" id="mdview-ui-image-viewport">
        <img id="mdview-ui-image-view-el" alt="" draggable="false">
        <p class="image-error" id="mdview-ui-image-error" role="status" hidden>이미지를 불러올 수 없습니다. 파일이나 주소를 확인하세요.</p>
      </div>
      <div class="image-controls" id="mdview-ui-image-controls">
        <button class="btn" id="mdview-ui-img-zoom-out" data-tip="축소" data-key="-" aria-label="축소">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M3.5 8h9" stroke="currentColor" stroke-width="1.45" stroke-linecap="round"/></svg>
        </button>
        <span class="img-zoom-label" id="mdview-ui-img-zoom-label" data-tip="현재 배율" data-key="화면 맞춤">100%</span>
        <button class="btn" id="mdview-ui-img-zoom-in" data-tip="확대" data-key="+" aria-label="확대">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M8 3.2v9.6M3.2 8h9.6" stroke="currentColor" stroke-width="1.45" stroke-linecap="round"/></svg>
        </button>
        <span class="img-dock-gap"></span>
        <button class="btn" id="mdview-ui-img-fit" data-tip="화면 맞춤" data-key="0" aria-label="화면 맞춤">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M2.5 5.5V3a.5.5 0 0 1 .5-.5h2.5M10.5 2.5H13a.5.5 0 0 1 .5.5v2.5M13.5 10.5V13a.5.5 0 0 1-.5.5h-2.5M5.5 13.5H3a.5.5 0 0 1-.5-.5v-2.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>
        </button>
        <button class="btn" id="mdview-ui-img-actual" data-tip="원본 크기 1:1" data-key="1" aria-label="원본 크기 1:1">
          <svg width="18" height="14" viewBox="0 0 18 14" fill="none"><path d="M3.8 10.8V3.2L2.2 4.5M14.8 10.8V3.2l-1.6 1.3" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/><circle cx="9.2" cy="5.2" r="0.9" fill="currentColor"/><circle cx="9.2" cy="8.8" r="0.9" fill="currentColor"/></svg>
        </button>
        <button class="btn mdview-img-checker-btn" id="mdview-ui-img-checker" data-tip="투명 배경 격자" data-key="" aria-label="투명 배경 격자" aria-pressed="false">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><rect x="2" y="2" width="12" height="12" rx="1.6" stroke="currentColor" stroke-width="1.25"/><rect x="3" y="3" width="5" height="5" fill="currentColor" opacity="0.55"/><rect x="8" y="8" width="5" height="5" fill="currentColor" opacity="0.55"/></svg>
        </button>
        <span class="mdview-img-gallery-group hidden" id="mdview-ui-img-gallery-group">
          <span class="img-dock-gap"></span>
          <button class="btn" id="mdview-ui-img-gallery-prev" data-tip="이전 이미지" data-key="←" aria-label="이전 이미지">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M10 3.5 5.5 8l4.5 4.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>
          </button>
          <span class="mdview-img-gallery-count" id="mdview-ui-img-gallery-count"></span>
          <button class="btn" id="mdview-ui-img-gallery-next" data-tip="다음 이미지" data-key="→" aria-label="다음 이미지">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M6 3.5 10.5 8 6 12.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>
          </button>
        </span>
        <span class="img-ext-wrap" id="mdview-ui-img-open-ext-wrap">
          <span class="img-dock-gap"></span>
          <button class="btn" id="mdview-ui-img-open-ext" data-tip="기본 앱으로 열기" data-key="" aria-label="기본 앱으로 열기">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M9.5 2.5h4v4M13.5 2.5 7.5 8.5M12 9v3a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 12V5.5A1.5 1.5 0 0 1 4 4h3" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>
          </button>
        </span>
      </div>
    </section>
  </div>

  <div class="drop-overlay"><div class="drop-box">여기에 .md, 코드 또는 이미지 파일을 놓으면 바로 열립니다.</div></div>
  <div class="find-bar" id="mdview-ui-find-bar" role="search" aria-label="문서 내 검색">
    <div class="find-input-wrap">
      <input class="find-input" id="mdview-ui-find-input" type="text" placeholder="찾기" spellcheck="false" autocomplete="off">
      <span class="find-count" id="mdview-ui-find-count"></span>
      <button type="button" class="find-inner-btn" id="mdview-ui-find-clear" title="검색어 지우기" aria-label="검색어 지우기">
        <svg width="11" height="11" viewBox="0 0 12 12" fill="none"><path d="M2.2 2.2l7.6 7.6M9.8 2.2l-7.6 7.6" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/></svg>
      </button>
      <span class="find-search-icon" aria-hidden="true">
        <svg width="13" height="13" viewBox="0 0 16 16" fill="none"><circle cx="7" cy="7" r="4.8" stroke="currentColor" stroke-width="1.4"/><path d="M10.7 10.7L14 14" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>
      </span>
    </div>
    <button type="button" class="find-icon-btn" id="mdview-ui-find-next" title="다음 찾기 (Enter / F3)" aria-label="다음 찾기">
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M8 3v10M4 9l4 4 4-4" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>
    </button>
    <button type="button" class="find-icon-btn" id="mdview-ui-find-prev" title="이전 찾기 (Shift+Enter / Shift+F3)" aria-label="이전 찾기">
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M8 13V3M4 7l4-4 4 4" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>
    </button>
    <button type="button" class="find-icon-btn" id="mdview-ui-find-opts-btn" title="검색 옵션" aria-label="검색 옵션">
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M2.5 5h11M2.5 11h11" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/><circle cx="10" cy="5" r="1.8" fill="var(--bg-elevated)" stroke="currentColor" stroke-width="1.3"/><circle cx="6" cy="11" r="1.8" fill="var(--bg-elevated)" stroke="currentColor" stroke-width="1.3"/></svg>
    </button>
    <button type="button" class="find-icon-btn" id="mdview-ui-find-close" title="닫기 (Esc)" aria-label="닫기">
      <svg width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M2 2l8 8M10 2l-8 8" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/></svg>
    </button>
  </div>
  <div class="find-opts-pop" id="mdview-ui-find-opts-pop" role="menu">
    <button type="button" class="find-opt-item" id="mdview-ui-find-opt-case"><span>대/소문자 구분 (Aa)</span><span class="find-opt-check" id="mdview-ui-find-opt-case-chk"></span></button>
    <button type="button" class="find-opt-item" id="mdview-ui-find-opt-word"><span>단어 전체 일치</span><span class="find-opt-check" id="mdview-ui-find-opt-word-chk"></span></button>
  </div>
  <div class="link-tooltip" id="mdview-ui-link-tooltip"></div>
  <div class="pill-tip" id="mdview-ui-pill-tip" role="tooltip"></div>
  <div class="ctx-menu" id="mdview-ui-edit-menu" role="menu"></div>
  <div class="ctx-menu" id="mdview-ui-ctx-menu" role="menu"></div>
  <div class="toast" id="mdview-ui-toast"></div>

<script>{UX_JS}</script>
<script>
(() => {{
  const root = document.documentElement;
  // Keep app nodes separate even if a document uses an ID with our reserved prefix.
  const uiElements = new Map(Array.from(
    document.querySelectorAll('[id^="mdview-ui-"]:not(.markdown-body *)'),
    (el) => [el.id, el]
  ));
  const ui = (id) => uiElements.get(id);
  const writeSetting = (key, value) => {{
    try {{ localStorage.setItem(key, value); }} catch {{ /* Storage may be unavailable. */ }}
  }};
  let zoom = parseFloat(root.style.getPropertyValue('--doc-zoom')) || 1;
  let theme = root.dataset.theme || 'auto';
  let tocOpen = readSetting('mdview_toc') === '1';
  let navState = {{ canBack: false, canForward: false }};
  let isImageTab = document.body.classList.contains('is-image-tab');
  let isCodeTab = document.body.classList.contains('is-code-tab');
  let hasLocalFile = {has_local_file};
  let editorInfo = {init_editor_json};
  let activeTabId = {active_tab_id_json};
  const mainScrollEl = ui('mdview-ui-main-scroll');
  function getDocScrollY() {{
    return mainScrollEl ? mainScrollEl.scrollTop : window.scrollY;
  }}
  function setDocScrollY(y, smooth) {{
    const top = Math.max(0, Number(y) || 0);
    if (mainScrollEl) {{
      mainScrollEl.scrollTo({{ top, behavior: smooth ? 'smooth' : 'auto' }});
    }} else {{
      window.scrollTo({{ top, behavior: smooth ? 'smooth' : 'auto' }});
    }}
  }}
  window.__mdviewGetScrollY = getDocScrollY;

  let renderGeneration = 0;
  let pendingRestoreScrollY = null;
  let pendingRestoreFragment = null;
  function cancelPendingScrollRestore() {{
    pendingRestoreScrollY = null;
    pendingRestoreFragment = null;
  }}
  function scheduleScrollRestore(y) {{
    pendingRestoreFragment = null;
    if (typeof y !== 'number' || !Number.isFinite(y) || y <= 0) {{
      pendingRestoreScrollY = null;
      return;
    }}
    pendingRestoreScrollY = y;
    setDocScrollY(y, false);
    requestAnimationFrame(() => {{
      if (pendingRestoreScrollY !== null) setDocScrollY(pendingRestoreScrollY, false);
    }});
  }}
  function reapplyPendingScrollRestore() {{
    if (pendingRestoreFragment !== null) {{
      scrollToFragment(pendingRestoreFragment, false, true);
      return;
    }}
    if (pendingRestoreScrollY !== null) {{
      setDocScrollY(pendingRestoreScrollY, false);
    }}
  }}
  if (mainScrollEl) {{
    mainScrollEl.addEventListener('wheel', cancelPendingScrollRestore, {{ passive: true }});
    mainScrollEl.addEventListener('pointerdown', cancelPendingScrollRestore, {{ passive: true }});
    mainScrollEl.addEventListener('touchstart', cancelPendingScrollRestore, {{ passive: true }});
  }}
  let activeImage = {{
    src: {init_img_src_json},
    pathDisplay: {init_img_path_json},
    isLocal: {init_img_local},
    baseMeta: ui('mdview-ui-doc-meta')?.textContent || '',
    loadedMeta: '',
    scale: 1,
    fitScale: 1,
    panX: 0,
    panY: 0,
    fitMode: true,
  }};
  const initialFragment = {init_fragment_json};

  const MD_EXTS = new Set(['md', 'markdown', 'mdown', 'mkd']);
  const IMG_EXTS = new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'bmp', 'ico', 'avif']);
  const CODE_EXTS = new Set([
    'js','mjs','cjs','ts','mts','cts','jsx','tsx','json','jsonc','jsonl',
    'py','pyw','pyi','rs','toml','yaml','yml','xml','html','htm','css','scss','sass','less',
    'sql','sh','bash','zsh','fish','ps1','psm1','psd1','bat','cmd','ini','cfg','conf','env',
    'properties','log','csv','tsv','c','h','cpp','cc','cxx','hpp','hh','cs','java','kt','kts',
    'go','rb','php','lua','swift','dart','r','pl','zig','nim','vue','svelte','astro',
    'graphql','gql','proto','diff','patch','txt','gitignore','gitattributes','editorconfig','dockerignore','lock'
  ]);
  const CODE_NAMES = new Set([
    'makefile','dockerfile','license','readme','.gitignore','.gitattributes',
    '.editorconfig','.env','.env.local','.env.example','.dockerignore'
  ]);

  function safeDecode(s) {{
    try {{ return decodeURIComponent(s); }} catch {{ return s; }}
  }}

  const XLINK_NS = 'http://www.w3.org/1999/xlink';

  function closestLink(target, scope) {{
    const a = target?.closest?.('a');
    if (!a || (scope && !scope.contains(a))) return null;
    return a.hasAttribute('href') || a.hasAttributeNS?.(XLINK_NS, 'href') || a.hasAttribute('xlink:href')
      ? a : null;
  }}

  function rawAnchorHref(a) {{
    return a.getAttribute('href') ?? a.getAttributeNS?.(XLINK_NS, 'href') ?? a.getAttribute('xlink:href') ?? '';
  }}

  function resolveAnchorHref(a) {{
    if (!a) return '';
    if (typeof a.href === 'string' && a.hasAttribute('href')) return a.href;
    const raw = rawAnchorHref(a) || a.href?.baseVal;
    if (!raw) return '';
    try {{ return new URL(raw, document.baseURI).href; }} catch {{ return raw; }}
  }}

  function parseMdlocalUrl(url) {{
    if (typeof url !== 'string') return null;
    const prefix = 'http://mdlocal.localhost/';
    if (!url.startsWith(prefix)) return null;
    let rest = url.slice(prefix.length);

    let fragment = '';
    const hashIdx = rest.indexOf('#');
    if (hashIdx >= 0) {{
      fragment = safeDecode(rest.slice(hashIdx + 1));
      rest = rest.slice(0, hashIdx);
    }}
    const qIdx = rest.indexOf('?');
    if (qIdx >= 0) rest = rest.slice(0, qIdx);

    let isUnc = false;
    let tail = null;
    if (rest.startsWith('__mdview_file__/')) tail = rest.slice('__mdview_file__/'.length);
    else if (rest.startsWith('__mdview_abs__/')) tail = rest.slice('__mdview_abs__/'.length);
    else if (rest.startsWith('__mdview_unc__/')) {{ isUnc = true; tail = rest.slice('__mdview_unc__/'.length); }}
    else if (rest.startsWith('__mdview_abs_unc__/')) {{ isUnc = true; tail = rest.slice('__mdview_abs_unc__/'.length); }}
    else return null;

    const parts = tail.split('/').filter(Boolean).map(safeDecode);
    if (!parts.length) return null;

    let winPath = '';
    if (isUnc) {{
      winPath = '\\\\' + parts.join('\\');
    }} else if (parts[0].endsWith(':')) {{
      winPath = parts[0] + '\\' + parts.slice(1).join('\\');
    }} else {{
      winPath = parts.join('\\');
    }}
    const filename = parts[parts.length - 1] || winPath;
    const dotIdx = filename.lastIndexOf('.');
    const ext = dotIdx > 0 ? filename.slice(dotIdx + 1).toLowerCase() : '';
    return {{ winPath, filename, ext, fragment, isUnc }};
  }}

  function describeHref(rawHref, resolvedHref) {{
    if (rawHref.startsWith('#')) {{
      const dec = safeDecode(rawHref);
      return {{ kind: 'anchor', label: dec, copyText: dec, url: resolvedHref, rawHref }};
    }}
    const local = parseMdlocalUrl(resolvedHref || '');
    if (local) {{
      let kind = 'file';
      const lowerName = (local.filename || '').toLowerCase();
      if (MD_EXTS.has(local.ext)) kind = 'md';
      else if (IMG_EXTS.has(local.ext)) kind = 'image';
      else if (CODE_EXTS.has(local.ext) || CODE_NAMES.has(lowerName)) kind = 'code';
      const baseLabel = local.isUnc ? local.winPath : local.filename;
      const label = local.fragment ? `${{baseLabel}}#${{local.fragment}}` : baseLabel;
      return {{
        kind,
        label,
        copyText: local.winPath,
        url: resolvedHref,
        rawHref,
        filename: local.filename,
        fragment: local.fragment,
        isUnc: local.isUnc,
      }};
    }}
    const decoded = safeDecode(resolvedHref || rawHref);
    return {{ kind: 'external', label: decoded, copyText: resolvedHref || rawHref, url: resolvedHref || rawHref, rawHref }};
  }}

  async function copyTextToClipboard(text, okMsg) {{
    try {{
      await navigator.clipboard.writeText(text);
      showToast(okMsg || '복사됨');
    }} catch {{
      showToast('복사 실패');
    }}
  }}

  // ---- Floating hover tooltip next to cursor (2-B) ----
  const tooltipEl = ui('mdview-ui-link-tooltip');
  let hoveredLink = null;

  function positionTooltip(clientX, clientY) {{
    if (!tooltipEl) return;
    const pad = 10;
    const tw = tooltipEl.offsetWidth || 160;
    const th = tooltipEl.offsetHeight || 26;
    let x = clientX + 14;
    let y = clientY + 18;
    if (x + tw + pad > window.innerWidth) x = Math.max(pad, window.innerWidth - tw - pad);
    if (y + th + pad > window.innerHeight) y = Math.max(pad, clientY - th - 10);
    tooltipEl.style.left = `${{x}}px`;
    tooltipEl.style.top = `${{y}}px`;
  }}

  function showLinkTooltip(a, clientX, clientY) {{
    if (!tooltipEl || !a) return;
    const rawHref = rawAnchorHref(a);
    const info = describeHref(rawHref, resolveAnchorHref(a));
    const extraTitle = a.dataset.origTitle ?? a.getAttribute('title') ?? '';
    if (a.hasAttribute('title')) {{
      a.dataset.origTitle = extraTitle;
      a.removeAttribute('title');
    }}
    tooltipEl.textContent = extraTitle && extraTitle !== info.label
      ? `${{info.label}} · ${{extraTitle}}`
      : info.label;
    tooltipEl.classList.add('show');
    positionTooltip(clientX, clientY);
  }}

  function hideLinkTooltip() {{
    hoveredLink = null;
    if (tooltipEl) tooltipEl.classList.remove('show');
  }}

  document.addEventListener('mouseover', (e) => {{
    const a = closestLink(e.target, ui('mdview-ui-md-content'));
    if (a) {{
      hoveredLink = a;
      showLinkTooltip(a, e.clientX, e.clientY);
    }} else if (hoveredLink) {{
      hideLinkTooltip();
    }}
  }});

  document.addEventListener('mousemove', (e) => {{
    if (hoveredLink) positionTooltip(e.clientX, e.clientY);
  }});

  document.addEventListener('mouseout', (e) => {{
    if (hoveredLink && !closestLink(e.relatedTarget, ui('mdview-ui-md-content'))) {{
      hideLinkTooltip();
    }}
  }});

  const dismissPopupsOnScroll = () => {{
    hideLinkTooltip();
    closeCtxMenu();
    closeEditMenu();
    closeFindOpts();
  }};
  window.addEventListener('scroll', dismissPopupsOnScroll, {{ passive: true }});
  if (mainScrollEl) mainScrollEl.addEventListener('scroll', dismissPopupsOnScroll, {{ passive: true }});

  // ---- Custom Context Menu (1-A) ----
  const ctxMenuEl = ui('mdview-ui-ctx-menu');
  const editMenuEl = ui('mdview-ui-edit-menu');
  const editBtnEl = ui('mdview-ui-btn-edit');

  function closeEditMenu() {{
    if (editMenuEl) {{
      const hadFocus = editMenuEl.contains(document.activeElement);
      editMenuEl.classList.remove('open');
      editMenuEl.innerHTML = '';
      if (hadFocus && !isImageTab && mainScrollEl) {{
        mainScrollEl.focus({{ preventScroll: true }});
      }}
    }}
  }}

  function openEditMenu() {{
    if (!editMenuEl || !editBtnEl || !hasLocalFile || isImageTab) return;
    if (editMenuEl.classList.contains('open')) {{
      closeEditMenu();
      return;
    }}
    closeCtxMenu();
    closeFindOpts();
    hideLinkTooltip();
    editMenuEl.innerHTML = '';

    const appendBtn = (label, opts) => {{
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'ctx-item' + (opts?.danger ? ' danger' : '');
      if (opts?.title) btn.title = opts.title;
      const lbl = document.createElement('span');
      lbl.textContent = label;
      btn.appendChild(lbl);
      if (opts?.hint) {{
        const h = document.createElement('span');
        h.className = 'ctx-hint';
        h.textContent = opts.hint;
        btn.appendChild(h);
      }}
      btn.addEventListener('click', (ev) => {{
        ev.stopPropagation();
        closeEditMenu();
        opts?.action && opts.action();
      }});
      editMenuEl.appendChild(btn);
    }};

    const appendSep = () => {{
      const sep = document.createElement('div');
      sep.className = 'ctx-sep';
      editMenuEl.appendChild(sep);
    }};

    const customPath = editorInfo?.custom_path || '';
    const customName = editorInfo?.custom_name || '';
    const customExists = !!editorInfo?.custom_exists;
    if (customPath) {{
      appendBtn(`★ ${{customName || '저장된 앱'}}으로 열기`, {{
        hint: customExists ? '저장됨' : '경로 없음',
        title: customPath,
        action: () => post('edit_current', {{ mode: 'saved' }}),
      }});
      appendSep();
    }}

    appendBtn('메모장으로 열기', {{
      action: () => post('edit_current', {{ mode: 'notepad' }}),
    }});
    appendBtn('Windows 기본 앱으로 열기', {{
      action: () => post('edit_current', {{ mode: 'default' }}),
    }});

    appendSep();
    appendBtn('연결 프로그램 선택·저장...', {{
      action: () => post('edit_current', {{ mode: 'pick' }}),
    }});

    const detected = Array.isArray(editorInfo?.detected) ? editorInfo.detected : [];
    const extras = detected.filter((d) => d.path && d.path.toLowerCase() !== customPath.toLowerCase());
    if (extras.length) {{
      const sec = document.createElement('div');
      sec.className = 'ctx-section';
      sec.textContent = '설치된 편집기 (선택 시 저장)';
      editMenuEl.appendChild(sec);
      extras.forEach((ed) => {{
        appendBtn(ed.name, {{
          title: ed.path,
          action: () => post('edit_current', {{ mode: 'set_and_open', editor_path: ed.path }}),
        }});
      }});
    }}

    if (customPath) {{
      appendSep();
      appendBtn('저장된 연결 프로그램 지우기', {{
        danger: true,
        action: () => post('clear_custom_editor', null),
      }});
    }}

    editMenuEl.classList.add('open');
    const rect = editBtnEl.getBoundingClientRect();
    const pad = 8;
    const mw = editMenuEl.offsetWidth || 220;
    let x = rect.right - mw;
    let y = rect.bottom + 4;
    if (x < pad) x = pad;
    if (x + mw + pad > window.innerWidth) x = Math.max(pad, window.innerWidth - mw - pad);
    editMenuEl.style.left = `${{x}}px`;
    editMenuEl.style.top = `${{y}}px`;
    editMenuEl.style.maxHeight = `${{Math.max(120, window.innerHeight - y - 12)}}px`;
    const firstItem = editMenuEl.querySelector('.ctx-item:not(:disabled)');
    if (firstItem) firstItem.focus({{ preventScroll: true }});
  }}

  const handleMenuArrowKeys = (menuEl) => (e) => {{
    if (!menuEl || !menuEl.classList.contains('open')) return;
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    const items = Array.from(menuEl.querySelectorAll('.ctx-item:not(:disabled)'));
    if (!items.length) return;
    e.preventDefault();
    e.stopPropagation();
    const cur = items.indexOf(document.activeElement);
    const next = cur < 0
      ? (e.key === 'ArrowDown' ? 0 : items.length - 1)
      : (cur + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length;
    items[next].focus({{ preventScroll: true }});
    items[next].scrollIntoView({{ block: 'nearest' }});
  }};
  editMenuEl?.addEventListener('keydown', handleMenuArrowKeys(editMenuEl));
  ctxMenuEl?.addEventListener('keydown', handleMenuArrowKeys(ctxMenuEl));

  editBtnEl?.addEventListener('click', (e) => {{
    e.stopPropagation();
    openEditMenu();
  }});

  // ---- Built-in Windows 11 Notepad Fluent 2 Find Bar ----
  const findBarEl = ui('mdview-ui-find-bar');
  const findInputEl = ui('mdview-ui-find-input');
  const MAX_FIND_QUERY = 4096;
  if (findInputEl) findInputEl.maxLength = MAX_FIND_QUERY;
  const findCountEl = ui('mdview-ui-find-count');
  const findClearEl = ui('mdview-ui-find-clear');
  const findNextEl = ui('mdview-ui-find-next');
  const findPrevEl = ui('mdview-ui-find-prev');
  const findOptsBtnEl = ui('mdview-ui-find-opts-btn');
  const findOptsPopEl = ui('mdview-ui-find-opts-pop');
  const findCloseEl = ui('mdview-ui-find-close');
  const findCaseChkEl = ui('mdview-ui-find-opt-case-chk');
  const findWordChkEl = ui('mdview-ui-find-opt-word-chk');

  let findOpen = false;
  let findCaseSensitive = false;
  let findWholeWord = false;
  let findRanges = [];
  let findIndex = -1;
  let findTruncated = false;
  let findDebounce = null;

  function closeFindOpts() {{
    if (findOptsPopEl) findOptsPopEl.classList.remove('open');
  }}

  function syncFindOptUi() {{
    if (findCaseChkEl) findCaseChkEl.textContent = findCaseSensitive ? '✓' : '';
    if (findWordChkEl) findWordChkEl.textContent = findWholeWord ? '✓' : '';
    findOptsBtnEl?.classList.toggle('active', findCaseSensitive || findWholeWord);
  }}

  function clearFindHighlights() {{
    if (window.CSS && CSS.highlights) {{
      CSS.highlights.delete('mdview-find');
      CSS.highlights.delete('mdview-find-active');
    }}
  }}

  function isWordBoundaryChar(text, index) {{
    if (index < 0 || index >= text.length) return true;
    // A preceding astral letter ends in a low surrogate at hit - 1.
    if (index > 0 && /[\uDC00-\uDFFF]/.test(text[index]) && /[\uD800-\uDBFF]/.test(text[index - 1])) index--;
    const ch = String.fromCodePoint(text.codePointAt(index));
    return !/[\p{{L}}\p{{N}}\p{{M}}_]/u.test(ch);
  }}

  function scrollRangeIntoView(range) {{
    if (!range) return;
    cancelPendingScrollRestore();
    let node = range.startContainer;
    if (node.nodeType === Node.TEXT_NODE) node = node.parentElement;
    // Auto-open any ancestor <details> so the match is visible
    let cur = node;
    while (cur && cur !== document.body) {{
      if (cur.tagName === 'DETAILS' && !cur.open) cur.open = true;
      cur = cur.parentElement;
    }}
    // Scroll horizontal containers (e.g. wide code lines / tables) as well as vertical viewport
    const rect = range.getBoundingClientRect();
    if (node && rect && (rect.width > 0 || rect.height > 0)) {{
      const hScroll = node.closest('pre, .table-wrap, .code-viewer, .katex-display, .mdview-math-block');
      if (hScroll && hScroll.scrollWidth > hScroll.clientWidth) {{
        const cRect = hScroll.getBoundingClientRect();
        if (rect.left < cRect.left + 16 || rect.right > cRect.right - 16) {{
          hScroll.scrollLeft += rect.left - cRect.left - Math.max(24, hScroll.clientWidth * 0.25);
        }}
      }}
      if (mainScrollEl) {{
        const mRect = mainScrollEl.getBoundingClientRect();
        const targetY = mainScrollEl.scrollTop + (rect.top - mRect.top) - Math.max(36, mainScrollEl.clientHeight * 0.35);
        setDocScrollY(targetY, true);
        return;
      }}
      const topBarOffset = document.body.classList.contains('has-tabs') ? 96 : 64;
      const targetY = window.scrollY + rect.top - Math.max(topBarOffset, window.innerHeight * 0.35);
      window.scrollTo({{ top: Math.max(0, targetY), behavior: 'smooth' }});
    }} else if (node && node.scrollIntoView) {{
      node.scrollIntoView({{ block: 'center', inline: 'nearest', behavior: 'smooth' }});
    }}
  }}

  function paintFindHighlights(shouldScroll) {{
    clearFindHighlights();
    const total = findRanges.length;
    const query = findInputEl?.value || '';
    if (findClearEl) findClearEl.classList.toggle('visible', query.length > 0);
    if (findNextEl) findNextEl.disabled = total === 0;
    if (findPrevEl) findPrevEl.disabled = total === 0;

    if (!query) {{
      if (findCountEl) {{
        findCountEl.textContent = '';
        findCountEl.classList.remove('no-match');
      }}
      return;
    }}
    if (total === 0) {{
      if (findCountEl) {{
        findCountEl.textContent = '0/0';
        findCountEl.classList.add('no-match');
      }}
      return;
    }}
    if (findIndex < 0 || findIndex >= total) findIndex = 0;
    if (findCountEl) {{
      findCountEl.textContent = `${{findIndex + 1}}/${{total}}${{findTruncated ? '+' : ''}}`;
      findCountEl.classList.remove('no-match');
    }}

    const active = findRanges[findIndex];
    if (window.CSS && CSS.highlights && typeof Highlight !== 'undefined') {{
      const others = findRanges.filter((_, i) => i !== findIndex);
      if (others.length) CSS.highlights.set('mdview-find', new Highlight(...others));
      CSS.highlights.set('mdview-find-active', new Highlight(active));
    }} else if (shouldScroll && window.getSelection) {{
      const sel = window.getSelection();
      sel.removeAllRanges();
      sel.addRange(active);
    }}
    if (shouldScroll) scrollRangeIntoView(active);
  }}

  const FIND_BLOCK_TAGS = new Set([
    'P','DIV','LI','TD','TH','TR','H1','H2','H3','H4','H5','H6',
    'PRE','BLOCKQUOTE','DT','DD','SECTION','ARTICLE','SUMMARY','FIGCAPTION','BR','HR'
  ]);

  function escapeRegExp(s) {{
    return s.replace(/[.*+?^${{}}()|[\]\\]/g, '\\$&');
  }}

  function findSegmentForOffset(segs, offset) {{
    let lo = 0;
    let hi = segs.length - 1;
    while (lo <= hi) {{
      const mid = (lo + hi) >> 1;
      const seg = segs[mid];
      if (offset < seg.start) hi = mid - 1;
      else if (offset >= seg.end) lo = mid + 1;
      else return seg;
    }}
    return null;
  }}

  function normalizeFindText(raw, afterSpace) {{
    let text = raw.replace(/[ \t\r\n\f]+/g, ' ');
    if (afterSpace && text.startsWith(' ')) text = text.slice(1);
    if (text.length === raw.length) return {{ text }};

    // DOM Range offsets and regex indices are UTF-16 boundaries. Map both
    // ends of a collapsed space, including a run continued from another node.
    const normToRaw = new Uint32Array(text.length + 1);
    let pos = 0;
    for (let i = 0; i < raw.length; i++) {{
      const space = /[ \t\r\n\f]/.test(raw[i]);
      if (!space || !afterSpace) pos++;
      normToRaw[pos] = i + 1;
      afterSpace = space;
    }}
    return {{ text, normToRaw }};
  }}

  function runFind(shouldScroll, preserveIndex, dir = 1) {{
    const prevIndex = preserveIndex ? findIndex : -1;
    findRanges = [];
    findIndex = -1;
    findTruncated = false;
    const query = findInputEl?.value || '';
    const container = ui('mdview-ui-md-content');
    if (!findOpen || isImageTab || !container || !query || query.length > MAX_FIND_QUERY) {{
      paintFindHighlights(false);
      return;
    }}

    // Concatenate text nodes across inline spans (e.g. syntect <span> tokens and **bold** text),
    // inserting a non-matching sentinel between blocks and at explicit breaks.
    const segs = [];
    const chunks = [];
    let totalLen = 0;
    let lastBlock = null;
    let afterSpace = false;
    const walker = document.createTreeWalker(container, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT, {{
      acceptNode(node) {{
        if (node.nodeType === Node.ELEMENT_NODE) {{
          return node.tagName === 'BR' || node.tagName === 'HR' ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP;
        }}
        if (!node.nodeValue || !node.nodeValue.length) return NodeFilter.FILTER_REJECT;
        const p = node.parentElement;
        if (!p) return NodeFilter.FILTER_REJECT;
        if (p.closest('.copy-code-btn, .code-copy-btn, .code-gutter, .katex-mathml, script, style')) return NodeFilter.FILTER_REJECT;
        return NodeFilter.FILTER_ACCEPT;
      }},
    }});
    let n;
    while ((n = walker.nextNode())) {{
      if (n.nodeType === Node.ELEMENT_NODE) {{
        if (totalLen > 0) {{
          chunks.push('\u0000');
          totalLen += 1;
        }}
        lastBlock = null;
        afterSpace = false;
        continue;
      }}
      let blk = n.parentElement;
      while (blk && blk !== container && !FIND_BLOCK_TAGS.has(blk.tagName)) {{
        blk = blk.parentElement;
      }}
      if (lastBlock !== null && blk !== lastBlock) {{
        chunks.push('\u0000');
        totalLen += 1;
        afterSpace = false;
      }}
      lastBlock = blk;
      const literal = n.parentElement.closest?.('pre, code, .code-viewer');
      const {{ text, normToRaw }} = literal
        ? {{ text: n.nodeValue }}
        : normalizeFindText(n.nodeValue, afterSpace);
      if (normToRaw?.[0]) {{
        segs.at(-1).spaceEnd = {{ node: n, offset: normToRaw[0] }};
      }}
      if (!text) continue;
      afterSpace = !literal && text.endsWith(' ');
      segs.push({{ node: n, start: totalLen, end: totalLen + text.length, normToRaw }});
      chunks.push(text);
      totalLen += text.length;
    }}

    const fullText = chunks.join('');
    if (!fullText) {{
      paintFindHighlights(false);
      return;
    }}

    // RegExp matching operates directly in UTF-16 code units of fullText, avoiding İ length-shift bugs.
    let re;
    try {{
      re = new RegExp(escapeRegExp(query), findCaseSensitive ? 'gu' : 'giu');
    }} catch {{
      paintFindHighlights(false);
      return;
    }}
    const queryStartsWithWord = !isWordBoundaryChar(query, 0);
    const maxMatches = 2000;
    let m;
    while ((m = re.exec(fullText)) !== null) {{
      const hit = m.index;
      const end = hit + m[0].length;
      const cpStep = fullText.codePointAt(hit) > 0xFFFF ? 2 : 1;
      if (end <= hit) {{
        re.lastIndex = hit + cpStep;
        continue;
      }}
      if (findWholeWord) {{
        const leftOk = isWordBoundaryChar(fullText, hit - 1);
        const rightOk = isWordBoundaryChar(fullText, end);
        if (!leftOk || !rightOk) {{
          if (!leftOk && queryStartsWithWord) {{
            let skip = hit + cpStep;
            while (skip < fullText.length && !isWordBoundaryChar(fullText, skip)) {{
              skip += fullText.codePointAt(skip) > 0xFFFF ? 2 : 1;
            }}
            re.lastIndex = skip;
          }} else {{
            re.lastIndex = hit + cpStep;
          }}
          continue;
        }}
      }}
      if (findRanges.length >= maxMatches) {{
        findTruncated = true;
        break;
      }}
      const startSeg = findSegmentForOffset(segs, hit);
      const endSeg = findSegmentForOffset(segs, end - 1);
      if (startSeg && endSeg) {{
        try {{
          const r = document.createRange();
          const from = hit - startSeg.start;
          const to = end - endSeg.start;
          r.setStart(startSeg.node, startSeg.normToRaw?.[from] ?? from);
          if (end === endSeg.end && endSeg.spaceEnd) {{
            r.setEnd(endSeg.spaceEnd.node, endSeg.spaceEnd.offset);
          }} else {{
            r.setEnd(endSeg.node, endSeg.normToRaw?.[to] ?? to);
          }}
          findRanges.push(r);
        }} catch {{ /* Ignore stale DOM boundary */ }}
      }}
    }}

    if (findRanges.length > 0) {{
      findIndex = preserveIndex && prevIndex >= 0
        ? Math.min(prevIndex, findRanges.length - 1)
        : dir < 0 ? findRanges.length - 1 : 0;
    }}
    paintFindHighlights(shouldScroll);
  }}

  function stepFind(delta) {{
    if (!findOpen) {{
      openFindBar();
      return;
    }}
    if (findDebounce || !findRanges.length) {{
      clearTimeout(findDebounce);
      findDebounce = null;
      runFind(true, false, delta);
      return;
    }}
    findIndex = (findIndex + delta + findRanges.length) % findRanges.length;
    paintFindHighlights(true);
  }}

  function openFindBar() {{
    if (isImageTab || !document.body.classList.contains('has-doc')) return;
    closeCtxMenu();
    closeEditMenu();
    findOpen = true;
    document.body.classList.add('find-open');
    findBarEl?.classList.add('open');
    const sel = window.getSelection ? window.getSelection().toString().trim() : '';
    if (sel && sel.length <= 120 && !sel.includes('\n') && findInputEl) {{
      findInputEl.value = sel;
    }}
    if (findInputEl) {{
      findInputEl.focus();
      findInputEl.select();
    }}
    runFind(true);
  }}

  function closeFindBar() {{
    clearTimeout(findDebounce);
    findDebounce = null;
    findOpen = false;
    document.body.classList.remove('find-open');
    closeFindOpts();
    findBarEl?.classList.remove('open');
    clearFindHighlights();
    findRanges = [];
    findIndex = -1;
    findTruncated = false;
    if (!isImageTab && mainScrollEl) mainScrollEl.focus({{ preventScroll: true }});
  }}

  findInputEl?.addEventListener('input', () => {{
    clearTimeout(findDebounce);
    findDebounce = setTimeout(() => {{
      findDebounce = null;
      runFind(true, false);
    }}, 45);
  }});
  findInputEl?.addEventListener('keydown', (e) => {{
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === 'Enter') {{
      e.preventDefault();
      stepFind(e.shiftKey ? -1 : 1);
    }} else if (e.key === 'Escape') {{
      e.preventDefault();
      closeFindBar();
    }}
  }});
  findClearEl?.addEventListener('click', () => {{
    if (findInputEl) {{
      findInputEl.value = '';
      findInputEl.focus();
    }}
    runFind(false);
  }});
  findNextEl?.addEventListener('click', () => stepFind(1));
  findPrevEl?.addEventListener('click', () => stepFind(-1));
  findCloseEl?.addEventListener('click', () => closeFindBar());
  findOptsBtnEl?.addEventListener('click', (e) => {{
    e.stopPropagation();
    if (!findOptsPopEl || !findOptsBtnEl) return;
    if (findOptsPopEl.classList.contains('open')) {{
      closeFindOpts();
      return;
    }}
    syncFindOptUi();
    findOptsPopEl.classList.add('open');
    const rect = findOptsBtnEl.getBoundingClientRect();
    const mw = findOptsPopEl.offsetWidth || 176;
    let x = rect.right - mw;
    let y = rect.bottom + 6;
    if (x < 8) x = 8;
    findOptsPopEl.style.left = `${{x}}px`;
    findOptsPopEl.style.top = `${{y}}px`;
  }});
  ui('mdview-ui-find-opt-case')?.addEventListener('click', (e) => {{
    e.stopPropagation();
    findCaseSensitive = !findCaseSensitive;
    syncFindOptUi();
    runFind(true);
  }});
  ui('mdview-ui-find-opt-word')?.addEventListener('click', (e) => {{
    e.stopPropagation();
    findWholeWord = !findWholeWord;
    syncFindOptUi();
    runFind(true);
  }});

  function closeCtxMenu() {{
    if (ctxMenuEl) {{
      const hadFocus = ctxMenuEl.contains(document.activeElement);
      ctxMenuEl.classList.remove('open');
      ctxMenuEl.innerHTML = '';
      if (hadFocus && !isImageTab && mainScrollEl) {{
        mainScrollEl.focus({{ preventScroll: true }});
      }}
    }}
  }}

  function openCtxMenu(clientX, clientY, items) {{
    if (!ctxMenuEl || !items.length) return;
    closeEditMenu();
    closeFindOpts();
    hideLinkTooltip();
    ctxMenuEl.innerHTML = '';
    items.forEach((entry) => {{
      if (entry.sep) {{
        const sep = document.createElement('div');
        sep.className = 'ctx-sep';
        ctxMenuEl.appendChild(sep);
        return;
      }}
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'ctx-item' + (entry.danger ? ' danger' : '');
      btn.disabled = !!entry.disabled;
      const lbl = document.createElement('span');
      lbl.textContent = entry.label;
      btn.appendChild(lbl);
      if (entry.hint) {{
        const hint = document.createElement('span');
        hint.className = 'ctx-hint';
        hint.textContent = entry.hint;
        btn.appendChild(hint);
      }}
      btn.addEventListener('click', (ev) => {{
        ev.stopPropagation();
        closeCtxMenu();
        if (!entry.disabled && entry.action) entry.action();
      }});
      ctxMenuEl.appendChild(btn);
    }});

    ctxMenuEl.classList.add('open');
    const pad = 8;
    const mw = ctxMenuEl.offsetWidth || 190;
    const mh = ctxMenuEl.offsetHeight || 140;
    let x = clientX;
    let y = clientY;
    if (x + mw + pad > window.innerWidth) x = Math.max(pad, window.innerWidth - mw - pad);
    if (y + mh + pad > window.innerHeight) y = Math.max(pad, window.innerHeight - mh - pad);
    ctxMenuEl.style.left = `${{x}}px`;
    ctxMenuEl.style.top = `${{y}}px`;
    ctxMenuEl.querySelector('.ctx-item:not(:disabled)')?.focus({{ preventScroll: true }});
  }}

  document.addEventListener('contextmenu', (e) => {{
    if (e.target && (e.target.tagName === 'INPUT' || e.target.tagName === 'TEXTAREA')) return;
    e.preventDefault();
    const a = closestLink(e.target);
    if (a) {{
      const rawHref = rawAnchorHref(a);
      const info = describeHref(rawHref, resolveAnchorHref(a));
      if (info.kind === 'md') {{
        openCtxMenu(e.clientX, e.clientY, [
          {{ label: '열기', action: () => post('open_link', {{ url: info.url, new_tab: false, scroll_y: getDocScrollY() }}) }},
          {{ label: '새 탭으로 열기', hint: 'Ctrl+클릭', action: () => post('open_link', {{ url: info.url, new_tab: true, scroll_y: getDocScrollY() }}) }},
          {{ label: '새 창으로 열기', action: () => post('open_new_window', {{ url: info.url }}) }},
          {{ label: '기본 앱으로 열기', action: () => post('open_external', {{ url: info.url }}) }},
          {{ sep: true }},
          {{ label: '경로 복사', action: () => copyTextToClipboard(info.copyText, '경로 복사됨') }},
        ]);
      }} else if (info.kind === 'code') {{
        openCtxMenu(e.clientX, e.clientY, [
          {{ label: '새 탭으로 열기', action: () => post('open_link', {{ url: info.url, new_tab: true, scroll_y: getDocScrollY() }}) }},
          {{ label: '새 창으로 열기', action: () => post('open_new_window', {{ url: info.url }}) }},
          {{ label: '기본 앱으로 열기', action: () => post('open_external', {{ url: info.url }}) }},
          {{ sep: true }},
          {{ label: '경로 복사', action: () => copyTextToClipboard(info.copyText, '경로 복사됨') }},
        ]);
      }} else if (info.kind === 'image') {{
        openCtxMenu(e.clientX, e.clientY, [
          {{ label: '새 탭으로 열기', action: () => post('open_link', {{ url: info.url, new_tab: true, scroll_y: getDocScrollY() }}) }},
          {{ label: '새 창으로 열기', action: () => post('open_new_window', {{ url: info.url }}) }},
          {{ label: '기본 앱으로 열기', action: () => post('open_external', {{ url: info.url }}) }},
          {{ sep: true }},
          {{ label: '경로 복사', action: () => copyTextToClipboard(info.copyText, '경로 복사됨') }},
        ]);
      }} else if (info.kind === 'file') {{
        openCtxMenu(e.clientX, e.clientY, [
          {{ label: '기본 앱으로 열기', action: () => post('open_external', {{ url: info.url }}) }},
          {{ sep: true }},
          {{ label: '경로 복사', action: () => copyTextToClipboard(info.copyText, '경로 복사됨') }},
        ]);
      }} else if (info.kind === 'external') {{
        openCtxMenu(e.clientX, e.clientY, [
          {{ label: '기본 앱으로 열기', action: () => post('open_external', {{ url: info.url }}) }},
          {{ sep: true }},
          {{ label: '링크 복사', action: () => copyTextToClipboard(info.copyText, '링크 복사됨') }},
        ]);
      }} else {{
        openCtxMenu(e.clientX, e.clientY, [
          {{ label: '섹션으로 이동', action: () => ux ? ux.jumpToAnchor(rawHref.slice(1), true) : scrollToFragment(rawHref.slice(1), true) }},
          {{ label: '앵커 복사', action: () => copyTextToClipboard(info.copyText, '앵커 복사됨') }},
        ]);
      }}
      return;
    }}

    const img = e.target === imgViewEl ? imgViewEl : e.target.closest('#mdview-ui-md-content img');
    if (img) {{
      if (img === imgViewEl) {{
        const items = [
          {{ label: '화면 맞춤', hint: '0', action: () => fitActiveImage() }},
          {{ label: '원본 크기 (1:1)', hint: '1', action: () => setActiveImageScale(1, true) }},
        ];
        if (activeImage.isLocal && activeImage.src) {{
          items.push({{ sep: true }});
          items.push({{ label: '기본 앱으로 열기', action: () => post('open_external', {{ url: activeImage.src }}) }});
        }}
        if (activeImage.pathDisplay) {{
          items.push({{ sep: true }});
          items.push({{ label: '경로 복사', action: () => copyTextToClipboard(activeImage.pathDisplay, '경로 복사됨') }});
        }}
        openCtxMenu(e.clientX, e.clientY, items);
      }} else {{
        const src = img.currentSrc || img.src || '';
        const local = parseMdlocalUrl(src);
        const items = [
          {{ label: '새 탭으로 열기', action: () => {{
            const gallery = ux ? ux.collectMarkdownGallery(src) : {{}};
            post('open_image', {{ src, scroll_y: getDocScrollY(), ...gallery }});
          }} }},
        ];
        if (local) {{
          items.push({{ label: '새 창으로 열기', action: () => post('open_new_window', {{ url: src }}) }});
          items.push({{ label: '기본 앱으로 열기', action: () => post('open_external', {{ url: src }}) }});
        }}
        items.push({{ sep: true }});
        items.push({{
          label: local ? '경로 복사' : '이미지 주소 복사',
          action: () => copyTextToClipboard(local ? local.winPath : src, local ? '경로 복사됨' : '주소 복사됨'),
        }});
        openCtxMenu(e.clientX, e.clientY, items);
      }}
      return;
    }}

    // General body context menu (1-A)
    const sel = window.getSelection ? window.getSelection().toString() : '';
    const items = [];
    if (sel) {{
      items.push({{ label: '복사', hint: 'Ctrl+C', action: () => copyTextToClipboard(sel, '복사됨') }});
      items.push({{ sep: true }});
    }}
    items.push({{ label: '뒤로', hint: 'Alt+←', disabled: !(ux ? ux.canGoBack() : navState.canBack), action: () => ux ? ux.goBackOrPost() : post('back', {{ scroll_y: getDocScrollY() }}) }});
    items.push({{ label: '앞으로', hint: 'Alt+→', disabled: !(ux ? ux.canGoForward() : navState.canForward), action: () => ux ? ux.goForwardOrPost() : post('forward', {{ scroll_y: getDocScrollY() }}) }});
    items.push({{ sep: true }});
    items.push({{ label: '새로고침', hint: 'F5', action: () => post('reload', null) }});
    openCtxMenu(e.clientX, e.clientY, items);
  }});

  window.addEventListener('resize', () => {{
    closeCtxMenu();
    closeEditMenu();
    closeFindOpts();
  }});
  document.addEventListener('mousedown', (e) => {{
    if (ctxMenuEl && ctxMenuEl.classList.contains('open') && !e.target.closest('#mdview-ui-ctx-menu')) {{
      closeCtxMenu();
    }}
    if (editMenuEl && editMenuEl.classList.contains('open') && !e.target.closest('#mdview-ui-edit-menu') && !e.target.closest('#mdview-ui-btn-edit')) {{
      closeEditMenu();
    }}
    if (findOptsPopEl && findOptsPopEl.classList.contains('open') && !e.target.closest('#mdview-ui-find-opts-pop') && !e.target.closest('#mdview-ui-find-opts-btn')) {{
      closeFindOpts();
    }}
  }}, {{ capture: true }});

  // ---- Built-in Image Viewer Stage Logic ----
  const imgStageEl = ui('mdview-ui-image-stage');
  const imgViewportEl = ui('mdview-ui-image-viewport');
  const imgViewEl = ui('mdview-ui-image-view-el');
  const imgErrorEl = ui('mdview-ui-image-error');
  const imgZoomLabelEl = ui('mdview-ui-img-zoom-label');
  const imgFitBtn = ui('mdview-ui-img-fit');
  const imgActualBtn = ui('mdview-ui-img-actual');
  const imgOpenExtWrap = ui('mdview-ui-img-open-ext-wrap');
  const imgEdgePrevEl = ui('mdview-ui-img-edge-prev');
  const imgEdgeNextEl = ui('mdview-ui-img-edge-next');

  function applyImageTransform() {{
    if (!imgViewEl) return;
    imgViewEl.style.transform = `translate(${{activeImage.panX}}px, ${{activeImage.panY}}px) scale(${{activeImage.scale}})`;
    const pct = activeImage.scale < 0.01 ? (activeImage.scale * 100).toFixed(1) : Math.round(activeImage.scale * 100);
    if (imgZoomLabelEl) {{
      imgZoomLabelEl.textContent = `${{pct}}%`;
      imgZoomLabelEl.dataset.key = activeImage.fitMode ? '화면 맞춤' : '수동';
    }}
    if (imgFitBtn) imgFitBtn.classList.toggle('active', !!activeImage.fitMode);
    if (imgActualBtn) imgActualBtn.classList.toggle('active', !activeImage.fitMode && Math.round(activeImage.scale * 100) === 100);
  }}

  function fitActiveImage() {{
    if (!imgViewEl || !imgViewportEl || imgViewEl.hidden) return;
    const vw = Math.max(120, imgViewportEl.clientWidth - 40);
    const vh = Math.max(120, imgViewportEl.clientHeight - 88);
    const fit = imgViewEl.naturalWidth && imgViewEl.naturalHeight
      ? Math.min(1, vw / imgViewEl.naturalWidth, vh / imgViewEl.naturalHeight) : 1;
    activeImage.fitScale = fit;
    activeImage.scale = fit;
    activeImage.panX = 0;
    activeImage.panY = 0;
    activeImage.fitMode = true;
    applyImageTransform();
    if (ux) ux.saveActiveImageState();
  }}

  function setActiveImageScale(nextScale, resetPan) {{
    if (!isImageTab || imgViewEl.hidden) return;
    const prevScale = activeImage.scale || 1;
    const minScale = Math.min(0.05, activeImage.fitScale * 0.5);
    const clamped = Math.min(12, Math.max(minScale, nextScale));
    activeImage.scale = clamped;
    activeImage.fitMode = false;
    if (resetPan) {{
      activeImage.panX = 0;
      activeImage.panY = 0;
    }} else if (prevScale > 0) {{
      const ratio = clamped / prevScale;
      activeImage.panX *= ratio;
      activeImage.panY *= ratio;
    }}
    applyImageTransform();
    if (ux) ux.saveActiveImageState();
  }}

  function updateActiveTabMetaTip(metaStr) {{
    if (!metaStr) return;
    const act = tabbar?.querySelector('.tab-item.active');
    if (act) act.dataset.tip = metaStr;
    const rec = currentTabs.find((t) => t.active);
    if (rec) rec.meta = metaStr;
  }}

  function imageLoaded() {{
    if (!isImageTab || imgViewEl.getAttribute('src') !== activeImage.src || !imgViewEl.hidden) return;
    const nw = imgViewEl.naturalWidth;
    const nh = imgViewEl.naturalHeight;
    imgViewEl.classList.toggle('responsive-image', !nw || !nh);
    imgViewEl.hidden = false;
    imgErrorEl.hidden = true;
    imgStageEl.classList.remove('image-failed');
    const dimensions = nw && nh ? `${{nw}} × ${{nh}}` : '가변 크기';
    const fullMeta = activeImage.baseMeta ? `${{dimensions}} · ${{activeImage.baseMeta}}` : dimensions;
    activeImage.loadedMeta = fullMeta;
    const metaEl = ui('mdview-ui-doc-meta');
    if (metaEl) metaEl.textContent = fullMeta;
    updateActiveTabMetaTip(fullMeta);
    if (ux && typeof ux.onImageLoaded === 'function') ux.onImageLoaded();
    else fitActiveImage();
  }}

  function loadImageTabView(info, restoredState) {{
    isImageTab = true;
    document.body.classList.add('is-image-tab');
    activeImage.src = info.src_url || '';
    activeImage.pathDisplay = info.path_display || '';
    activeImage.isLocal = !!info.is_local;
    activeImage.baseMeta = info.meta || '';
    activeImage.loadedMeta = '';
    if (!restoredState || !restoredState.restored) {{
      activeImage.panX = activeImage.panY = 0;
      activeImage.scale = activeImage.fitScale = 1;
      activeImage.fitMode = true;
    }}
    if (imgOpenExtWrap) imgOpenExtWrap.style.display = activeImage.isLocal ? '' : 'none';
    if (imgZoomLabelEl) imgZoomLabelEl.textContent = '100%';
    imgErrorEl.hidden = true;
    imgStageEl.classList.remove('image-failed');
    imgViewEl.hidden = true;
    imgViewEl.src = activeImage.src;
    if (imgViewEl.complete && imgViewEl.naturalWidth > 0) imageLoaded();
  }}

  imgViewEl.addEventListener('load', imageLoaded);
  imgViewEl.onerror = () => {{
    if (!isImageTab || imgViewEl.getAttribute('src') !== activeImage.src || imgViewEl.naturalWidth) return;
    cancelImageDrag();
    imgViewEl.hidden = true;
    imgErrorEl.hidden = false;
    imgStageEl.classList.add('image-failed');
    showToast('이미지를 불러올 수 없습니다.');
  }};

  let imgDrag = null;
  let activeEdgeCleanup = null;
  imgViewportEl?.addEventListener('mousedown', (e) => {{
    if (!isImageTab || imgViewEl.hidden || e.button !== 0) return;
    e.preventDefault();
    imgDrag = {{ startX: e.clientX, startY: e.clientY, baseX: activeImage.panX, baseY: activeImage.panY, moved: false }};
    imgViewportEl.classList.add('dragging');
  }});

  function moveImagePan(e) {{
    if (!imgDrag) return;
    if (!(e.buttons & 1)) {{
      cancelImageDrag();
      return;
    }}
    const dx = e.clientX - imgDrag.startX;
    const dy = e.clientY - imgDrag.startY;
    if (Math.abs(dx) > 4 || Math.abs(dy) > 4) {{
      imgDrag.moved = true;
      activeImage.fitMode = false;
    }}
    if (imgDrag.moved) {{
      activeImage.panX = imgDrag.baseX + dx;
      activeImage.panY = imgDrag.baseY + dy;
      applyImageTransform();
    }}
  }}
  window.addEventListener('mousemove', moveImagePan);

  function endImagePan(e) {{
    if (e && e.button !== 0) return;
    const hadMove = !!(imgDrag && imgDrag.moved);
    imgDrag = null;
    imgViewportEl.classList.remove('dragging');
    if (hadMove && ux) ux.saveActiveImageState();
  }}

  function cancelImageDrag() {{
    if (activeEdgeCleanup) {{
      const fn = activeEdgeCleanup;
      activeEdgeCleanup = null;
      fn();
    }}
    endImagePan();
  }}

  // Do NOT run activeEdgeCleanup on window mouseup: it would remove bindImageEdgeZone's
  // onUp listener during the same mouseup dispatch before navigateGallery(delta) runs.
  window.addEventListener('mouseup', endImagePan);
  window.addEventListener('blur', cancelImageDrag);

  function bindImageEdgeZone(zoneEl, delta) {{
    if (!zoneEl) return;
    zoneEl.addEventListener('mousedown', (e) => {{
      if (!isImageTab || e.button !== 0 || zoneEl.classList.contains('disabled')) return;
      e.preventDefault();
      e.stopPropagation();
      cancelImageDrag();
      const startX = e.clientX;
      const startY = e.clientY;
      let startedPan = false;
      const detach = () => {{
        window.removeEventListener('mousemove', onMove);
        window.removeEventListener('mouseup', onUp);
        if (activeEdgeCleanup === detach) activeEdgeCleanup = null;
      }};
      const onMove = (ev) => {{
        if (!(ev.buttons & 1)) {{
          detach();
          return;
        }}
        if (imgViewEl.hidden) return;
        const dx = ev.clientX - startX;
        const dy = ev.clientY - startY;
        if (!startedPan && (Math.abs(dx) >= 5 || Math.abs(dy) >= 5)) {{
          startedPan = true;
          imgDrag = {{ startX, startY, baseX: activeImage.panX, baseY: activeImage.panY, moved: true }};
          activeImage.fitMode = false;
          imgViewportEl.classList.add('dragging');
          moveImagePan(ev);
        }}
      }};
      const onUp = (ev) => {{
        if (ev.button !== 0) return;
        detach();
        if (!startedPan && ux && typeof ux.navigateGallery === 'function') {{
          ux.navigateGallery(delta);
        }}
      }};
      activeEdgeCleanup = detach;
      window.addEventListener('mousemove', onMove);
      window.addEventListener('mouseup', onUp);
    }});
  }}
  bindImageEdgeZone(imgEdgePrevEl, -1);
  bindImageEdgeZone(imgEdgeNextEl, 1);

  imgViewportEl?.addEventListener('dblclick', () => {{
    if (!isImageTab) return;
    if (activeImage.fitMode && Math.abs(activeImage.scale - 1) > 0.02) {{
      setActiveImageScale(1, true);
    }} else {{
      fitActiveImage();
    }}
  }});

  ui('mdview-ui-img-zoom-in')?.addEventListener('click', () => setActiveImageScale(activeImage.scale * 1.2, false));
  ui('mdview-ui-img-zoom-out')?.addEventListener('click', () => setActiveImageScale(activeImage.scale / 1.2, false));
  ui('mdview-ui-img-fit')?.addEventListener('click', () => fitActiveImage());
  ui('mdview-ui-img-actual')?.addEventListener('click', () => setActiveImageScale(1, true));
  ui('mdview-ui-img-open-ext')?.addEventListener('click', () => {{
    if (activeImage.src) post('open_external', {{ url: activeImage.src }});
  }});

  window.addEventListener('resize', () => {{
    if (isImageTab && activeImage.fitMode) fitActiveImage();
  }});

  function isCurrentlyDark() {{
    if (theme === 'dark') return true;
    if (theme === 'light') return false;
    return window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches;
  }}

  function post(cmd, payload) {{
    if (window.ipc) {{
      if (cmd === 'open_link' || cmd === 'open_image' || cmd === 'open_recent_file' || cmd === 'back' || cmd === 'forward') {{
        payload = {{ source_tab_id: activeTabId, ...payload }};
      }}
      window.ipc.postMessage(JSON.stringify({{ cmd, payload }}));
    }}
  }}

  function showToast(msg, duration = 1600) {{
    const el = ui('mdview-ui-toast');
    if (!el) return;
    el.textContent = msg;
    el.classList.add('show');
    clearTimeout(el._timer);
    el._timer = setTimeout(() => el.classList.remove('show'), duration);
  }}

  function applyZoom() {{
    zoom = Math.min(1.8, Math.max(0.7, Math.round(zoom * 10) / 10));
    root.style.setProperty('--doc-zoom', String(zoom));
    writeSetting('mdview_zoom', String(zoom));
  }}

  const SUN_SVG = '<svg width="14" height="14" viewBox="0 0 16 16" fill="none"><circle cx="8" cy="8" r="3" stroke="currentColor" stroke-width="1.35"/><path d="M8 1.8v1.6M8 12.6v1.6M1.8 8h1.6M12.6 8h1.6M3.6 3.6l1.1 1.1M11.3 11.3l1.1 1.1M12.4 3.6l-1.1 1.1M4.7 11.3l-1.1 1.1" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/></svg>';
  const MOON_SVG = '<svg width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M12.6 9.8A5.4 5.4 0 0 1 6.2 3.4a5.4 5.4 0 1 0 6.4 6.4Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/></svg>';

  function applyTheme() {{
    if (theme === 'auto') root.removeAttribute('data-theme');
    else root.setAttribute('data-theme', theme);
    writeSetting('mdview_theme', theme);
    const btn = ui('mdview-ui-btn-theme');
    if (btn) {{
      const darkNow = isCurrentlyDark();
      btn.innerHTML = darkNow ? SUN_SVG : MOON_SVG;
      const tip = darkNow ? '라이트 모드로 전환 (Ctrl+T)' : '다크 모드로 전환 (Ctrl+T)';
      btn.title = tip;
      btn.setAttribute('aria-label', tip);
    }}
  }}

  function toggleTheme() {{
    theme = isCurrentlyDark() ? 'light' : 'dark';
    applyTheme();
  }}

  let tocWidth = parseInt(readSetting('mdview_toc_width') || '248', 10) || 248;

  function clampTocWidth(w) {{
    const maxW = Math.max(180, Math.min(520, Math.floor(window.innerWidth * 0.5)));
    return Math.max(160, Math.min(maxW, Math.round(w)));
  }}

  function applyTocWidth(save) {{
    const w = clampTocWidth(tocWidth);
    root.style.setProperty('--toc-width', `${{w}}px`);
    if (save) {{
      tocWidth = w;
      writeSetting('mdview_toc_width', String(w));
    }}
  }}

  const tocResizerEl = ui('mdview-ui-toc-resizer');
  let tocResizing = false;

  tocResizerEl?.addEventListener('mousedown', (e) => {{
    if (e.button !== 0) return;
    e.preventDefault();
    tocResizing = true;
    document.body.classList.add('resizing-toc');
  }});

  tocResizerEl?.addEventListener('dblclick', (e) => {{
    e.preventDefault();
    tocWidth = 248;
    applyTocWidth(true);
  }});

  window.addEventListener('mousemove', (e) => {{
    if (!tocResizing) return;
    if (!(e.buttons & 1)) {{
      finishTocResize();
      return;
    }}
    tocWidth = e.clientX;
    applyTocWidth(false);
  }});

  const finishTocResize = () => {{
    if (!tocResizing) return;
    tocResizing = false;
    document.body.classList.remove('resizing-toc');
    applyTocWidth(true);
  }};

  window.addEventListener('mouseup', finishTocResize);
  window.addEventListener('blur', finishTocResize);
  window.addEventListener('resize', () => applyTocWidth(false));

  const tocButton = ui('mdview-ui-btn-toc');

  function applyToc() {{
    const enabled = !isImageTab && !isCodeTab && document.body.classList.contains('has-doc');
    tocButton.disabled = !enabled;
    const isOpen = enabled && tocOpen;
    document.body.classList.toggle('toc-open', isOpen);
    if (isOpen && ux) {{
      requestAnimationFrame(() => {{
        if (typeof ux.updateTocScrollspy === 'function') ux.updateTocScrollspy();
        if (typeof ux.scrollActiveTocIntoView === 'function') ux.scrollActiveTocIntoView();
      }});
    }}
  }}

  function toggleToc() {{
    if (tocButton.disabled) return;
    tocOpen = !tocOpen;
    writeSetting('mdview_toc', tocOpen ? '1' : '0');
    applyToc();
  }}

  function enhanceCodeBlocks() {{
    document.querySelectorAll('#mdview-ui-md-content .code-viewer .code-copy-btn').forEach((btn) => {{
      if (btn.dataset.bound) return;
      btn.dataset.bound = '1';
      btn.addEventListener('click', async () => {{
        const viewer = btn.closest('.code-viewer');
        const code = viewer?.querySelector('pre code')?.textContent ?? '';
        try {{
          await navigator.clipboard.writeText(code);
          btn.textContent = '복사됨';
          setTimeout(() => (btn.textContent = '복사'), 1200);
        }} catch {{
          btn.textContent = '실패';
          setTimeout(() => (btn.textContent = '복사'), 1200);
        }}
      }});
    }});
    document.querySelectorAll('#mdview-ui-md-content pre:not(.code-pre)').forEach((pre) => {{
      if (pre.parentElement?.classList.contains('code-block-wrap')) return;
      const lang = (pre.getAttribute('lang') || '').toLowerCase();
      if (lang === 'mermaid' || lang === 'math' || pre.querySelector('code.language-mermaid, code.language-math, code[data-math-style]')) return;
      const wrap = document.createElement('div');
      wrap.className = 'code-block-wrap';
      pre.parentNode.insertBefore(wrap, pre);
      wrap.appendChild(pre);
      const btn = document.createElement('button');
      btn.className = 'copy-code-btn';
      btn.type = 'button';
      btn.textContent = '복사';
      btn.addEventListener('click', async () => {{
        const code = pre.querySelector('code')?.textContent ?? pre.textContent ?? '';
        try {{
          await navigator.clipboard.writeText(code);
          btn.textContent = '복사됨';
          setTimeout(() => (btn.textContent = '복사'), 1200);
        }} catch {{
          btn.textContent = '실패';
          setTimeout(() => (btn.textContent = '복사'), 1200);
        }}
      }});
      wrap.appendChild(btn);
    }});
  }}

  // Preserve raw footnote IDs. IPC may also supply a decoded fragment.
  function findFragmentElement(frag) {{
    const content = ui('mdview-ui-md-content');
    if (!content || !frag) return null;
    if (window.MdviewUx?.findAnchorTarget) return window.MdviewUx.findAnchorTarget(content, frag);
    const candidates = [frag, safeDecode(frag)];
    try {{
      candidates.push(encodeURI(frag), encodeURIComponent(frag));
    }} catch {{}}
    for (const cand of candidates) {{
      const id = CSS.escape(cand);
      const el = content.querySelector('#' + id) || content.querySelector('[name="' + id + '"]');
      if (el) return el;
    }}
    return null;
  }}

  function scrollToFragment(frag, smooth, keepPending) {{
    if (!keepPending) cancelPendingScrollRestore();
    if (frag === '' || (typeof frag === 'string' && frag.toLowerCase() === 'top' && !findFragmentElement(frag))) {{
      setDocScrollY(0, !!smooth);
      return true;
    }}
    if (!frag) return false;
    const el = findFragmentElement(frag);
    if (el) {{
      let cur = el;
      while (cur && cur !== document.body) {{
        if (cur.tagName === 'DETAILS' && !cur.open) cur.open = true;
        cur = cur.parentElement;
      }}
      const target = el.closest('h1,h2,h3,h4,h5,h6') || el;
      target.scrollIntoView({{ behavior: smooth ? 'smooth' : 'auto', block: 'start' }});
      return true;
    }}
    return false;
  }}

  // ---- Antigravity-style instant pill tooltip ----
  const pillTipEl = ui('mdview-ui-pill-tip');
  let pillTipTarget = null;

  function hidePillTip() {{
    pillTipTarget = null;
    if (pillTipEl) pillTipEl.classList.remove('show');
  }}

  function showPillTip(target) {{
    if (!pillTipEl || !target) return;
    if (target.disabled || target.classList.contains('disabled')) return;
    const label = target.dataset.tip;
    if (!label) return;
    const key = target.dataset.key || '';
    pillTipTarget = target;
    pillTipEl.classList.toggle('multiline', label.includes('\n'));
    pillTipEl.innerHTML = '';
    const span = document.createElement('span');
    span.textContent = label;
    pillTipEl.appendChild(span);
    if (key) {{
      const kbd = document.createElement('kbd');
      kbd.textContent = key;
      pillTipEl.appendChild(kbd);
    }}
    pillTipEl.classList.add('show');
    const r = target.getBoundingClientRect();
    const tw = pillTipEl.offsetWidth || 80;
    const th = pillTipEl.offsetHeight || 26;
    let x = r.left + r.width / 2 - tw / 2;
    x = Math.max(8, Math.min(window.innerWidth - tw - 8, x));
    const placeAbove = r.top > window.innerHeight * 0.55;
    let y = placeAbove ? r.top - th - 6 : r.bottom + 6;
    if (y < 8) y = r.bottom + 6;
    if (y + th + 8 > window.innerHeight) y = Math.max(8, r.top - th - 6);
    pillTipEl.style.left = `${{x}}px`;
    pillTipEl.style.top = `${{y}}px`;
  }}

  document.addEventListener('mouseover', (e) => {{
    const target = e.target?.closest?.('[data-tip]');
    if (!target) {{
      if (pillTipTarget) hidePillTip();
      return;
    }}
    if (target !== pillTipTarget) showPillTip(target);
  }});
  document.addEventListener('mouseout', (e) => {{
    if (!pillTipTarget) return;
    const rel = e.relatedTarget?.closest?.('[data-tip]');
    if (rel !== pillTipTarget) hidePillTip();
  }});
  window.addEventListener('pointerdown', hidePillTip, {{ capture: true }});
  window.addEventListener('blur', hidePillTip);

  // ---- Integrated Fluent 2 TabView (overflow fade + draggable 2px top scrollbar + jitter-free 240ms FLIP drag-reorder) ----
  const tabsWrap = ui('mdview-ui-tabs-wrap');
  const tabbar = ui('mdview-ui-tabbar');
  const tabsTrack = ui('mdview-ui-tabs-track');
  const tabsThumb = ui('mdview-ui-tabs-thumb');
  let currentTabs = [];
  let tabThumbW = 28;

  function syncTabOverflow() {{
    if (!tabbar || !tabsWrap || !tabsThumb || !tabsTrack) return;
    const max = tabbar.scrollWidth - tabbar.clientWidth;
    const overflows = max > 2;
    const canL = overflows && tabbar.scrollLeft > 2;
    const canR = overflows && tabbar.scrollLeft < max - 2;
    tabbar.classList.toggle('fade-l', canL);
    tabbar.classList.toggle('fade-r', canR);
    tabsWrap.classList.toggle('overflows', overflows);
    if (overflows) {{
      const trackW = Math.max(24, tabsTrack.clientWidth);
      tabThumbW = Math.max(28, Math.round(trackW * (tabbar.clientWidth / tabbar.scrollWidth)));
      const offset = Math.round((trackW - tabThumbW) * (tabbar.scrollLeft / max));
      tabsThumb.style.width = `${{tabThumbW}}px`;
      tabsThumb.style.transform = `translateX(${{offset}}px)`;
    }}
  }}

  tabbar?.addEventListener('wheel', (e) => {{
    if (e.ctrlKey || tabbar.scrollWidth <= tabbar.clientWidth) return;
    const delta = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
    const unit = e.deltaMode === 1 ? 32 : e.deltaMode === 2 ? tabbar.clientWidth : 1;
    tabbar.scrollLeft += delta * unit;
    e.preventDefault();
  }}, {{ passive: false }});
  tabbar?.addEventListener('scroll', () => {{
    syncTabOverflow();
    dismissPopupsOnScroll();
  }}, {{ passive: true }});
  window.addEventListener('resize', () => requestAnimationFrame(syncTabOverflow));
  if (typeof ResizeObserver !== 'undefined' && tabbar) {{
    new ResizeObserver(() => requestAnimationFrame(syncTabOverflow)).observe(tabbar);
  }}

  let scrubPointerId = null;
  tabsTrack?.addEventListener('pointerdown', (e) => {{
    if (!tabbar || e.button !== 0 || scrubPointerId !== null) return;
    const max = tabbar.scrollWidth - tabbar.clientWidth;
    if (max <= 2) return;
    e.preventDefault();
    e.stopPropagation();
    hidePillTip();
    try {{ tabsTrack.setPointerCapture(e.pointerId); }} catch {{ return; }}
    scrubPointerId = e.pointerId;
    tabsWrap.classList.add('scrubbing');
    const tr = tabsTrack.getBoundingClientRect();
    const usable = Math.max(1, tr.width - tabThumbW);
    const startX = e.clientX;
    let startScroll = tabbar.scrollLeft;
    if (e.target === tabsTrack) {{
      const clickFrac = Math.max(0, Math.min(1, (e.clientX - tr.left - tabThumbW / 2) / usable));
      tabbar.scrollLeft = clickFrac * max;
      startScroll = tabbar.scrollLeft;
    }}
    const onMove = (ev) => {{
      if (ev.pointerId !== scrubPointerId) return;
      if (typeof ev.buttons === 'number' && (ev.buttons & 1) === 0) {{
        finish();
        return;
      }}
      const dx = ev.clientX - startX;
      tabbar.scrollLeft = Math.max(0, Math.min(max, startScroll + (dx / usable) * max));
    }};
    const finish = () => {{
      const id = scrubPointerId;
      scrubPointerId = null;
      tabsWrap.classList.remove('scrubbing');
      tabsTrack.removeEventListener('pointermove', onMove);
      tabsTrack.removeEventListener('pointerup', onUp);
      tabsTrack.removeEventListener('pointercancel', onUp);
      tabsTrack.removeEventListener('lostpointercapture', onUp);
      window.removeEventListener('blur', finish);
      try {{
        if (tabsTrack.hasPointerCapture?.(id)) tabsTrack.releasePointerCapture(id);
      }} catch {{}}
    }};
    const onUp = (ev) => {{
      if (ev.pointerId === scrubPointerId) finish();
    }};
    tabsTrack.addEventListener('pointermove', onMove);
    tabsTrack.addEventListener('pointerup', onUp);
    tabsTrack.addEventListener('pointercancel', onUp);
    tabsTrack.addEventListener('lostpointercapture', onUp);
    window.addEventListener('blur', finish);
  }});

  function animateSiblingTabFlip(movingNode, beforeVisLeft) {{
    const afterNodes = Array.from(tabbar.querySelectorAll('.tab-item'));
    afterNodes.forEach((n, i) => {{
      n.dataset.idx = String(i);
      if (n === movingNode) return;
      const oldVis = beforeVisLeft.get(n);
      if (oldVis === undefined) return;
      n.style.transition = 'none';
      n.style.transform = '';
      const newVis = n.getBoundingClientRect().left;
      const dx = oldVis - newVis;
      if (Math.abs(dx) < 1) {{
        n.style.transition = '';
        return;
      }}
      n.style.transform = `translateX(${{dx}}px)`;
      void n.offsetWidth;
      n.style.transition = 'transform 240ms cubic-bezier(0.22, 1, 0.36, 1)';
      n.style.transform = '';
      const clean = () => {{
        n.style.transition = '';
        n.removeEventListener('transitionend', clean);
      }};
      n.addEventListener('transitionend', clean);
    }});
  }}

  let activeTabDragCancel = null;
  let dragSettleTimer = 0;
  let flushDragSettle = null;

  function bindTabDragReorder(item, tabId) {{
    item.addEventListener('pointerdown', (e) => {{
      if (e.button !== 0 || e.target.closest('.tab-close')) return;
      flushDragSettle?.();
      if (activeTabDragCancel) activeTabDragCancel(true);
      e.stopPropagation();
      const dragPointerId = e.pointerId;
      const startX = e.clientX;
      const startScroll = tabbar.scrollLeft;
      const initialMaxScroll = Math.max(0, tabbar.scrollWidth - tabbar.clientWidth);
      const initialOrder = currentTabs.slice();
      const initialNodes = Array.from(tabbar.querySelectorAll('.tab-item'));
      let curIdx = Number(item.dataset.idx);
      const initialIdx = curIdx;
      let dragged = false;
      let pointerX = e.clientX;
      let rafId = 0;
      let dragOriginLeft = item.offsetLeft;
      const dragWidth = item.offsetWidth;

      const getDragLeft = () => dragOriginLeft + (pointerX - startX) + (tabbar.scrollLeft - startScroll);
      const updateDragOffset = () => {{
        const offset = getDragLeft() - item.offsetLeft;
        item.style.transition = 'none';
        item.style.transform = `translateX(${{offset}}px)`;
      }};

      const reorderAtPointer = () => {{
        if (currentTabs.length <= 1) {{
          updateDragOffset();
          return;
        }}
        let swapped = true;
        while (swapped) {{
          swapped = false;
          const tabs = Array.from(tabbar.querySelectorAll('.tab-item'));
          const dragLeft = getDragLeft();
          const dragRight = dragLeft + dragWidth;
          let targetIdx = curIdx;

          if (curIdx + 1 < tabs.length) {{
            const next = tabs[curIdx + 1];
            if (dragRight > next.offsetLeft + next.offsetWidth * 0.55) {{
              targetIdx = curIdx + 1;
            }}
          }}
          if (targetIdx === curIdx && curIdx - 1 >= 0) {{
            const prev = tabs[curIdx - 1];
            if (dragLeft < prev.offsetLeft + prev.offsetWidth * 0.45) {{
              targetIdx = curIdx - 1;
            }}
          }}

          if (targetIdx !== curIdx) {{
            const beforeVisLeft = new Map(tabs.map((n) => [n, n.getBoundingClientRect().left]));
            const [moved] = currentTabs.splice(curIdx, 1);
            currentTabs.splice(targetIdx, 0, moved);
            if (targetIdx > curIdx) {{
              tabbar.insertBefore(item, tabs[targetIdx].nextSibling);
            }} else {{
              tabbar.insertBefore(item, tabs[targetIdx]);
            }}
            curIdx = targetIdx;
            animateSiblingTabFlip(item, beforeVisLeft);
            syncTabOverflow();
            swapped = true;
          }}
        }}
        updateDragOffset();
      }};

      const autoScrollStep = () => {{
        if (!dragged) return;
        const sr = tabbar.getBoundingClientRect();
        const edge = 46;
        let delta = 0;
        if (pointerX < sr.left + edge) {{
          delta = -Math.ceil(((sr.left + edge - pointerX) / edge) * 9);
        }} else if (pointerX > sr.right - edge) {{
          delta = Math.ceil(((pointerX - (sr.right - edge)) / edge) * 9);
        }}
        if (delta !== 0) {{
          const nextScroll = Math.max(0, Math.min(initialMaxScroll, tabbar.scrollLeft + delta));
          if (nextScroll !== tabbar.scrollLeft) {{
            tabbar.scrollLeft = nextScroll;
            reorderAtPointer();
          }}
        }}
        rafId = requestAnimationFrame(autoScrollStep);
      }};

      const cleanupListeners = () => {{
        cancelAnimationFrame(rafId);
        rafId = 0;
        window.removeEventListener('pointermove', onMove);
        window.removeEventListener('pointerup', onUp);
        window.removeEventListener('pointercancel', onCancel);
        window.removeEventListener('blur', onBlur);
        if (activeTabDragCancel === cancelDrag) activeTabDragCancel = null;
      }};

      const cancelDrag = (restoreDom = true) => {{
        cleanupListeners();
        try {{
          if (item.hasPointerCapture && item.hasPointerCapture(dragPointerId)) {{
            item.releasePointerCapture(dragPointerId);
          }}
        }} catch {{}}
        item.classList.remove('dragging-tab');
        item.style.transition = '';
        item.style.transform = '';
        if (restoreDom && dragged && curIdx !== initialIdx) {{
          currentTabs = initialOrder.slice();
          initialNodes.forEach((n, idx) => {{
            if (n.parentElement === tabbar) {{
              n.dataset.idx = String(idx);
              n.style.transition = '';
              n.style.transform = '';
              tabbar.appendChild(n);
            }}
          }});
          syncTabOverflow();
        }}
        dragged = false;
      }};

      const onBlur = () => cancelDrag(true);

      const onMove = (ev) => {{
        if (ev.pointerId !== dragPointerId) return;
        if (!(ev.buttons & 1)) {{
          cancelDrag(true);
          return;
        }}
        pointerX = ev.clientX;
        if (!dragged && currentTabs.length > 1 && Math.abs(ev.clientX - startX) > 6) {{
          dragged = true;
          dragOriginLeft = item.offsetLeft;
          hidePillTip();
          item.classList.add('dragging-tab');
          try {{ item.setPointerCapture(dragPointerId); }} catch {{}}
          rafId = requestAnimationFrame(autoScrollStep);
        }}
        if (dragged) reorderAtPointer();
      }};

      const onUp = (ev) => {{
        if (ev.pointerId !== dragPointerId) return;
        cleanupListeners();
        if (dragged) {{
          item.style.transition = 'transform 180ms cubic-bezier(0.22, 1, 0.36, 1)';
          item.style.transform = '';
          flushDragSettle = () => {{
            clearTimeout(dragSettleTimer);
            dragSettleTimer = 0;
            flushDragSettle = null;
            item.classList.remove('dragging-tab');
            item.style.transition = '';
            syncTabOverflow();
          }};
          dragSettleTimer = setTimeout(flushDragSettle, 185);
          if (curIdx !== initialIdx) {{
            if (ux) ux.setTabs(currentTabs);
            post('reorder_tab', {{ tab_id: tabId, to_index: curIdx }});
          }}
        }} else {{
          const tabRec = currentTabs.find((t) => t.id === tabId);
          if (tabRec && !tabRec.active) {{
            post('switch_tab', {{ tab_id: tabId, scroll_y: getDocScrollY(), source_tab_id: activeTabId }});
          }}
        }}
      }};

      const onCancel = (ev) => {{
        if (ev.pointerId !== dragPointerId) return;
        cancelDrag(true);
      }};

      activeTabDragCancel = cancelDrag;
      window.addEventListener('pointermove', onMove);
      window.addEventListener('pointerup', onUp);
      window.addEventListener('pointercancel', onCancel);
      window.addEventListener('blur', onBlur);
    }});
  }}

  function renderTabs(tabs) {{
    flushDragSettle?.();
    if (activeTabDragCancel) activeTabDragCancel(false);
    hidePillTip();
    const bar = tabbar;
    const list = Array.isArray(tabs) ? tabs.map((t) => ({{ ...t }})) : [];
    currentTabs = list;
    const active = list.find((tab) => tab.active);
    if (active && typeof active.id === 'number') activeTabId = active.id;
    const titleEl = ui('mdview-ui-doc-title');
    if (titleEl) titleEl.title = active?.path_display || active?.title || '';
    const hasAny = list.length > 0;
    document.body.classList.toggle('has-tabs', list.length > 1);
    if (tabsWrap) tabsWrap.classList.toggle('has-any-tab', hasAny);
    if (!hasAny) {{
      bar.innerHTML = '';
      syncTabOverflow();
      return;
    }}
    const prevScroll = bar.scrollLeft;
    bar.innerHTML = '';
    const single = list.length === 1;
    list.forEach((tab, idx) => {{
      const item = document.createElement('div');
      item.className = 'tab-item' + (tab.active ? ' active' : '') + (single ? ' single-tab' : '');
      item.dataset.tabId = String(tab.id);
      item.dataset.idx = String(idx);
      item.dataset.tip = tab.meta || tab.title || '';
      item.dataset.key = '';

      const label = document.createElement('span');
      label.className = 'tab-label';
      label.textContent = tab.title;
      item.appendChild(label);

      if (!single) {{
        const closeBtn = document.createElement('button');
        closeBtn.type = 'button';
        closeBtn.className = 'tab-close';
        closeBtn.setAttribute('aria-label', '탭 닫기');
        closeBtn.innerHTML = '<svg width="9" height="9" viewBox="0 0 10 10" aria-hidden="true"><path d="M2 2l6 6M8 2L2 8" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>';
        closeBtn.addEventListener('click', (e) => {{
          e.stopPropagation();
          hidePillTip();
          post('close_tab', {{ tab_id: tab.id, scroll_y: getDocScrollY() }});
        }});
        item.appendChild(closeBtn);
      }}

      bindTabDragReorder(item, tab.id);
      item.addEventListener('mousedown', (e) => {{
        if (e.button === 1) e.preventDefault();
      }});
      item.addEventListener('auxclick', (e) => {{
        if (e.button === 1) {{
          e.preventDefault();
          hidePillTip();
          post('close_tab', {{ tab_id: tab.id, scroll_y: getDocScrollY() }});
        }}
      }});

      bar.appendChild(item);
      if (tab.active) {{
        requestAnimationFrame(() => {{
          item.scrollIntoView({{ block: 'nearest', inline: 'nearest' }});
          syncTabOverflow();
        }});
      }}
    }});
    bar.scrollLeft = prevScroll;
    requestAnimationFrame(syncTabOverflow);
  }}

  function updateNavButtons(canBack, backTitle, canForward, forwardTitle) {{
    navState.canBack = !!canBack;
    navState.canForward = !!canForward;
    const backBtn = ui('mdview-ui-btn-back');
    const fwdBtn = ui('mdview-ui-btn-forward');
    if (backBtn) {{
      const backLabel = isImageTab && canBack
        ? (backTitle ? `문서로 돌아가기: ${{backTitle}}` : '문서로 돌아가기')
        : (backTitle ? `이전 문서: ${{backTitle}}` : '이전 문서');
      backBtn.disabled = !canBack;
      backBtn.dataset.tip = backLabel;
      backBtn.dataset.key = 'Alt+←';
      backBtn.setAttribute('aria-label', backLabel);
      backBtn.removeAttribute('title');
      if (backBtn.disabled && pillTipTarget === backBtn) hidePillTip();
    }}
    if (fwdBtn) {{
      const fwdLabel = forwardTitle ? `다음 문서: ${{forwardTitle}}` : '다음 문서';
      fwdBtn.disabled = !canForward;
      fwdBtn.dataset.tip = fwdLabel;
      fwdBtn.dataset.key = 'Alt+→';
      fwdBtn.setAttribute('aria-label', fwdLabel);
      fwdBtn.removeAttribute('title');
      if (fwdBtn.disabled && pillTipTarget === fwdBtn) hidePillTip();
    }}
  }}

  // Intercept mouse side buttons (XBUTTON1/XBUTTON2) and link middle-click autoscroll
  window.addEventListener('mousedown', (e) => {{
    if (e.button === 3 || e.button === 4) {{
      e.preventDefault();
      return;
    }}
    if (e.button === 1 && closestLink(e.target)) {{
      e.preventDefault();
    }}
  }}, {{ capture: true }});

  window.addEventListener('mouseup', (e) => {{
    if (e.button === 3) {{
      e.preventDefault();
      if (ux) ux.goBackOrPost();
      else post('back', {{ scroll_y: getDocScrollY() }});
    }} else if (e.button === 4) {{
      e.preventDefault();
      if (ux) ux.goForwardOrPost();
      else post('forward', {{ scroll_y: getDocScrollY() }});
    }}
  }}, {{ capture: true }});

  // Handle link & embedded image clicks:
  // - Embedded <img> (unless inside a non-image link) -> ALWAYS open in new image tab
  // - Image hyperlink -> route via open_link (trusted user click) so external local images work too
  // - Normal .md click -> current tab (with back history); Ctrl/middle-click -> new tab
  document.addEventListener('click', (e) => {{
    const img = e.target.closest('#mdview-ui-md-content img');
    const a = closestLink(e.target);
    if (img && e.button === 0) {{
      let openAsImage = true;
      const aHref = a ? resolveAnchorHref(a) : '';
      if (a) {{
        const linkInfo = describeHref(rawAnchorHref(a), aHref);
        if (linkInfo.kind !== 'image') openAsImage = false;
      }}
      if (openAsImage) {{
        e.preventDefault();
        hideLinkTooltip();
        const targetSrc = a ? aHref : (img.currentSrc || img.src || '');
        if (targetSrc) {{
          if (a) {{
            post('open_link', {{ url: targetSrc, new_tab: true, scroll_y: getDocScrollY() }});
          }} else {{
            const gallery = ux ? ux.collectMarkdownGallery(targetSrc) : {{}};
            post('open_image', {{ src: targetSrc, scroll_y: getDocScrollY(), ...gallery }});
          }}
        }}
        return;
      }}
    }}
    if (!a) return;
    const rawHref = rawAnchorHref(a);
    if (rawHref.startsWith('#')) {{
      e.preventDefault();
      const target = rawHref.slice(1);
      if (ux) ux.jumpToAnchor(target, true);
      else scrollToFragment(target, true);
      return;
    }}
    if (e.button !== 0) return;
    e.preventDefault();
    hideLinkTooltip();
    const resolvedHref = resolveAnchorHref(a);
    const info = describeHref(rawHref, resolvedHref);
    if (info.kind === 'image' || info.kind === 'code') {{
      post('open_link', {{ url: resolvedHref, new_tab: true, scroll_y: getDocScrollY() }});
      return;
    }}
    const newTab = !!(e.ctrlKey || e.metaKey);
    post('open_link', {{ url: resolvedHref, new_tab: newTab, scroll_y: getDocScrollY() }});
  }});

  document.addEventListener('auxclick', (e) => {{
    if (e.button === 3 || e.button === 4) {{
      e.preventDefault();
      return;
    }}
    if (e.button !== 1) return;
    const a = closestLink(e.target);
    if (!a) return;
    const rawHref = rawAnchorHref(a);
    if (rawHref.startsWith('#')) return;
    e.preventDefault();
    hideLinkTooltip();
    post('open_link', {{ url: resolveAnchorHref(a), new_tab: true, scroll_y: getDocScrollY() }});
  }});

  ui('mdview-ui-btn-open')?.addEventListener('click', () => post('open', {{ scroll_y: getDocScrollY() }}));
  ui('mdview-ui-btn-find')?.addEventListener('click', () => openFindBar());
  ui('mdview-ui-btn-reload')?.addEventListener('click', () => post('reload', null));
  ui('mdview-ui-btn-back')?.addEventListener('click', () => ux ? ux.goBackOrPost() : post('back', {{ scroll_y: getDocScrollY() }}));
  ui('mdview-ui-btn-forward')?.addEventListener('click', () => ux ? ux.goForwardOrPost() : post('forward', {{ scroll_y: getDocScrollY() }}));
  tocButton.addEventListener('click', toggleToc);
  ui('mdview-ui-btn-zoom-in')?.addEventListener('click', () => {{
    if (isImageTab) {{ setActiveImageScale(activeImage.scale * 1.2, false); return; }}
    if (ux) ux.stepDocZoom(0.1);
    else {{ zoom += 0.1; applyZoom(); }}
  }});
  ui('mdview-ui-btn-zoom-out')?.addEventListener('click', () => {{
    if (isImageTab) {{ setActiveImageScale(activeImage.scale / 1.2, false); return; }}
    if (ux) ux.stepDocZoom(-0.1);
    else {{ zoom -= 0.1; applyZoom(); }}
  }});
  ui('mdview-ui-btn-theme')?.addEventListener('click', () => {{
    if (ux) ux.toggleTheme();
    else toggleTheme();
  }});

  // Frameless window controls & drag/resize
  ui('mdview-ui-btn-win-min')?.addEventListener('click', () => post('win_min', null));
  ui('mdview-ui-btn-win-max')?.addEventListener('click', () => post('win_max', null));
  ui('mdview-ui-btn-win-close')?.addEventListener('click', () => post('win_close', null));

  const topbarEl = ui('mdview-ui-topbar');
  topbarEl?.addEventListener('mousedown', (e) => {{
    if (e.button !== 0 || e.target.closest('button, .r1-nav, .tab-item, .tabs-track, .mem-badge')) return;
    if (e.detail === 2) {{
      post('win_max', null);
    }} else {{
      post('win_drag', null);
    }}
  }});

  document.querySelectorAll('.resize-edge').forEach((edge) => {{
    edge.addEventListener('mousedown', (e) => {{
      if (e.button !== 0) return;
      e.preventDefault();
      post('win_resize', edge.dataset.resize);
    }});
  }});

  window.__mdviewSetMaximized = (maxed) => {{
    document.body.classList.toggle('maximized', !!maxed);
    const maxBtn = ui('mdview-ui-btn-win-max');
    if (maxBtn) maxBtn.setAttribute('aria-label', maxed ? '이전 크기로 복원' : '최대화');
    const svg = ui('mdview-ui-ico-max');
    if (svg) {{
      svg.innerHTML = maxed
        ? '<path d="M2.5 3.5h5v5h-5zM3.5 3.5V1.5h5v5h-1" stroke="currentColor" stroke-width="1.1"/>'
        : '<rect x="1.5" y="1.5" width="7" height="7" stroke="currentColor" stroke-width="1.1"/>';
    }}
  }};

  if (window.matchMedia) {{
    window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {{
      if (!ux && theme === 'auto') applyTheme();
    }});
  }}

  // Welcome button delegation (scoped strictly to empty-doc welcome state)
  document.addEventListener('click', (e) => {{
    if (e.defaultPrevented || !document.body.classList.contains('empty-doc')) return;
    if (e.target.closest('.welcome [data-action="open"]')) post('open', {{ scroll_y: getDocScrollY() }});
  }});

  window.addEventListener('keydown', (e) => {{
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === 'Home' || e.key === 'End') {{
      if (!e.altKey) cancelPendingScrollRestore();
    }} else if (e.key === 'ArrowDown' || e.key === 'ArrowUp' || e.key === 'PageDown' || e.key === 'PageUp' || e.key === ' ') {{
      if (!e.ctrlKey && !e.altKey) cancelPendingScrollRestore();
    }}
    if (e.key === 'Escape') {{
      closeCtxMenu();
      closeEditMenu();
      closeFindOpts();
      hideLinkTooltip();
      hidePillTip();
      if (findOpen) closeFindBar();
      return;
    }}
    if (e.key === 'F5') {{
      e.preventDefault();
      post('reload', null);
      return;
    }}
    if (e.key === 'F3') {{
      e.preventDefault();
      stepFind(e.shiftKey ? -1 : 1);
      return;
    }}
    if (e.key === 'BrowserBack') {{
      e.preventDefault();
      if (ux) ux.goBackOrPost();
      else post('back', {{ scroll_y: getDocScrollY() }});
      return;
    }}
    if (e.key === 'BrowserForward') {{
      e.preventDefault();
      if (ux) ux.goForwardOrPost();
      else post('forward', {{ scroll_y: getDocScrollY() }});
      return;
    }}
    const inInput = document.activeElement && (document.activeElement.tagName === 'INPUT' || document.activeElement.tagName === 'TEXTAREA');
    if (e.ctrlKey && !e.altKey) {{
      const k = e.key.toLowerCase();
      if (k === 'f') {{ e.preventDefault(); openFindBar(); }}
      else if (k === 'e') {{ e.preventDefault(); openEditMenu(); }}
      else if (k === 'o') {{ e.preventDefault(); post('open', {{ scroll_y: getDocScrollY() }}); }}
      else if (k === 'r') {{ e.preventDefault(); post('reload', null); }}
      else if (k === 'b') {{ e.preventDefault(); toggleToc(); }}
      else if (k === 't' && !e.shiftKey) {{
        e.preventDefault();
        if (ux) ux.toggleTheme();
        else toggleTheme();
      }}
      else if (k === 'w') {{
        e.preventDefault();
        post('close_tab', {{ tab_id: null, scroll_y: getDocScrollY() }});
      }}
      else if (e.key === 'Tab') {{
        e.preventDefault();
        post('cycle_tab', {{ delta: e.shiftKey ? -1 : 1, scroll_y: getDocScrollY(), source_tab_id: activeTabId }});
      }}
      else if (e.key === 'PageDown') {{
        e.preventDefault();
        post('cycle_tab', {{ delta: 1, scroll_y: getDocScrollY(), source_tab_id: activeTabId }});
      }}
      else if (e.key === 'PageUp') {{
        e.preventDefault();
        post('cycle_tab', {{ delta: -1, scroll_y: getDocScrollY(), source_tab_id: activeTabId }});
      }}
      else if (k >= '1' && k <= '9') {{
        e.preventDefault();
        post('select_tab_index', {{ index: Number(k) - 1, scroll_y: getDocScrollY(), source_tab_id: activeTabId }});
      }}
      else if (k === '=' || k === '+') {{
        e.preventDefault();
        if (isImageTab) setActiveImageScale(activeImage.scale * 1.2, false);
        else if (ux) ux.stepDocZoom(0.1);
        else {{ zoom += 0.1; applyZoom(); }}
      }}
      else if (k === '-') {{
        e.preventDefault();
        if (isImageTab) setActiveImageScale(activeImage.scale / 1.2, false);
        else if (ux) ux.stepDocZoom(-0.1);
        else {{ zoom -= 0.1; applyZoom(); }}
      }}
      else if (k === '0') {{
        e.preventDefault();
        if (isImageTab) fitActiveImage();
        else if (ux) ux.resetDocZoom();
        else {{ zoom = 1; applyZoom(); }}
      }}
    }} else if (e.altKey && e.key === 'ArrowLeft') {{
      e.preventDefault();
      if (ux) ux.goBackOrPost();
      else post('back', {{ scroll_y: getDocScrollY() }});
    }} else if (e.altKey && e.key === 'ArrowRight') {{
      e.preventDefault();
      if (ux) ux.goForwardOrPost();
      else post('forward', {{ scroll_y: getDocScrollY() }});
    }} else if (isImageTab && !inInput && !e.altKey && !e.ctrlKey && !e.metaKey) {{
      if (e.key === '0') {{ e.preventDefault(); fitActiveImage(); }}
      else if (e.key === '1') {{ e.preventDefault(); setActiveImageScale(1, true); }}
      else if (e.key === '+' || e.key === '=') {{ e.preventDefault(); setActiveImageScale(activeImage.scale * 1.2, false); }}
      else if (e.key === '-') {{ e.preventDefault(); setActiveImageScale(activeImage.scale / 1.2, false); }}
    }}
  }});

  // Full SPA state switch (navigation, back/forward, tab switch, image tab, code tab)
  window.__mdviewRenderState = (data) => {{
    renderGeneration++;
    cancelImageDrag();
    if (ux && typeof ux.beforeRenderState === 'function') ux.beforeRenderState();
    cancelPendingScrollRestore();
    clearTimeout(findDebounce);
    findDebounce = null;
    closeCtxMenu();
    closeEditMenu();
    closeFindOpts();
    hideLinkTooltip();
    const baseEl = ui('mdview-ui-base');
    if (data.base_href) baseEl.setAttribute('href', data.base_href);
    else baseEl.removeAttribute('href');

    document.body.classList.toggle('has-doc', !!data.has_doc);
    document.body.classList.toggle('empty-doc', !data.has_doc);
    hasLocalFile = !!data.has_local_file;
    activeTabId = data.active_tab_id ?? null;
    if (data.editor_info) editorInfo = data.editor_info;
    if (editBtnEl) editBtnEl.disabled = !hasLocalFile;

    const wasImageTab = isImageTab;
    const nextIsImageTab = data.kind === 'image' && !!data.image;
    isImageTab = nextIsImageTab;

    document.title = data.title || 'mdview';
    ui('mdview-ui-doc-title').textContent = data.title || 'mdview';
    ui('mdview-ui-doc-meta').textContent = data.meta || '';
    updateNavButtons(!!data.can_back, data.back_title || '', !!data.can_forward, data.forward_title || '');
    renderTabs(data.tabs || []);

    if (nextIsImageTab) {{
      isCodeTab = false;
      document.body.classList.remove('is-code-tab');
      if (findOpen) closeFindBar();
      // Release previous document DOM & TOC so closing a background doc does not leak memory.
      const mdEl = ui('mdview-ui-md-content');
      if (mdEl) mdEl.innerHTML = '';
      const tocEl = ui('mdview-ui-toc-list');
      if (tocEl) tocEl.innerHTML = '';
      const restored = ux ? ux.onRenderState(data) : null;
      loadImageTabView(data.image, restored);
    }} else {{
      if (wasImageTab) {{
        imgViewEl.removeAttribute('src');
        activeImage.src = activeImage.pathDisplay = activeImage.loadedMeta = '';
      }}
      isImageTab = false;
      isCodeTab = data.kind === 'code';
      document.body.classList.remove('is-image-tab');
      document.body.classList.toggle('is-code-tab', isCodeTab);
      const mdEl = ui('mdview-ui-md-content');
      mdEl.innerHTML = data.body_html || '';
      ui('mdview-ui-toc-list').innerHTML = data.toc_html || '';
      enhanceCodeBlocks();

      const applyScroll = () => {{
        if (data.fragment) {{
          pendingRestoreFragment = data.fragment;
          if (scrollToFragment(data.fragment, false, true)) return;
          pendingRestoreFragment = null;
        }}
        if (Number.isFinite(data.scroll_y) && data.scroll_y > 0) {{
          scheduleScrollRestore(data.scroll_y);
        }} else {{
          setDocScrollY(0, false);
        }}
      }};
      applyScroll();
      // Re-apply pending scroll as lazy images finish expanding the page height
      mdEl.querySelectorAll('img').forEach((im) => {{
        if (!im.complete) im.addEventListener('load', reapplyPendingScrollRestore, {{ once: true }});
      }});
      if (ux) ux.onRenderState(data);
      if (findOpen) runFind(false, false);
      else if (mainScrollEl) mainScrollEl.focus({{ preventScroll: true }});
    }}

    applyToc();
    if (data.toast) showToast(data.toast);
  }};

  window.__mdviewSetEditorInfo = (info) => {{
    if (info) editorInfo = info;
  }};

  window.__mdviewSetRecentFiles = (items) => {{
    if (document.body.classList.contains('empty-doc') && ux) {{
      ux.renderRecentFiles(items);
    }}
  }};

  window.__mdviewResetGalleryNav = () => {{
    if (ux && typeof ux.resetGalleryNav === 'function') ux.resetGalleryNav();
  }};

  window.__mdviewRetryGalleryStep = (tabId, galleryId, index, dir) => {{
    ux?.retryGalleryStep(tabId, galleryId, index, dir);
  }};

  window.__mdviewSetTabs = (tabs) => {{
    renderTabs(tabs || []);
    if (ux) ux.setTabs(tabs || []);
    if (isImageTab && activeImage.loadedMeta) updateActiveTabMetaTip(activeImage.loadedMeta);
    if (isImageTab && activeImage.fitMode) fitActiveImage();
  }};

  window.__mdviewSetNavState = (nav) => {{
    if (!nav) return;
    updateNavButtons(!!nav.can_back, nav.back_title || '', !!nav.can_forward, nav.forward_title || '');
    if (ux) ux.setHostNavState(!!nav.can_back, nav.back_title || '', !!nav.can_forward, nav.forward_title || '');
  }};

  window.__mdviewScrollTo = (frag) => {{
    cancelPendingScrollRestore();
    if (frag) {{
      if (ux) ux.jumpToAnchor(frag, true);
      else scrollToFragment(frag, true);
    }} else setDocScrollY(0, true);
  }};

  // Live reload hook preserving scroll position across async Mermaid/KaTeX/image expansion
  window.__mdviewUpdate = (data) => {{
    renderGeneration++;
    closeCtxMenu();
    closeEditMenu();
    closeFindOpts();
    hideLinkTooltip();
    clearTimeout(findDebounce);
    findDebounce = null;
    const scrollY = getDocScrollY();
    document.title = data.title;
    document.body.classList.remove('empty-doc');
    document.body.classList.add('has-doc');
    ui('mdview-ui-doc-title').textContent = data.title;
    ui('mdview-ui-doc-meta').textContent = data.meta;
    updateActiveTabMetaTip(data.meta);
    const mdEl = ui('mdview-ui-md-content');
    mdEl.innerHTML = data.body_html;
    ui('mdview-ui-toc-list').innerHTML = data.toc_html;
    enhanceCodeBlocks();
    if (data.preserve_scroll) {{
      scheduleScrollRestore(scrollY);
      mdEl.querySelectorAll('img').forEach((im) => {{
        if (!im.complete) im.addEventListener('load', reapplyPendingScrollRestore, {{ once: true }});
      }});
    }} else {{
      cancelPendingScrollRestore();
      setDocScrollY(0, false);
    }}
    if (ux) ux.onLiveUpdate();
    if (findOpen) runFind(false, true);
    showToast(data.manual ? '새로고침됨' : '파일 변경 감지 — 자동 갱신됨');
  }};

  window.__mdviewSetDrag = (on) => {{
    document.body.classList.toggle('dragging', !!on);
  }};

  window.__mdviewSetMem = (info) => {{
    const el = ui('mdview-ui-mem-badge');
    if (!el || !info) return;
    el.textContent = info.label;
    el.dataset.tip = info.tooltip || '총 메모리 (본체 + WebView2)';
    el.dataset.key = '';
    el.removeAttribute('title');
    if (pillTipTarget === el && pillTipEl?.classList.contains('show')) {{
      showPillTip(el);
    }}
  }};

  window.__mdviewToast = (msg) => showToast(msg);

  const ux = window.MdviewUx
    ? window.MdviewUx.createMdviewUx({{
        idPrefix: 'mdview-ui-',
        scrollContainer: mainScrollEl,
        enableTextMathFallback: false,
        elements: {{
          content: ui('mdview-ui-md-content'),
          tocList: ui('mdview-ui-toc-list'),
          tocSidebar: ui('mdview-ui-toc-sidebar'),
          tabbar: ui('mdview-ui-tabbar'),
          docTitle: ui('mdview-ui-doc-title'),
          btnTheme: ui('mdview-ui-btn-theme'),
          btnBack: ui('mdview-ui-btn-back'),
          btnForward: ui('mdview-ui-btn-forward'),
          btnZoomIn: ui('mdview-ui-btn-zoom-in'),
          btnZoomOut: ui('mdview-ui-btn-zoom-out'),
          imageStage: ui('mdview-ui-image-stage'),
          imageViewport: ui('mdview-ui-image-viewport'),
          imageViewEl: ui('mdview-ui-image-view-el'),
          imageControls: ui('mdview-ui-image-controls'),
          imgZoomLabel: ui('mdview-ui-img-zoom-label'),
          imgCheckerBtn: ui('mdview-ui-img-checker'),
          imgGalleryGroup: ui('mdview-ui-img-gallery-group'),
          imgGalleryPrev: ui('mdview-ui-img-gallery-prev'),
          imgGalleryNext: ui('mdview-ui-img-gallery-next'),
          imgGalleryCount: ui('mdview-ui-img-gallery-count'),
          imgEdgePrev: ui('mdview-ui-img-edge-prev'),
          imgEdgeNext: ui('mdview-ui-img-edge-next'),
          ctxMenu: ui('mdview-ui-ctx-menu'),
          editMenu: editMenuEl,
          findOptsPop: findOptsPopEl,
          findBar: findBarEl,
          toast: ui('mdview-ui-toast'),
        }},
        post,
        showToast,
        openCtxMenu,
        closeCtxMenu,
        copyText: copyTextToClipboard,
        getIsImageTab: () => isImageTab,
        getIsCodeTab: () => isCodeTab,
        getActiveTabId: () => activeTabId,
        getActiveImage: () => activeImage,
        applyImageTransform,
        fitActiveImage,
        scrollToFragment,
        onProgrammaticScroll: cancelPendingScrollRestore,
        onImageWheelZoom: cancelImageDrag,
        onRichContentRendered: () => {{
          reapplyPendingScrollRestore();
          if (findOpen) runFind(false, true);
        }},
      }})
    : null;

  if (!ux) {{
    applyZoom();
    applyTheme();
  }}
  applyTocWidth(false);
  applyToc();
  const initTabs = {init_tabs_json};
  const initRecentFiles = {init_recent_json};
  renderTabs(initTabs);
  const startupToast = {init_toast_json};
  if (startupToast) showToast(startupToast, 4000);
  enhanceCodeBlocks();
  if (ux) {{
    ux.init({{
      has_doc: document.body.classList.contains('has-doc'),
      kind: '{init_kind}',
      path_display: {init_path_display_json},
      tabs: initTabs,
      active_tab_id: {active_tab_id_json},
      image: isImageTab ? {{
        src_url: activeImage.src,
        path_display: activeImage.pathDisplay,
        is_local: activeImage.isLocal,
        meta: activeImage.baseMeta,
        image_gallery: {init_img_gallery_json},
        gallery_id: {init_gallery_id},
        image_gallery_index: {init_img_gallery_index},
      }} : null,
      recent_files: initRecentFiles,
    }});
  }}
  if (isImageTab && activeImage.src) {{
    loadImageTabView({{
      src_url: activeImage.src,
      path_display: activeImage.pathDisplay,
      is_local: activeImage.isLocal,
      meta: activeImage.baseMeta,
    }});
  }} else {{
    if (initialFragment) {{
      pendingRestoreFragment = initialFragment;
      const initialGeneration = renderGeneration;
      requestAnimationFrame(() => {{
        if (initialGeneration === renderGeneration && pendingRestoreFragment === initialFragment) {{
          scrollToFragment(initialFragment, false, true);
        }}
      }});
      ui('mdview-ui-md-content')?.querySelectorAll('img').forEach((im) => {{
        if (!im.complete) im.addEventListener('load', reapplyPendingScrollRestore, {{ once: true }});
      }});
    }}
    if (document.body.classList.contains('has-doc') && mainScrollEl) {{
      mainScrollEl.focus({{ preventScroll: true }});
    }}
  }}
  post('page_ready', null);
}})();
</script>
</body>
</html>
"#
    )
}

pub fn render_toc_html(items: &[crate::markdown::TocItem]) -> String {
    if items.is_empty() {
        return "<li class=\"toc-item\"><span style=\"padding:4px 8px;display:block;font-size:12px;color:var(--fg-muted)\">목차 없음</span></li>".to_owned();
    }
    let mut out = String::new();
    for item in items {
        let cls = match item.level {
            1 => "toc-item toc-l1",
            2 => "toc-item toc-l2",
            3 => "toc-item toc-l3",
            _ => "toc-item toc-l4",
        };
        out.push_str(&format!(
            "<li class=\"{cls}\"><a href=\"#{}\" title=\"{}\">{}</a></li>",
            escape_html(&item.id),
            escape_html(&item.text),
            escape_html(&item.text)
        ));
    }
    out
}

fn welcome_html() -> &'static str {
    r#"<div class="welcome">
  <h1>mdview</h1>
  <p>Markdown 파일을 드래그하거나 + 아이콘을 클릭하세요.</p>
  <div class="shortcuts">
    <div class="shortcut-row"><span>파일 열기</span><kbd>Ctrl+O</kbd></div>
    <div class="shortcut-row"><span>문서 내 찾기</span><kbd>Ctrl+F</kbd></div>
    <div class="shortcut-row"><span>목차 토글</span><kbd>Ctrl+B</kbd></div>
    <div class="shortcut-row"><span>확대 / 축소</span><kbd>Ctrl+±</kbd></div>
    <div class="shortcut-row"><span>새로고침</span><kbd>Ctrl+R</kbd></div>
    <div class="shortcut-row"><span>편집기로 수정</span><kbd>Ctrl+E</kbd></div>
    <div class="shortcut-row"><span>테마 전환</span><kbd>Ctrl+T</kbd></div>
    <div class="shortcut-row"><span>닫은 탭 복구</span><kbd>Ctrl+Shift+T</kbd></div>
  </div>
  <div id="mdview-ui-recent-files"></div>
</div>"#
}

fn json_for_inline_script<T: serde::Serialize>(val: &T) -> String {
    serde_json::to_string(val)
        .unwrap_or_else(|_| "null".to_owned())
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn escape_html(s: &str) -> String {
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
