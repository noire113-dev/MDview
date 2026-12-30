#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod markdown;
mod memstat;
mod single_instance;
mod template;
mod uninstall;
mod vendor;
mod win_snap;

use std::borrow::Cow;
use std::collections::HashSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{ResizeDirection, Window, WindowBuilder};
use wry::http::{Response, StatusCode, Uri, header};
use wry::{DragDropEvent, WebContext, WebViewBuilder};

use crate::config::{AppConfig, EditorInfo, RecentFileItem, editor_display_name};
use crate::markdown::{
    RenderedDoc, format_bytes, is_text_code_ext, normalize_abs_key, path_to_abs_protocol_url,
    render_code_file, render_markdown_file,
};
use crate::memstat::{MemReport, measure_app_memory};
use crate::template::{ImageViewInfo, InitialContent, build_document_html, render_toc_html};

const DOCUMENT_URL: &str = "http://mdlocal.localhost/__mdview_doc__";
const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;
const MAX_GALLERY_IMAGES: usize = 500;

#[derive(Debug)]
enum UserEvent {
    PageReady,
    RevealWindowFallback,
    ShowToast(String),
    ExternalOpenRequest {
        paths: Vec<PathBuf>,
        fragment: Option<String>,
    },
    DropFiles(Vec<PathBuf>),
    OpenBatch {
        paths: Vec<PathBuf>,
        current_scroll_y: f64,
        fragment: Option<String>,
        from_drop: bool,
        source_tab_id: Option<u64>,
    },
    OpenFile {
        recent_generation: Option<u64>,
        path: PathBuf,
        new_tab: bool,
        push_history: bool,
        current_scroll_y: f64,
        fragment: Option<String>,
        source_tab_id: Option<u64>,
    },
    OpenLink {
        url: String,
        new_tab: bool,
        current_scroll_y: f64,
        source_tab_id: Option<u64>,
    },
    OpenImage {
        recent_generation: Option<u64>,
        request: ImageRequest,
        current_scroll_y: f64,
        trusted: bool,
        from_document: bool,
        source_tab_id: Option<u64>,
    },
    OpenCode {
        recent_generation: Option<u64>,
        path: PathBuf,
        current_scroll_y: f64,
        source_tab_id: Option<u64>,
    },
    EditCurrent {
        mode: String,
        editor_path: Option<String>,
    },
    ClearCustomEditor,
    OpenNewWindow {
        url: Option<String>,
        tab_id: Option<u64>,
        detach: bool,
    },
    OpenExternal {
        url: String,
    },
    RevealInExplorer {
        tab_id: Option<u64>,
    },
    CloseOtherTabs {
        tab_id: u64,
        current_scroll_y: f64,
    },
    ReopenClosedTab {
        current_scroll_y: f64,
    },
    ReopenClosedResolved {
        closed: ClosedTab,
        current_scroll_y: f64,
        source_tab_id: Option<u64>,
        exists: bool,
        confirmed_missing: bool,
        remote_root_reachable: bool,
        generation: u64,
    },
    OpenRecentFile {
        path: String,
        source_tab_id: Option<u64>,
    },
    OpenRecentResolved {
        path: String,
        source_tab_id: Option<u64>,
        exists: bool,
        confirmed_missing: bool,
        remote_root_reachable: bool,
        generation: u64,
    },
    SwitchTab {
        tab_id: u64,
        current_scroll_y: f64,
        source_tab_id: Option<u64>,
    },
    CycleTab {
        delta: isize,
        current_scroll_y: f64,
        source_tab_id: Option<u64>,
    },
    SelectTabIndex {
        index: usize,
        current_scroll_y: f64,
        source_tab_id: Option<u64>,
    },
    ReorderTab {
        tab_id: u64,
        to_index: usize,
    },
    CloseTab {
        tab_id: Option<u64>,
        current_scroll_y: f64,
        detached: bool,
    },
    ReloadFile {
        tab_id: Option<u64>,
        path: Option<PathBuf>,
        preserve_scroll: bool,
        manual: bool,
        retry_count: u8,
    },
    PickFileDialog {
        current_scroll_y: f64,
    },
    GoBack {
        current_scroll_y: f64,
        source_tab_id: Option<u64>,
    },
    GoForward {
        current_scroll_y: f64,
        source_tab_id: Option<u64>,
    },
    DragHover(bool),
    WindowDrag,
    WindowResize(String),
    WindowMinimize,
    WindowToggleMaximize,
    WindowClose,
    UpdateMemStat(MemReport),
}

impl UserEvent {
    // A recent file may queue a further code/image open. Check every hop,
    // including a request that originated on the welcome screen (no tab).
    fn stale_recent_open(&self, nav_generation: u64, state: &Mutex<AppState>) -> bool {
        match *self {
            Self::OpenRecentResolved {
                generation,
                source_tab_id,
                ..
            }
            | Self::OpenFile {
                recent_generation: Some(generation),
                source_tab_id,
                ..
            }
            | Self::OpenCode {
                recent_generation: Some(generation),
                source_tab_id,
                ..
            }
            | Self::OpenImage {
                recent_generation: Some(generation),
                source_tab_id,
                ..
            } => {
                generation != nav_generation
                    || state.lock().unwrap().active_tab().map(|t| t.id) != source_tab_id
            }
            _ => false,
        }
    }
}

#[derive(Deserialize)]
struct IpcMessage {
    cmd: String,
    payload: Option<serde_json::Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ImageRequest {
    src: Option<String>,
    #[serde(alias = "replace_active")]
    replace_tab: bool,
    image_gallery: Vec<String>,
    image_gallery_index: Option<usize>,
    gallery_id: Option<u64>,
    step_dir: Option<isize>,
}

impl ImageRequest {
    fn single(src: String) -> Self {
        Self {
            src: Some(src),
            ..Self::default()
        }
    }

    fn from_ipc(payload: serde_json::Value) -> Option<Self> {
        let mut req: Self = serde_json::from_value(payload).ok()?;
        if let Some(dir) = req.step_dir {
            let index = req.image_gallery_index?;
            let bound = if req.image_gallery.is_empty() {
                MAX_GALLERY_IMAGES
            } else {
                req.image_gallery.len()
            };
            if !req.replace_tab || !matches!(dir, -1 | 1) || index >= bound {
                return None;
            }
        } else if req.src.as_deref().is_none_or(str::is_empty) {
            return None;
        }
        (req.image_gallery, req.image_gallery_index) = window_gallery(
            req.image_gallery,
            req.image_gallery_index,
            req.src.as_deref().unwrap_or(""),
            MAX_GALLERY_IMAGES,
        );
        Some(req)
    }
}

#[derive(Serialize)]
struct LiveUpdatePayload {
    title: String,
    meta: String,
    body_html: String,
    toc_html: String,
    preserve_scroll: bool,
    manual: bool,
}

#[derive(Serialize)]
struct TabSummary {
    id: u64,
    title: String,
    meta: String,
    path_display: String,
    is_local: bool,
    active: bool,
}

#[derive(Serialize)]
struct ImagePayload {
    src_url: String,
    path_display: String,
    is_local: bool,
    meta: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    image_gallery: Option<Vec<String>>,
    gallery_id: u64,
    image_gallery_index: usize,
}

#[derive(Serialize)]
struct ViewStatePayload {
    has_doc: bool,
    has_local_file: bool,
    kind: &'static str,
    title: String,
    path_display: String,
    active_tab_id: Option<u64>,
    meta: String,
    base_href: Option<String>,
    body_html: String,
    toc_html: String,
    image: Option<ImagePayload>,
    can_back: bool,
    back_title: Option<String>,
    can_forward: bool,
    forward_title: Option<String>,
    tabs: Vec<TabSummary>,
    recent_files: Vec<RecentFileItem>,
    scroll_y: Option<f64>,
    fragment: Option<String>,
    toast: Option<String>,
    editor_info: EditorInfo,
}

#[derive(Serialize)]
struct NavStatePayload {
    can_back: bool,
    back_title: Option<String>,
    can_forward: bool,
    forward_title: Option<String>,
}

#[derive(Clone, Debug)]
struct HistoryEntry {
    path: PathBuf,
    scroll_y: f64,
    fragment: Option<String>,
}

#[derive(Clone, Debug)]
struct ClosedTab {
    path: PathBuf,
    scroll_y: f64,
    fragment: Option<String>,
}

#[derive(Clone)]
struct GalleryEntry {
    url: String,
    allowed_key: Option<PathBuf>,
}

#[derive(Clone, Default)]
struct ImageGallery {
    id: u64,
    entries: Vec<GalleryEntry>,
}

impl ImageGallery {
    fn urls(&self) -> Vec<String> {
        self.entries.iter().map(|entry| entry.url.clone()).collect()
    }
}

struct ImageDoc {
    title: String,
    path_display: String,
    src_url: String,
    meta: String,
    allowed_abs_path: Option<PathBuf>,
    doc_unc_share: Option<String>,
    is_local: bool,
    gallery: Arc<ImageGallery>,
    gallery_index: usize,
}

impl ImageDoc {
    fn local_fragment(&self) -> Option<&str> {
        if self.is_local {
            raw_fragment(&self.src_url)
        } else {
            None
        }
    }

    fn inherit_gallery(&mut self, previous: &Self) {
        self.gallery = Arc::clone(&previous.gallery);
        self.gallery_index = previous.gallery_index;
        if self.doc_unc_share.is_none() {
            self.doc_unc_share = previous.doc_unc_share.clone();
        }
    }
}

struct PendingRender {
    fragment: Option<String>,
    toast: Option<String>,
}

enum TabContent {
    Markdown(RenderedDoc),
    Code(RenderedDoc),
    Image(ImageDoc),
}

struct TabState {
    id: u64,
    file_path: Option<PathBuf>,
    remote_key: Option<String>,
    content: TabContent,
    last_modified: Option<SystemTime>,
    scroll_y: f64,
    back_stack: Vec<HistoryEntry>,
    forward_stack: Vec<HistoryEntry>,
    opener_tab_id: Option<u64>,
}

impl TabState {
    fn image_fragment(&self) -> Option<&str> {
        match &self.content {
            TabContent::Image(img) => img.local_fragment(),
            _ => None,
        }
    }

    fn into_closed(self) -> Option<ClosedTab> {
        Some(ClosedTab {
            fragment: self.image_fragment().map(str::to_owned),
            path: self.file_path?,
            scroll_y: self.scroll_y,
        })
    }

    fn title(&self) -> &str {
        match &self.content {
            TabContent::Markdown(d) | TabContent::Code(d) => &d.title,
            TabContent::Image(i) => &i.title,
        }
    }

    fn path_display(&self) -> &str {
        match &self.content {
            TabContent::Markdown(d) | TabContent::Code(d) => &d.path_display,
            TabContent::Image(i) => &i.path_display,
        }
    }

    fn meta(&self) -> String {
        match &self.content {
            TabContent::Markdown(d) | TabContent::Code(d) => format!(
                "{} · {} lines · {}",
                d.encoding,
                d.line_count,
                markdown::format_bytes(d.byte_size)
            ),
            TabContent::Image(i) => i.meta.clone(),
        }
    }
}

struct AppState {
    tabs: Vec<TabState>,
    active_tab: Option<usize>,
    next_tab_id: u64,
    initial_fragment: Option<String>,
    initial_toast: Option<String>,
    closed_tabs: Vec<ClosedTab>,
    config: AppConfig,
}

impl AppState {
    fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active_tab: None,
            next_tab_id: 1,
            initial_fragment: None,
            initial_toast: None,
            closed_tabs: Vec::new(),
            config: AppConfig::load(),
        }
    }

    fn active_tab(&self) -> Option<&TabState> {
        self.active_tab.and_then(|i| self.tabs.get(i))
    }

    fn active_tab_mut(&mut self) -> Option<&mut TabState> {
        self.active_tab.and_then(|i| self.tabs.get_mut(i))
    }

    fn current_file(&self) -> Option<&PathBuf> {
        self.active_tab().and_then(|t| t.file_path.as_ref())
    }

    fn matches_watch(&self, tab_id: Option<u64>, path: Option<&Path>) -> bool {
        self.active_tab().is_some_and(|tab| {
            Some(tab.id) == tab_id && path.is_some() && tab.file_path.as_deref() == path
        })
    }

    fn tab_summaries(&self) -> Vec<TabSummary> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(i, t)| TabSummary {
                id: t.id,
                title: t.title().to_owned(),
                meta: t.meta(),
                path_display: t
                    .file_path
                    .as_deref()
                    .map(|path| strip_verbatim_prefix(path).display().to_string())
                    .unwrap_or_else(|| t.path_display().to_owned()),
                is_local: t.file_path.is_some(),
                active: self.active_tab == Some(i),
            })
            .collect()
    }

    fn build_view_payload(
        &self,
        scroll_y: Option<f64>,
        fragment: Option<String>,
        toast: Option<String>,
    ) -> ViewStatePayload {
        self.view_payload(scroll_y, fragment, toast, true)
    }

    fn image_opener_tab(&self, tab: &TabState) -> Option<&TabState> {
        if !matches!(tab.content, TabContent::Image(_)) {
            return None;
        }
        let opener_id = tab.opener_tab_id?;
        if opener_id == tab.id {
            return None;
        }
        self.tabs.iter().find(|t| t.id == opener_id)
    }

    fn nav_state_for_active(&self) -> NavStatePayload {
        let Some(tab) = self.active_tab() else {
            return NavStatePayload {
                can_back: false,
                back_title: None,
                can_forward: false,
                forward_title: None,
            };
        };
        if let Some(opener) = self.image_opener_tab(tab) {
            return NavStatePayload {
                can_back: true,
                back_title: Some(opener.title().to_owned()),
                can_forward: false,
                forward_title: None,
            };
        }
        let back_title = tab
            .back_stack
            .last()
            .and_then(|e| e.path.file_name())
            .and_then(|n| n.to_str())
            .map(|s| s.to_owned());
        let forward_title = tab
            .forward_stack
            .last()
            .and_then(|e| e.path.file_name())
            .and_then(|n| n.to_str())
            .map(|s| s.to_owned());
        NavStatePayload {
            can_back: !tab.back_stack.is_empty(),
            back_title,
            can_forward: !tab.forward_stack.is_empty(),
            forward_title,
        }
    }

    fn view_payload(
        &self,
        scroll_y: Option<f64>,
        fragment: Option<String>,
        toast: Option<String>,
        include_gallery: bool,
    ) -> ViewStatePayload {
        let editor_info = self.config.editor_info();
        if let Some(tab) = self.active_tab() {
            let has_local_file = tab.file_path.is_some();
            let path_display = tab
                .file_path
                .as_deref()
                .map(|p| strip_verbatim_prefix(p).display().to_string())
                .unwrap_or_else(|| tab.path_display().to_owned());
            let active_tab_id = Some(tab.id);
            let nav = self.nav_state_for_active();
            match &tab.content {
                TabContent::Markdown(doc) => {
                    let meta = format!(
                        "{} · {} lines · {}",
                        doc.encoding,
                        doc.line_count,
                        format_bytes(doc.byte_size)
                    );
                    ViewStatePayload {
                        has_doc: true,
                        has_local_file,
                        kind: "markdown",
                        title: doc.title.clone(),
                        path_display,
                        active_tab_id,
                        meta,
                        base_href: tab.file_path.as_deref().and_then(file_parent_base_href),
                        body_html: doc.body_html.clone(),
                        toc_html: render_toc_html(&doc.toc),
                        image: None,
                        can_back: nav.can_back,
                        back_title: nav.back_title,
                        can_forward: nav.can_forward,
                        forward_title: nav.forward_title,
                        tabs: self.tab_summaries(),
                        recent_files: Vec::new(),
                        scroll_y,
                        fragment,
                        toast,
                        editor_info,
                    }
                }
                TabContent::Code(doc) => {
                    let meta = format!(
                        "{} · {} lines · {}",
                        doc.encoding,
                        doc.line_count,
                        format_bytes(doc.byte_size)
                    );
                    ViewStatePayload {
                        has_doc: true,
                        has_local_file,
                        kind: "code",
                        title: doc.title.clone(),
                        path_display,
                        active_tab_id,
                        meta,
                        base_href: None,
                        body_html: doc.body_html.clone(),
                        toc_html: String::new(),
                        image: None,
                        can_back: nav.can_back,
                        back_title: nav.back_title,
                        can_forward: nav.can_forward,
                        forward_title: nav.forward_title,
                        tabs: self.tab_summaries(),
                        recent_files: Vec::new(),
                        scroll_y,
                        fragment: None,
                        toast,
                        editor_info,
                    }
                }
                TabContent::Image(img) => ViewStatePayload {
                    has_doc: true,
                    has_local_file,
                    kind: "image",
                    title: img.title.clone(),
                    path_display,
                    active_tab_id,
                    meta: img.meta.clone(),
                    base_href: None,
                    body_html: String::new(),
                    toc_html: String::new(),
                    image: Some(ImagePayload {
                        src_url: img.src_url.clone(),
                        path_display: img.path_display.clone(),
                        is_local: img.is_local,
                        meta: img.meta.clone(),
                        image_gallery: include_gallery.then(|| img.gallery.urls()),
                        gallery_id: img.gallery.id,
                        image_gallery_index: img.gallery_index,
                    }),
                    can_back: nav.can_back,
                    back_title: nav.back_title,
                    can_forward: nav.can_forward,
                    forward_title: nav.forward_title,
                    tabs: self.tab_summaries(),
                    recent_files: Vec::new(),
                    scroll_y: Some(0.0),
                    fragment: None,
                    toast,
                    editor_info,
                },
            }
        } else {
            ViewStatePayload {
                has_doc: false,
                has_local_file: false,
                kind: "empty",
                title: "mdview".to_owned(),
                path_display: String::new(),
                active_tab_id: None,
                meta: "Local Markdown Viewer".to_owned(),
                base_href: None,
                body_html: String::new(),
                toc_html: String::new(),
                image: None,
                can_back: false,
                back_title: None,
                can_forward: false,
                forward_title: None,
                tabs: Vec::new(),
                recent_files: self.config.recent_items(),
                scroll_y: Some(0.0),
                fragment: None,
                toast,
                editor_info,
            }
        }
    }

    /// Append in the supplied order, deduplicating already-open files and activating the first
    /// file that opened (or matched an existing tab). Never replaces an existing document or changes its history.
    fn open_batch(
        &mut self,
        paths: Vec<PathBuf>,
        current_scroll_y: f64,
        source_tab_id: Option<u64>,
        fragment: Option<&str>,
    ) -> (bool, Option<String>) {
        let mut first_target: Option<usize> = None;
        let mut errors = Vec::new();
        for path in paths {
            let canonical = std::fs::canonicalize(&path).unwrap_or(path);
            if !canonical.is_file() {
                errors.push(format!(
                    "파일을 찾을 수 없습니다: {}",
                    strip_verbatim_prefix(&canonical).display()
                ));
                continue;
            }
            let view = fragment.filter(|_| {
                first_target.is_none()
                    && canonical
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
            });
            if let Some(existing_idx) = self.find_tab_by_local_target(&canonical, view) {
                refresh_tab_if_stale(&mut self.tabs[existing_idx]);
                if first_target.is_none() {
                    first_target = Some(existing_idx);
                }
                continue;
            }
            let mtime = file_mtime(&canonical);
            let result = if is_image_ext(&canonical) {
                build_local_image_doc(&canonical, view, None).map(TabContent::Image)
            } else if is_text_code_ext(&canonical) {
                render_code_file(&canonical).map(TabContent::Code)
            } else {
                render_markdown_file(&canonical).map(TabContent::Markdown)
            };
            match result {
                Ok(content) => {
                    let idx = self.append_tab(Some(canonical), None, content, mtime);
                    if first_target.is_none() {
                        first_target = Some(idx);
                    }
                }
                Err(error) => errors.push(error),
            }
        }
        let opened = first_target.is_some();
        if let Some(target) = first_target {
            if let Some(tab) = self.active_tab_mut() {
                if source_tab_id.is_none() || source_tab_id == Some(tab.id) {
                    tab.scroll_y = current_scroll_y;
                }
            }
            self.active_tab = Some(target);
        }
        let toast = match errors.len() {
            0 => None,
            1 => errors.pop(),
            n => Some(format!("파일 {n}개 열기 실패 — {}", errors[0])),
        };
        (opened, toast)
    }

    fn append_tab(
        &mut self,
        file_path: Option<PathBuf>,
        remote_key: Option<String>,
        content: TabContent,
        last_modified: Option<SystemTime>,
    ) -> usize {
        if let Some(ref p) = file_path {
            if !cfg!(test) {
                self.config.record_recent_file(p);
            }
        }
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(TabState {
            id,
            file_path,
            remote_key,
            content,
            last_modified,
            scroll_y: 0.0,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            opener_tab_id: None,
        });
        self.tabs.len() - 1
    }

    fn open_in_tab(
        &mut self,
        canonical: PathBuf,
        doc: RenderedDoc,
        last_modified: Option<SystemTime>,
        new_tab: bool,
        push_history: bool,
        current_scroll_y: f64,
    ) -> usize {
        if let Some(cur) = self.active_tab_mut() {
            cur.scroll_y = current_scroll_y;
        }

        let active_is_non_md = self
            .active_tab()
            .is_some_and(|t| !matches!(t.content, TabContent::Markdown(_)));

        if new_tab || self.active_tab.is_none() || active_is_non_md {
            let idx = self.append_tab(
                Some(canonical),
                None,
                TabContent::Markdown(doc),
                last_modified,
            );
            self.active_tab = Some(idx);
            idx
        } else {
            if !cfg!(test) {
                self.config.record_recent_file(&canonical);
            }
            let idx = self.active_tab.unwrap();
            let tab = &mut self.tabs[idx];
            if push_history {
                if let Some(old_path) = tab.file_path.clone() {
                    if normalize_abs_key(&old_path) != normalize_abs_key(&canonical) {
                        tab.back_stack.push(HistoryEntry {
                            path: old_path,
                            scroll_y: current_scroll_y,
                            fragment: None,
                        });
                        tab.forward_stack.clear();
                    }
                }
            }
            tab.file_path = Some(canonical);
            tab.remote_key = None;
            tab.content = TabContent::Markdown(doc);
            tab.last_modified = last_modified;
            tab.scroll_y = 0.0;
            idx
        }
    }

    fn open_code_in_new_tab(
        &mut self,
        canonical: PathBuf,
        doc: RenderedDoc,
        last_modified: Option<SystemTime>,
        current_scroll_y: f64,
        source_tab_id: Option<u64>,
    ) -> usize {
        if let Some(cur) = self.active_tab_mut() {
            if source_tab_id.is_none() || source_tab_id == Some(cur.id) {
                cur.scroll_y = current_scroll_y;
            }
        }
        let idx = self.append_tab(Some(canonical), None, TabContent::Code(doc), last_modified);
        self.active_tab = Some(idx);
        idx
    }

    fn open_image_in_new_tab(
        &mut self,
        file_path: Option<PathBuf>,
        remote_key: Option<String>,
        img: ImageDoc,
        last_modified: Option<SystemTime>,
        current_scroll_y: f64,
        source_tab_id: Option<u64>,
        opener_tab_id: Option<u64>,
    ) -> usize {
        if let Some(cur) = self.active_tab_mut() {
            if source_tab_id.is_none() || source_tab_id == Some(cur.id) {
                cur.scroll_y = current_scroll_y;
            }
        }
        let idx = self.append_tab(file_path, remote_key, TabContent::Image(img), last_modified);
        self.tabs[idx].opener_tab_id = opener_tab_id;
        self.active_tab = Some(idx);
        idx
    }

    fn find_tab_by_path(&self, canonical: &Path) -> Option<usize> {
        self.find_tab_by_local_target(canonical, None)
    }

    fn find_tab_by_local_target(&self, canonical: &Path, fragment: Option<&str>) -> Option<usize> {
        let key = normalize_abs_key(canonical);
        self.tabs.iter().position(|t| {
            t.image_fragment() == fragment
                && t.file_path
                    .as_ref()
                    .is_some_and(|p| normalize_abs_key(p) == key)
        })
    }

    fn find_tab_by_remote_key(&self, key: &str) -> Option<usize> {
        self.tabs
            .iter()
            .position(|t| t.remote_key.as_deref() == Some(key))
    }

    fn find_tab_by_id(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn reorder_tab(&mut self, tab_id: u64, to_index: usize) -> bool {
        let Some(from_idx) = self.find_tab_by_id(tab_id) else {
            return false;
        };
        if self.tabs.len() <= 1 {
            return false;
        }
        let target = to_index.min(self.tabs.len() - 1);
        if from_idx == target {
            return false;
        }
        let active_id = self.active_tab.and_then(|i| self.tabs.get(i)).map(|t| t.id);
        let moved = self.tabs.remove(from_idx);
        self.tabs.insert(target, moved);
        self.active_tab = active_id.and_then(|id| self.find_tab_by_id(id));
        true
    }

    fn restore_closed_tab(&mut self, closed: ClosedTab, offline: bool) {
        // Other tabs may have closed while the network lookup was pending.
        if self.closed_tabs.len() == 16 {
            self.closed_tabs.remove(0);
        }
        if offline {
            self.closed_tabs.insert(0, closed);
        } else {
            self.closed_tabs.push(closed);
        }
    }

    /// Close tab at `close_idx`. Returns `(active_changed, new_active_idx)`.
    fn close_tab_at(&mut self, close_idx: usize, detached: bool) -> (bool, Option<usize>) {
        if close_idx >= self.tabs.len() {
            return (false, self.active_tab);
        }
        let removed = self.tabs.remove(close_idx);
        let removed_id = removed.id;
        for tab in &mut self.tabs {
            if tab.opener_tab_id == Some(removed_id) {
                tab.opener_tab_id = None;
            }
        }
        if !detached && let Some(closed) = removed.into_closed() {
            self.restore_closed_tab(closed, false);
        }
        if self.tabs.is_empty() {
            self.active_tab = None;
            return (true, None);
        }
        let prev_active = self.active_tab.unwrap_or(0);
        if close_idx == prev_active {
            let next = close_idx.saturating_sub(1).min(self.tabs.len() - 1);
            self.active_tab = Some(next);
            (true, Some(next))
        } else if close_idx < prev_active {
            let next = prev_active - 1;
            self.active_tab = Some(next);
            (false, Some(next))
        } else {
            (false, Some(prev_active))
        }
    }

    fn close_other_tabs(&mut self, keep_id: u64) -> bool {
        let Some(keep_idx) = self.find_tab_by_id(keep_id) else {
            return false;
        };
        if self.tabs.len() <= 1 {
            return false;
        }
        let mut kept = None;
        for (i, tab) in self.tabs.drain(..).enumerate() {
            if i == keep_idx {
                kept = Some(tab);
            } else if let Some(closed) = tab.into_closed() {
                self.closed_tabs.push(closed);
            }
        }
        if self.closed_tabs.len() > 16 {
            let excess = self.closed_tabs.len() - 16;
            self.closed_tabs.drain(0..excess);
        }
        if let Some(mut tab) = kept {
            tab.opener_tab_id = None;
            self.tabs.push(tab);
            self.active_tab = Some(0);
            true
        } else {
            self.active_tab = None;
            true
        }
    }
}

fn raw_fragment(url: &str) -> Option<&str> {
    url.split_once('#')
        .map(|(_, frag)| frag)
        .filter(|frag| !frag.is_empty())
}

fn build_local_image_doc(
    canonical: &Path,
    fragment: Option<&str>,
    cache_bust: Option<u64>,
) -> Result<ImageDoc, String> {
    // A metadata probe alone succeeds on some locked or unreadable files.
    let meta = std::fs::File::open(canonical)
        .and_then(|file| file.metadata())
        .map_err(|e| format!("이미지를 읽을 수 없습니다: {} ({})", canonical.display(), e))?;
    if !meta.is_file() || meta.len() > MAX_ASSET_BYTES {
        return Err(format!(
            "이미지를 열 수 없습니다 (최대 64 MB): {}",
            canonical.display()
        ));
    }
    let byte_size = meta.len() as usize;
    let title = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("image")
        .to_owned();
    let ext_label = canonical
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_else(|| "IMG".to_owned());
    let mut src_url = path_to_abs_protocol_url(canonical)
        .ok_or_else(|| format!("이미지 경로를 변환할 수 없습니다: {}", canonical.display()))?;
    if let Some(t) = cache_bust {
        src_url.push_str(&format!("?t={t}"));
    }
    if ext_label == "SVG"
        && let Some(frag) = fragment.filter(|frag| !frag.is_empty())
    {
        src_url.push('#');
        src_url.push_str(frag);
    }
    let clean_display = strip_verbatim_prefix(canonical).display().to_string();
    Ok(ImageDoc {
        title,
        path_display: clean_display,
        src_url,
        meta: format!("{ext_label} · {}", format_bytes(byte_size)),
        allowed_abs_path: Some(normalize_abs_key(canonical)),
        doc_unc_share: unc_share_prefix(&strip_verbatim_prefix(canonical).to_string_lossy().to_ascii_lowercase()).map(str::to_owned),
        is_local: true,
        gallery: Arc::default(),
        gallery_index: 0,
    })
}

fn build_remote_image_doc(url: &str) -> ImageDoc {
    if url.as_bytes().get(..5).is_some_and(|b| b.eq_ignore_ascii_case(b"data:")) {
        return ImageDoc {
            title: "임베드 이미지".to_owned(),
            path_display: "임베드 이미지 (data URI)".to_owned(),
            src_url: url.to_owned(),
            meta: "임베드 이미지".to_owned(),
            allowed_abs_path: None,
            doc_unc_share: None,
            is_local: false,
            gallery: Arc::default(),
            gallery_index: 0,
        };
    }
    let path_only = url.split(['?', '#']).next().unwrap_or(url);
    let raw_name = path_only.rsplit('/').next().unwrap_or("image");
    let title = percent_decode_str(raw_name)
        .decode_utf8()
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| raw_name.to_owned());
    let title = if title.is_empty() {
        "image".to_owned()
    } else {
        title
    };
    ImageDoc {
        title,
        path_display: url.to_owned(),
        src_url: url.to_owned(),
        meta: "원격 이미지".to_owned(),
        allowed_abs_path: None,
        doc_unc_share: None,
        is_local: false,
        gallery: Arc::default(),
        gallery_index: 0,
    }
}

const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "avif",
];
const MARKDOWN_EXTENSIONS: &[&str] = &["md", "markdown", "mdown", "mkd"];

fn is_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| IMAGE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn is_markdown_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| MARKDOWN_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn open_file_extensions() -> Vec<&'static str> {
    [
        MARKDOWN_EXTENSIONS,
        markdown::TEXT_CODE_EXTENSIONS,
        IMAGE_EXTENSIONS,
    ]
    .concat()
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

fn extract_scroll_y(payload: &Option<serde_json::Value>) -> f64 {
    payload
        .as_ref()
        .and_then(|v| v.get("scroll_y"))
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.0)
}

struct FileWatchHandle {
    _watcher: RecommendedWatcher,
}

fn main() {
    let (files, fragment, new_window) = match parse_cli_args(std::env::args_os().skip(1)) {
        CliArgs::Uninstall { quiet } => {
            uninstall::run(quiet);
            return;
        }
        CliArgs::Open {
            files,
            fragment,
            new_window,
        } => (files, fragment, new_window),
    };

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let mut single_instance_guard = if new_window {
        None
    } else {
        let si_proxy = proxy.clone();
        match single_instance::acquire_or_forward(&files, fragment.as_deref(), move |paths, frag| {
            si_proxy
                .send_event(UserEvent::ExternalOpenRequest {
                    paths,
                    fragment: frag,
                })
                .is_ok()
        }) {
            single_instance::SingleInstance::Forwarded => return,
            single_instance::SingleInstance::Primary(guard) => Some(guard),
            single_instance::SingleInstance::Standalone => None,
        }
    };

    let mut initial = AppState::new();
    let saved_bounds = initial
        .config
        .validated_window_bounds(event_loop.available_monitors());
    let start_maximized = saved_bounds.as_ref().is_some_and(|b| b.maximized);
    let mut last_normal_bounds = saved_bounds.clone();
    let system_dark = system_prefers_dark_mode();
    let initial_bg_rgba = initial_webview_background_rgba(system_dark);
    let mut win_builder = WindowBuilder::new()
        .with_title("mdview")
        .with_decorations(false)
        .with_visible(false)
        .with_min_inner_size(win_snap::MIN_INNER_SIZE);
    if let Some(ref b) = saved_bounds {
        win_builder = win_builder
            .with_inner_size(PhysicalSize::new(b.width, b.height))
            .with_position(PhysicalPosition::new(b.x, b.y));
    } else {
        win_builder = win_builder.with_inner_size(LogicalSize::new(1040.0, 760.0));
    }
    let window = win_builder
        .build(&event_loop)
        .expect("Failed to create window");

    // Apply all Win32/DWM frameless styles while the window is still hidden so DWM never
    // churns styles on a visible HWND during WebView2 cold initialization.
    apply_windows_frameless_chrome(&window, system_dark);
    win_snap::ensure_win11_snap_styles(&window);

    // Keep WebView2 user data folder in %LOCALAPPDATA% (per-arch) so running from NAS/read-only dirs always works.
    let udf_dir = config::local_app_data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("mdview")
        .join(format!("webview2-{}", std::env::consts::ARCH));
    let _ = std::fs::create_dir_all(&udf_dir);
    let mut web_context = WebContext::new(Some(udf_dir));

    let (_, errors) = initial.open_batch(files, 0.0, None, fragment.as_deref());
    initial.initial_toast = errors;
    if let Some(tab) = initial.active_tab() {
        window.set_title(&format!("{} — mdview", tab.title()));
        if matches!(tab.content, TabContent::Markdown(_)) {
            initial.initial_fragment = fragment;
        }
    }
    let state = Arc::new(Mutex::new(initial));
    let mut watcher_slot = watch_active_tab(&state, &proxy);

    let proto_state = Arc::clone(&state);
    let ipc_proxy = proxy.clone();
    let dnd_proxy = proxy.clone();

    #[cfg(windows)]
    use wry::WebViewBuilderExtWindows;

    let mut builder = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_custom_protocol("mdlocal".into(), move |_webview_id, request| {
            // Wry translates http://mdlocal.localhost back to mdlocal://localhost.
            let uri = request.uri();
            if uri.scheme_str() != Some("mdlocal")
                || uri.authority().map(|a| a.as_str()) != Some("localhost")
            {
                return protocol_error(StatusCode::FORBIDDEN);
            }
            handle_custom_protocol(&proto_state, uri.path(), start_maximized)
        })
        .with_navigation_handler(|url| handle_navigation(&url))
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_ipc_handler(move |req| {
            if !is_app_origin(req.uri()) {
                return;
            }
            if let Ok(msg) = serde_json::from_str::<IpcMessage>(req.body()) {
                let scroll_y = extract_scroll_y(&msg.payload);
                let source_tab_id = msg
                    .payload
                    .as_ref()
                    .and_then(|v| v.get("source_tab_id"))
                    .and_then(|v| v.as_u64());
                match msg.cmd.as_str() {
                    "page_ready" => {
                        let _ = ipc_proxy.send_event(UserEvent::PageReady);
                    }
                    "open" => {
                        let _ = ipc_proxy.send_event(UserEvent::PickFileDialog {
                            current_scroll_y: scroll_y,
                        });
                    }
                    "open_link" => {
                        if let Some(ref p) = msg.payload {
                            if let Some(url) = p.get("url").and_then(|v| v.as_str()) {
                                let new_tab =
                                    p.get("new_tab").and_then(|v| v.as_bool()).unwrap_or(false);
                                let _ = ipc_proxy.send_event(UserEvent::OpenLink {
                                    url: url.to_owned(),
                                    new_tab,
                                    current_scroll_y: scroll_y,
                                    source_tab_id,
                                });
                            }
                        }
                    }
                    "open_image" => {
                        if let Some(request) = msg.payload.and_then(ImageRequest::from_ipc) {
                            let from_document = !request.replace_tab;
                            let _ = ipc_proxy.send_event(UserEvent::OpenImage {
                                recent_generation: None,
                                request,
                                current_scroll_y: scroll_y,
                                trusted: false,
                                from_document,
                                source_tab_id,
                            });
                        }
                    }
                    "open_new_window" => {
                        if let Some(ref p) = msg.payload {
                            let url = p
                                .get("url")
                                .and_then(|v| v.as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_owned());
                            let tab_id = p.get("tab_id").and_then(|v| v.as_u64());
                            let detach = p
                                .get("detach")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            let _ = ipc_proxy.send_event(UserEvent::OpenNewWindow {
                                url,
                                tab_id,
                                detach,
                            });
                        }
                    }
                    "reveal_in_explorer" => {
                        let tab_id = msg
                            .payload
                            .as_ref()
                            .and_then(|v| v.get("tab_id"))
                            .and_then(|v| v.as_u64());
                        let _ = ipc_proxy.send_event(UserEvent::RevealInExplorer { tab_id });
                    }
                    "close_other_tabs" => {
                        if let Some(tab_id) = msg
                            .payload
                            .as_ref()
                            .and_then(|v| v.get("tab_id"))
                            .and_then(|v| v.as_u64())
                        {
                            let _ = ipc_proxy.send_event(UserEvent::CloseOtherTabs {
                                tab_id,
                                current_scroll_y: scroll_y,
                            });
                        }
                    }
                    "reopen_closed_tab" => {
                        let _ = ipc_proxy.send_event(UserEvent::ReopenClosedTab {
                            current_scroll_y: scroll_y,
                        });
                    }
                    "open_recent_file" => {
                        if let Some(path) = msg
                            .payload
                            .as_ref()
                            .and_then(|v| v.get("path"))
                            .and_then(|v| v.as_str())
                        {
                            let _ = ipc_proxy.send_event(UserEvent::OpenRecentFile {
                                path: path.to_owned(),
                                source_tab_id,
                            });
                        }
                    }
                    "open_external" => {
                        if let Some(url) = msg
                            .payload
                            .as_ref()
                            .and_then(|v| v.get("url"))
                            .and_then(|v| v.as_str())
                        {
                            let _ = ipc_proxy.send_event(UserEvent::OpenExternal {
                                url: url.to_owned(),
                            });
                        }
                    }
                    "edit_current" => {
                        if let Some(ref p) = msg.payload {
                            if let Some(mode) = p.get("mode").and_then(|v| v.as_str()) {
                                let editor_path = p
                                    .get("editor_path")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_owned());
                                let _ = ipc_proxy.send_event(UserEvent::EditCurrent {
                                    mode: mode.to_owned(),
                                    editor_path,
                                });
                            }
                        }
                    }
                    "clear_custom_editor" => {
                        let _ = ipc_proxy.send_event(UserEvent::ClearCustomEditor);
                    }
                    "reload" => {
                        let _ = ipc_proxy.send_event(UserEvent::ReloadFile {
                            tab_id: None,
                            path: None,
                            preserve_scroll: true,
                            manual: true,
                            retry_count: 0,
                        });
                    }
                    "back" => {
                        let _ = ipc_proxy.send_event(UserEvent::GoBack {
                            current_scroll_y: scroll_y,
                            source_tab_id,
                        });
                    }
                    "forward" => {
                        let _ = ipc_proxy.send_event(UserEvent::GoForward {
                            current_scroll_y: scroll_y,
                            source_tab_id,
                        });
                    }
                    "switch_tab" => {
                        if let Some(tab_id) = msg
                            .payload
                            .as_ref()
                            .and_then(|v| v.get("tab_id"))
                            .and_then(|v| v.as_u64())
                        {
                            let _ = ipc_proxy.send_event(UserEvent::SwitchTab {
                                tab_id,
                                current_scroll_y: scroll_y,
                                source_tab_id,
                            });
                        }
                    }
                    "cycle_tab" => {
                        let delta = msg
                            .payload
                            .as_ref()
                            .and_then(|v| v.get("delta"))
                            .and_then(|v| v.as_i64())
                            .unwrap_or(1) as isize;
                        let _ = ipc_proxy.send_event(UserEvent::CycleTab {
                            delta,
                            current_scroll_y: scroll_y,
                            source_tab_id,
                        });
                    }
                    "select_tab_index" => {
                        if let Some(index) = msg
                            .payload
                            .as_ref()
                            .and_then(|v| v.get("index"))
                            .and_then(|v| v.as_u64())
                        {
                            let _ = ipc_proxy.send_event(UserEvent::SelectTabIndex {
                                index: index as usize,
                                current_scroll_y: scroll_y,
                                source_tab_id,
                            });
                        }
                    }
                    "reorder_tab" => {
                        if let (Some(tab_id), Some(to_index)) = (
                            msg.payload
                                .as_ref()
                                .and_then(|v| v.get("tab_id"))
                                .and_then(|v| v.as_u64()),
                            msg.payload
                                .as_ref()
                                .and_then(|v| v.get("to_index"))
                                .and_then(|v| v.as_u64()),
                        ) {
                            let _ = ipc_proxy.send_event(UserEvent::ReorderTab {
                                tab_id,
                                to_index: to_index as usize,
                            });
                        }
                    }
                    "close_tab" => {
                        let tab_id = msg
                            .payload
                            .as_ref()
                            .and_then(|v| v.get("tab_id"))
                            .and_then(|v| v.as_u64());
                        let _ = ipc_proxy.send_event(UserEvent::CloseTab {
                            tab_id,
                            current_scroll_y: scroll_y,
                            detached: false,
                        });
                    }
                    "win_drag" => {
                        let _ = ipc_proxy.send_event(UserEvent::WindowDrag);
                    }
                    "win_resize" => {
                        if let Some(dir) =
                            msg.payload.and_then(|v| v.as_str().map(|s| s.to_owned()))
                        {
                            let _ = ipc_proxy.send_event(UserEvent::WindowResize(dir));
                        }
                    }
                    "win_min" => {
                        let _ = ipc_proxy.send_event(UserEvent::WindowMinimize);
                    }
                    "win_max" => {
                        let _ = ipc_proxy.send_event(UserEvent::WindowToggleMaximize);
                    }
                    "win_close" => {
                        let _ = ipc_proxy.send_event(UserEvent::WindowClose);
                    }
                    _ => {}
                }
            }
        })
        .with_drag_drop_handler(move |ev| {
            match ev {
                DragDropEvent::Enter { .. } => {
                    let _ = dnd_proxy.send_event(UserEvent::DragHover(true));
                }
                DragDropEvent::Leave => {
                    let _ = dnd_proxy.send_event(UserEvent::DragHover(false));
                }
                DragDropEvent::Drop { paths, .. } => {
                    let _ = dnd_proxy.send_event(UserEvent::DragHover(false));
                    let _ = dnd_proxy.send_event(UserEvent::DropFiles(paths));
                }
                _ => {}
            }
            true
        })
        .with_background_color(initial_bg_rgba)
        .with_url(DOCUMENT_URL);

    #[cfg(windows)]
    {
        // Trim unnecessary WebView2 background services and heavy GPU process for local static Markdown
        builder = builder.with_additional_browser_args(
            "--disable-gpu --disable-gpu-compositing --disable-background-networking --disable-extensions --disable-sync --disable-translate --disable-component-update --disable-features=Translate,OptimizationHints,MediaRouter,CalculateNativeWinOcclusion",
        );
    }

    let webview = match builder.build(&window) {
        Ok(webview) => webview,
        Err(err) => {
            drop(single_instance_guard.take());
            show_webview_error(&format!(
                "WebView2를 시작할 수 없습니다. Microsoft Edge WebView2 Runtime을 확인하세요.\n\n{err}"
            ));
            return;
        }
    };

    #[cfg(windows)]
    let webview_browser_pid: Option<u32> = {
        use wry::WebViewExtWindows;
        unsafe {
            webview.controller().CoreWebView2().ok().and_then(|core| {
                let mut pid: u32 = 0;
                core.BrowserProcessId(&mut pid).ok().map(|_| pid)
            })
        }
    };
    #[cfg(not(windows))]
    let webview_browser_pid: Option<u32> = None;

    let mut webview_opt = Some(webview);

    // Lightweight background sampler reporting true total RAM (host + WebView2 children via exact BrowserProcessId)
    let mem_proxy = proxy.clone();
    let minimized = Arc::new(AtomicBool::new(window.is_minimized()));
    let sampler_minimized = Arc::clone(&minimized);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1200));
        loop {
            if !sampler_minimized.load(Ordering::Relaxed) {
                let report = measure_app_memory(webview_browser_pid);
                if mem_proxy
                    .send_event(UserEvent::UpdateMemStat(report))
                    .is_err()
                {
                    break;
                }
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });

    let mut page_ready = false;
    let mut window_revealed = false;
    let mut pending_render: Option<PendingRender> = None;
    let mut dialog_open = false;
    let mut nav_generation: u64 = 0;

    // Guarantee the hidden startup window always appears even if WebView2 cold init stalls.
    let reveal_proxy = proxy.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(STARTUP_REVEAL_FALLBACK_MS));
        let _ = reveal_proxy.send_event(UserEvent::RevealWindowFallback);
    });

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                // Stop accepting forwarded opens IMMEDIATELY before config save or WebView2 COM teardown.
                drop(single_instance_guard.take());
                if window_revealed {
                    if let Some(bounds) =
                        win_snap::finalize_exit_bounds(&window, last_normal_bounds.as_ref())
                    {
                        state.lock().unwrap().config.set_window_bounds(bounds);
                    }
                }
                webview_opt = None;
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent {
                event: WindowEvent::Moved(_),
                ..
            } => {
                if window_revealed && !window.is_minimized() {
                    if let Some(bounds) = win_snap::capture_normal_bounds(&window) {
                        last_normal_bounds = Some(bounds);
                    }
                }
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(size),
                ..
            } => {
                if !window_revealed {
                    return;
                }
                let hidden = size.width == 0 || size.height == 0 || window.is_minimized();
                minimized.store(hidden, Ordering::Relaxed);
                if hidden {
                    return;
                }
                if let Some(bounds) = win_snap::capture_normal_bounds(&window) {
                    last_normal_bounds = Some(bounds);
                }
                if let Some(ref webview) = webview_opt {
                    let maxed = window.is_maximized();
                    let _ = webview.evaluate_script(&format!(
                        "window.__mdviewSetMaximized && window.__mdviewSetMaximized({maxed});"
                    ));
                }
            }
            Event::UserEvent(UserEvent::WindowClose) => {
                drop(single_instance_guard.take());
                if window_revealed {
                    if let Some(bounds) =
                        win_snap::finalize_exit_bounds(&window, last_normal_bounds.as_ref())
                    {
                        state.lock().unwrap().config.set_window_bounds(bounds);
                    }
                }
                webview_opt = None;
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(user_event) => {
                let Some(ref webview) = webview_opt else {
                    return;
                };
                if user_event.stale_recent_open(nav_generation, &state) {
                    return;
                }
                match user_event {
                UserEvent::PageReady => {
                    page_ready = true;
                    if let Some(pending) = pending_render.take() {
                        let payload = {
                            let st = state.lock().unwrap();
                            let scroll = st.active_tab().map(|t| t.scroll_y);
                            st.build_view_payload(scroll, pending.fragment, pending.toast)
                        };
                        window.set_title(&format!("{} — mdview", payload.title));
                        render_view(webview, &payload);
                    }
                    reveal_startup_window(
                        &window,
                        &mut window_revealed,
                        start_maximized,
                        &mut last_normal_bounds,
                        &minimized,
                        Some(webview),
                    );
                    let maxed = window.is_maximized();
                    let _ = webview.evaluate_script(&format!(
                        "window.__mdviewSetMaximized && window.__mdviewSetMaximized({maxed});"
                    ));
                }
                UserEvent::RevealWindowFallback => {
                    reveal_startup_window(
                        &window,
                        &mut window_revealed,
                        start_maximized,
                        &mut last_normal_bounds,
                        &minimized,
                        Some(webview),
                    );
                }
                UserEvent::ShowToast(msg) => {
                    show_toast(webview, &msg);
                }
                UserEvent::ExternalOpenRequest { paths, fragment } => {
                    reveal_startup_window(
                        &window,
                        &mut window_revealed,
                        start_maximized,
                        &mut last_normal_bounds,
                        &minimized,
                        Some(webview),
                    );
                    win_snap::restore_and_focus_window(&window);
                    if paths.is_empty() {
                        return;
                    }
                    let ext_proxy = proxy.clone();
                    let ext_paths = paths.clone();
                    let ext_frag = fragment.clone();
                    let source_tab_id = state.lock().unwrap().active_tab().map(|t| t.id);
                    let dispatch = move |current_scroll_y: f64,
                                         p_list: Vec<PathBuf>,
                                         frag: Option<String>,
                                         prx: &EventLoopProxy<UserEvent>| {
                        if p_list.len() == 1 {
                            let p = p_list.into_iter().next().unwrap();
                            let _ = prx.send_event(UserEvent::OpenFile {
                                recent_generation: None,
                                path: p,
                                new_tab: true,
                                push_history: true,
                                current_scroll_y,
                                fragment: frag,
                                source_tab_id,
                            });
                        } else {
                            let _ = prx.send_event(UserEvent::OpenBatch {
                                paths: p_list,
                                current_scroll_y,
                                fragment: frag,
                                from_drop: false,
                                source_tab_id,
                            });
                        }
                    };
                    if !page_ready
                        || webview
                            .evaluate_script_with_callback(
                                "window.__mdviewGetScrollY ? window.__mdviewGetScrollY() : window.scrollY",
                                move |value| {
                                    let current_scroll_y = value
                                        .parse::<f64>()
                                        .ok()
                                        .filter(|v| v.is_finite() && *v >= 0.0)
                                        .unwrap_or(0.0);
                                    dispatch(
                                        current_scroll_y,
                                        ext_paths.clone(),
                                        ext_frag.clone(),
                                        &ext_proxy,
                                    );
                                },
                            )
                            .is_err()
                    {
                        dispatch(0.0, paths, fragment, &proxy);
                    }
                }
                UserEvent::DropFiles(paths) => {
                    // The native drop event has no scroll offset. Capture it before changing tabs.
                    let drop_proxy = proxy.clone();
                    let dropped = paths.clone();
                    let source_tab_id = state.lock().unwrap().active_tab().map(|t| t.id);
                    if !page_ready
                        || webview
                            .evaluate_script_with_callback(
                                "window.__mdviewGetScrollY ? window.__mdviewGetScrollY() : window.scrollY",
                                move |value| {
                                    let current_scroll_y = value
                                        .parse::<f64>()
                                        .ok()
                                        .filter(|v| v.is_finite() && *v >= 0.0)
                                        .unwrap_or(0.0);
                                    let _ = drop_proxy.send_event(UserEvent::OpenBatch {
                                        paths: dropped.clone(),
                                        current_scroll_y,
                                        fragment: None,
                                        from_drop: true,
                                        source_tab_id,
                                    });
                                },
                            )
                            .is_err()
                    {
                        let _ = proxy.send_event(UserEvent::OpenBatch {
                            paths,
                            current_scroll_y: 0.0,
                            fragment: None,
                            from_drop: true,
                            source_tab_id,
                        });
                    }
                }
                UserEvent::OpenBatch {
                    mut paths,
                    current_scroll_y,
                    fragment,
                    from_drop,
                    source_tab_id,
                } => {
                    nav_generation = nav_generation.wrapping_add(1);
                    if paths.len() == 1 && !from_drop {
                        let _ = proxy.send_event(UserEvent::OpenFile {
                            recent_generation: None,
                            path: paths.pop().unwrap(),
                            new_tab: false,
                            push_history: true,
                            current_scroll_y,
                            fragment,
                            source_tab_id,
                        });
                        return;
                    }
                    let (opened, toast) =
                        state
                            .lock()
                            .unwrap()
                            .open_batch(paths, current_scroll_y, source_tab_id, fragment.as_deref());
                    if !opened {
                        if let Some(error) = toast {
                            show_toast(webview, &error);
                        }
                        return;
                    }
                    let payload = {
                        let st = state.lock().unwrap();
                        let scroll = st.active_tab().map(|t| t.scroll_y).unwrap_or(0.0);
                        st.build_view_payload(Some(scroll), fragment, toast)
                    };
                    window.set_title(&format!("{} — mdview", payload.title));
                    watcher_slot = watch_active_tab(&state, &proxy);
                    deliver_view(webview, &payload, page_ready, &mut pending_render);
                }
                UserEvent::DragHover(on) => {
                    let script = format!("window.__mdviewSetDrag && window.__mdviewSetDrag({});", on);
                    let _ = webview.evaluate_script(&script);
                }
                UserEvent::UpdateMemStat(report) => {
                    if let Ok(json) = serde_json::to_string(&report) {
                        let _ = webview.evaluate_script(&format!(
                            "window.__mdviewSetMem && window.__mdviewSetMem({json});"
                        ));
                    }
                }
                UserEvent::WindowDrag => {
                    let _ = window.drag_window();
                }
                UserEvent::WindowResize(dir) => {
                    start_native_resize(&window, &dir);
                }
                UserEvent::WindowMinimize => {
                    minimized.store(true, Ordering::Relaxed);
                    window.set_minimized(true);
                }
                UserEvent::WindowToggleMaximize => {
                    let next = !window.is_maximized();
                    window.set_maximized(next);
                    let _ = webview.evaluate_script(&format!(
                        "window.__mdviewSetMaximized && window.__mdviewSetMaximized({next});"
                    ));
                }
                UserEvent::WindowClose => {}
                UserEvent::PickFileDialog { current_scroll_y } => {
                    if dialog_open {
                        return;
                    }
                    dialog_open = true;
                    let start_dir = state
                        .lock()
                        .unwrap()
                        .current_file()
                        .and_then(|p| p.parent())
                        .map(|p| p.to_path_buf());
                    let mut dialog = rfd::FileDialog::new()
                        .set_parent(&window)
                        .add_filter("Markdown, Code & Images", &open_file_extensions())
                        .add_filter("All Files", &["*"]);
                    if let Some(dir) = start_dir {
                        dialog = dialog.set_directory(dir);
                    }
                    let picked_opt = dialog.pick_file();
                    dialog_open = false;
                    if let Some(picked) = picked_opt {
                        nav_generation = nav_generation.wrapping_add(1);
                        if is_image_ext(&picked) {
                            if let Some(url) = path_to_abs_protocol_url(&picked) {
                                let _ = proxy.send_event(UserEvent::OpenImage {
                                    recent_generation: None,
                                    request: ImageRequest::single(url),
                                    current_scroll_y,
                                    trusted: true,
                                    from_document: false,
                                    source_tab_id: None,
                                });
                            }
                        } else if is_text_code_ext(&picked) {
                            let _ = proxy.send_event(UserEvent::OpenCode {
                                recent_generation: None,
                                path: picked,
                                current_scroll_y,
                                source_tab_id: None,
                            });
                        } else {
                            let _ = proxy.send_event(UserEvent::OpenFile {
                                recent_generation: None,
                                path: picked,
                                new_tab: false,
                                push_history: true,
                                current_scroll_y,
                                fragment: None,
                                source_tab_id: None,
                            });
                        }
                    }
                }
                UserEvent::OpenLink {
                    url,
                    new_tab,
                    current_scroll_y,
                    source_tab_id,
                } => {
                    nav_generation = nav_generation.wrapping_add(1);
                    let origin_tab_id = source_tab_id
                        .or_else(|| state.lock().unwrap().active_tab().map(|t| t.id));
                    if !new_tab
                        && origin_tab_id.is_some()
                        && state.lock().unwrap().active_tab().map(|t| t.id) != origin_tab_id
                    {
                        return;
                    }
                    if let Some((path, fragment)) = parse_mdlocal_target(&url) {
                        // Guard cross-share UNC targets BEFORE any filesystem syscall (prevents SMB/NTLM leaks).
                        if !check_cross_share_unc_allowed(&window, &state, &path) {
                            return;
                        }
                        if path.is_dir() {
                            open_external_file(&window, &proxy, webview, &path);
                        } else if is_markdown_ext(&path) {
                            let _ = proxy.send_event(UserEvent::OpenFile {
                                recent_generation: None,
                                path,
                                new_tab,
                                push_history: true,
                                current_scroll_y,
                                fragment,
                                source_tab_id: origin_tab_id,
                            });
                        } else if is_image_ext(&path) {
                            let _ = proxy.send_event(UserEvent::OpenImage {
                                recent_generation: None,
                                request: ImageRequest::single(url),
                                current_scroll_y,
                                trusted: true,
                                from_document: true,
                                source_tab_id: origin_tab_id,
                            });
                        } else if is_text_code_ext(&path) {
                            // Script source is safe to read in the text viewer, never run it.
                            let _ = proxy.send_event(UserEvent::OpenCode {
                                recent_generation: None,
                                path,
                                current_scroll_y,
                                source_tab_id: origin_tab_id,
                            });
                        } else {
                            open_external_file(&window, &proxy, webview, &path);
                        }
                    } else {
                        open_external_url(&proxy, webview, &url);
                    }
                }
                UserEvent::OpenImage {
                    recent_generation: _,
                    request,
                    current_scroll_y,
                    trusted,
                    from_document,
                    source_tab_id,
                } => {
                    nav_generation = nav_generation.wrapping_add(1);
                    let replacing = request.replace_tab;
                    match open_image(
                        &state,
                        request,
                        trusted,
                        from_document,
                        source_tab_id,
                        current_scroll_y,
                        nav_generation,
                    ) {
                        Ok(ImageOpen::Display(payload)) => {
                            window.set_title(&format!("{} — mdview", payload.title));
                            watcher_slot = watch_active_tab(&state, &proxy);
                            deliver_view(webview, &payload, page_ready, &mut pending_render);
                        }
                        Ok(ImageOpen::CacheMiss { tab_id, gallery_id, index, dir }) => {
                            let _ = webview.evaluate_script(&format!(
                                "window.__mdviewRetryGalleryStep?.({tab_id},{gallery_id},{index},{dir});"
                            ));
                        }
                        Ok(ImageOpen::Stale) => {}
                        Err(err) => {
                            if replacing {
                                reset_gallery_nav(webview);
                            }
                            show_toast(webview, &err);
                        }
                    }
                }
                UserEvent::OpenCode {
                    recent_generation: _,
                    path,
                    current_scroll_y,
                    source_tab_id,
                } => {
                    nav_generation = nav_generation.wrapping_add(1);
                    if !path.is_file() {
                        let msg = format!("파일을 찾을 수 없습니다: {}", path.display());
                        show_toast(webview, &msg);
                        return;
                    }
                    let canonical = std::fs::canonicalize(&path).unwrap_or(path);
                    let existing_idx = state.lock().unwrap().find_tab_by_path(&canonical);
                    if let Some(idx) = existing_idx {
                        activate_tab(
                            idx,
                            current_scroll_y,
                            source_tab_id,
                            &state,
                            &window,
                            webview,
                            &proxy,
                            &mut watcher_slot,
                            page_ready,
                            &mut pending_render,
                        );
                        return;
                    }
                    let mtime = file_mtime(&canonical);
                    match render_code_file(&canonical) {
                        Ok(doc) => {
                            let title = doc.title.clone();
                            let payload = {
                                let mut st = state.lock().unwrap();
                                st.open_code_in_new_tab(
                                    canonical.clone(),
                                    doc,
                                    mtime,
                                    current_scroll_y,
                                    source_tab_id,
                                );
                                st.build_view_payload(Some(0.0), None, None)
                            };
                            window.set_title(&format!("{title} — mdview"));
                            watcher_slot = watch_active_tab(&state, &proxy);
                            deliver_view(webview, &payload, page_ready, &mut pending_render);
                        }
                        Err(err) => {
                            show_toast(webview, &err);
                        }
                    }
                }
                UserEvent::EditCurrent { mode, editor_path } => {
                    let current = {
                        let st = state.lock().unwrap();
                        st.current_file().cloned()
                    };
                    let Some(target) = current else {
                        let _ = webview.evaluate_script(
                            "window.__mdviewToast && window.__mdviewToast(\"열려 있는 로컬 파일이 없습니다.\");",
                        );
                        return;
                    };
                    if !target.exists() {
                        let msg = format!("파일을 찾을 수 없습니다: {}", target.display());
                        show_toast(webview, &msg);
                        return;
                    }
                    let clean_target = strip_verbatim_prefix(&target);
                    match mode.as_str() {
                        "notepad" => {
                            if let Err(e) = std::process::Command::new(system_notepad_exe())
                                .arg(&clean_target)
                                .spawn()
                            {
                                let msg = format!("메모장 실행 실패: {e}");
                                show_toast(webview, &msg);
                            }
                        }
                        "default" => open_external_file(&window, &proxy, webview, &target),
                        "saved" => {
                            let saved = state.lock().unwrap().config.custom_editor.clone();
                            match saved {
                                Some(ed) if Path::new(&ed).is_file() => {
                                    if let Err(e) = launch_editor_process(&ed, &clean_target) {
                                        show_toast(webview, &e);
                                    }
                                }
                                Some(_) => {
                                    let _ = webview.evaluate_script(
                                        "window.__mdviewToast && window.__mdviewToast(\"저장된 편집기를 찾을 수 없습니다. 다시 선택하거나 저장된 연결 프로그램을 지우세요.\");",
                                    );
                                }
                                None => {
                                    let _ = webview.evaluate_script(
                                        "window.__mdviewToast && window.__mdviewToast(\"저장된 연결 프로그램이 없습니다.\");",
                                    );
                                }
                            }
                        }
                        "set_and_open" => {
                            let Some(ed) = editor_path else { return; };
                            // The dropdown may only select a detected editor. Other apps require
                            // an explicit selection in the native file picker.
                            let known = state.lock().unwrap().config.editor_info().detected
                                .into_iter().any(|editor| editor.path == ed);
                            if !known || !Path::new(&ed).is_file() {
                                let _ = webview.evaluate_script(
                                    "window.__mdviewToast && window.__mdviewToast(\"선택한 실행 파일을 찾을 수 없습니다.\");",
                                );
                                return;
                            }
                            let (save_res, info) = {
                                let mut st = state.lock().unwrap();
                                let res = st.config.set_custom_editor(ed.clone());
                                (res, st.config.editor_info())
                            };
                            if let Ok(json) = serde_json::to_string(&info) {
                                let _ = webview.evaluate_script(&format!(
                                    "window.__mdviewSetEditorInfo && window.__mdviewSetEditorInfo({json});"
                                ));
                            }
                            if let Err(err) = save_res {
                                show_toast(webview, &err);
                                return;
                            }
                            let name = editor_display_name(&ed);
                            match launch_editor_process(&ed, &clean_target) {
                                Ok(()) => {
                                    let msg = format!("연결 프로그램 저장됨: {name}");
                                    show_toast(webview, &msg);
                                }
                                Err(err) => {
                                    show_toast(webview, &err);
                                }
                            }
                        }
                        "pick" => {
                            if dialog_open {
                                return;
                            }
                            dialog_open = true;
                            let mut dlg = rfd::FileDialog::new()
                                .set_parent(&window)
                                .set_title("편집 프로그램 선택 (.exe)")
                                .add_filter("실행 파일", &["exe", "cmd", "bat"]);
                            if let Some(pf) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
                                if pf.is_dir() {
                                    dlg = dlg.set_directory(pf);
                                }
                            }
                            let picked_opt = dlg.pick_file();
                            dialog_open = false;
                            if let Some(picked) = picked_opt {
                                let ed = picked.display().to_string();
                                let (save_res, info) = {
                                    let mut st = state.lock().unwrap();
                                    let res = st.config.set_custom_editor(ed.clone());
                                    (res, st.config.editor_info())
                                };
                                if let Ok(json) = serde_json::to_string(&info) {
                                    let _ = webview.evaluate_script(&format!(
                                        "window.__mdviewSetEditorInfo && window.__mdviewSetEditorInfo({json});"
                                    ));
                                }
                                if let Err(err) = save_res {
                                    show_toast(webview, &err);
                                    return;
                                }
                                let name = editor_display_name(&ed);
                                match launch_editor_process(&ed, &clean_target) {
                                    Ok(()) => {
                                        let msg = format!("연결 프로그램 저장됨: {name}");
                                        show_toast(webview, &msg);
                                    }
                                    Err(err) => {
                                        show_toast(webview, &err);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                UserEvent::ClearCustomEditor => {
                    let (res, info) = {
                        let mut st = state.lock().unwrap();
                        let res = st.config.clear_custom_editor();
                        (res, st.config.editor_info())
                    };
                    if let Ok(json) = serde_json::to_string(&info) {
                        let _ = webview.evaluate_script(&format!(
                            "window.__mdviewSetEditorInfo && window.__mdviewSetEditorInfo({json});"
                        ));
                    }
                    let msg = match res {
                        Ok(()) => "저장된 연결 프로그램 지움".to_owned(),
                        Err(e) => e,
                    };
                    show_toast(webview, &msg);
                }
                UserEvent::OpenNewWindow {
                    url,
                    tab_id,
                    detach,
                } => {
                    let resolved: Option<(PathBuf, Option<String>)> = if let Some(id) = tab_id {
                        let st = state.lock().unwrap();
                        if detach && st.tabs.len() <= 1 {
                            return;
                        }
                        st.find_tab_by_id(id).and_then(|idx| {
                            let tab = &st.tabs[idx];
                            Some((tab.file_path.clone()?, tab.image_fragment().map(str::to_owned)))
                        })
                    } else if let Some(ref u) = url {
                        if let Some(target) = parse_mdlocal_target(u) {
                            Some(target)
                        } else {
                            open_external_url(&proxy, webview, u);
                            return;
                        }
                    } else {
                        None
                    };

                    let Some((local_path, fragment)) = resolved else {
                        show_toast(webview, "새 창에서 열 로컬 파일이 없습니다.");
                        return;
                    };
                    if tab_id.is_none() && !check_cross_share_unc_allowed(&window, &state, &local_path) {
                        return;
                    }
                    if !local_path.is_file() {
                        let msg = format!("파일을 찾을 수 없습니다: {}", local_path.display());
                        show_toast(webview, &msg);
                        return;
                    }
                    if let Ok(exe) = std::env::current_exe() {
                        let mut cmd = std::process::Command::new(exe);
                        cmd.arg("--new-window");
                        if let Some(frag) = fragment {
                            cmd.arg("--fragment").arg(frag);
                        }
                        cmd.arg("--").arg(strip_verbatim_prefix(&local_path));
                        match cmd.spawn() {
                            Ok(_) => {
                                if detach && tab_id.is_some() {
                                    let _ = proxy.send_event(UserEvent::CloseTab {
                                        tab_id,
                                        current_scroll_y: 0.0,
                                        detached: true,
                                    });
                                }
                            }
                            Err(e) => {
                                let msg = format!("새 창 실행 실패: {e}");
                                show_toast(webview, &msg);
                            }
                        }
                    }
                }
                UserEvent::OpenExternal { url } => {
                    if let Some((local_path, _)) = parse_mdlocal_target(&url) {
                        if !check_cross_share_unc_allowed(&window, &state, &local_path) {
                            return;
                        }
                        open_external_file(&window, &proxy, webview, &local_path);
                    } else {
                        open_external_url(&proxy, webview, &url);
                    }
                }
                UserEvent::RevealInExplorer { tab_id } => {
                    let target = if let Some(id) = tab_id {
                        let st = state.lock().unwrap();
                        st.find_tab_by_id(id)
                            .and_then(|idx| st.tabs[idx].file_path.clone())
                    } else {
                        state.lock().unwrap().current_file().cloned()
                    };
                    let Some(file_path) = target else {
                        show_toast(webview, "파일 탐색기에 표시할 로컬 파일이 없습니다.");
                        return;
                    };
                    let clean = strip_verbatim_prefix(&file_path);
                    if !clean.exists() {
                        show_toast(webview, &format!("파일을 찾을 수 없습니다: {}", clean.display()));
                        return;
                    }
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        let quoted = clean.display().to_string().replace('"', "");
                        if let Err(e) = std::process::Command::new(system_explorer_exe())
                            .raw_arg(format!("/select,\"{quoted}\""))
                            .spawn()
                        {
                            show_toast(webview, &format!("탐색기 열기 실패: {e}"));
                        }
                    }
                }
                UserEvent::CloseOtherTabs {
                    tab_id,
                    current_scroll_y,
                } => {
                    nav_generation = nav_generation.wrapping_add(1);
                    let payload = {
                        let mut st = state.lock().unwrap();
                        let kept_active = st.active_tab().is_some_and(|tab| tab.id == tab_id);
                        if let Some(cur) = st.active_tab_mut() {
                            cur.scroll_y = current_scroll_y;
                        }
                        if !st.close_other_tabs(tab_id) {
                            return;
                        }
                        let Some(active) = st.active_tab_mut() else {
                            return;
                        };
                        let refreshed = refresh_tab_if_stale(active);
                        let scroll = active.scroll_y;
                        if kept_active && !refreshed && page_ready {
                            let tabs = st.tab_summaries();
                            let nav = st.nav_state_for_active();
                            drop(st);
                            set_tabs(webview, &tabs);
                            set_nav_state(webview, &nav);
                            return;
                        }
                        st.build_view_payload(Some(scroll), None, None)
                    };
                    window.set_title(&format!("{} — mdview", payload.title));
                    watcher_slot = watch_active_tab(&state, &proxy);
                    deliver_view(webview, &payload, page_ready, &mut pending_render);
                }
                UserEvent::ReopenClosedTab { current_scroll_y } => {
                    let (popped, source_tab_id) = {
                        let mut st = state.lock().unwrap();
                        let src_id = st.active_tab().map(|t| t.id);
                        (st.closed_tabs.pop(), src_id)
                    };
                    let Some(closed) = popped else {
                        show_toast(webview, "최근에 닫은 탭이 없습니다.");
                        return;
                    };
                    nav_generation = nav_generation.wrapping_add(1);
                    let req_gen = nav_generation;
                    if config::is_potentially_remote_path(&closed.path.to_string_lossy()) {
                        let bg_proxy = proxy.clone();
                        std::thread::spawn(move || {
                            let (exists, confirmed_missing) = match std::fs::metadata(&closed.path) {
                                Ok(m) => (m.is_file(), !m.is_file()),
                                Err(e) => (false, e.kind() == std::io::ErrorKind::NotFound),
                            };
                            let remote_root_reachable =
                                exists || remote_root_is_reachable(&closed.path);
                            let _ = bg_proxy.send_event(UserEvent::ReopenClosedResolved {
                                closed,
                                current_scroll_y,
                                source_tab_id,
                                exists,
                                confirmed_missing,
                                remote_root_reachable,
                                generation: req_gen,
                            });
                        });
                        return;
                    }
                    let (exists, confirmed_missing) = match std::fs::metadata(&closed.path) {
                        Ok(m) => (m.is_file(), !m.is_file()),
                        Err(e) => (false, e.kind() == std::io::ErrorKind::NotFound),
                    };
                    let _ = proxy.send_event(UserEvent::ReopenClosedResolved {
                        closed,
                        current_scroll_y,
                        source_tab_id,
                        exists,
                        confirmed_missing,
                        remote_root_reachable: true,
                        generation: req_gen,
                    });
                }
                UserEvent::ReopenClosedResolved {
                    closed,
                    current_scroll_y,
                    source_tab_id,
                    exists,
                    confirmed_missing,
                    remote_root_reachable,
                    generation,
                } => {
                    if generation != nav_generation {
                        state.lock().unwrap().restore_closed_tab(closed, !remote_root_reachable);
                        return;
                    }
                    if !exists {
                        let disp = strip_verbatim_prefix(&closed.path).display().to_string();
                        // Only retain closed entry when a remote share is offline; drop persistent
                        // local missing/permission-denied files so older Ctrl+Shift+T entries stay reachable.
                        if !remote_root_reachable {
                            state.lock().unwrap().restore_closed_tab(closed, true);
                            show_toast(
                                webview,
                                &format!("네트워크 드라이브에 연결할 수 없습니다: {disp}"),
                            );
                        } else if !confirmed_missing {
                            show_toast(webview, &format!("파일에 접근할 수 없습니다: {disp}"));
                        } else {
                            show_toast(webview, &format!("파일을 찾을 수 없습니다: {disp}"));
                        }
                        return;
                    }
                    let ClosedTab { path, scroll_y, fragment } = closed;
                    let canonical = std::fs::canonicalize(&path).unwrap_or(path);
                    let existing_idx = state.lock().unwrap()
                        .find_tab_by_local_target(&canonical, fragment.as_deref());
                    if let Some(idx) = existing_idx {
                        activate_tab(
                            idx,
                            current_scroll_y,
                            source_tab_id,
                            &state,
                            &window,
                            webview,
                            &proxy,
                            &mut watcher_slot,
                            page_ready,
                            &mut pending_render,
                        );
                        return;
                    }
                    let restored_scroll = scroll_y.max(0.0);
                    let mtime = file_mtime(&canonical);
                    let loaded = if is_image_ext(&canonical) {
                        build_local_image_doc(&canonical, fragment.as_deref(), None).map(TabContent::Image)
                    } else if is_text_code_ext(&canonical) {
                        render_code_file(&canonical).map(TabContent::Code)
                    } else {
                        render_markdown_file(&canonical).map(TabContent::Markdown)
                    };
                    match loaded {
                        Ok(content) => {
                            nav_generation = nav_generation.wrapping_add(1);
                            let payload = {
                                let mut st = state.lock().unwrap();
                                if let Some(cur) = st.active_tab_mut() {
                                    if source_tab_id.is_none() || Some(cur.id) == source_tab_id {
                                        cur.scroll_y = current_scroll_y;
                                    }
                                }
                                let idx = st.append_tab(Some(canonical), None, content, mtime);
                                st.tabs[idx].scroll_y = restored_scroll;
                                st.active_tab = Some(idx);
                                st.build_view_payload(Some(restored_scroll), None, None)
                            };
                            window.set_title(&format!("{} — mdview", payload.title));
                            watcher_slot = watch_active_tab(&state, &proxy);
                            deliver_view(webview, &payload, page_ready, &mut pending_render);
                        }
                        Err(err) => {
                            // Do not re-push permanently unreadable/deleted files at top of stack.
                            show_toast(webview, &err);
                        }
                    }
                }
                UserEvent::OpenRecentFile { path, source_tab_id } => {
                    if state.lock().unwrap().active_tab().map(|t| t.id) != source_tab_id {
                        return;
                    }
                    let is_known = state.lock().unwrap().config.has_recent_file(&path);
                    if !is_known {
                        show_toast(webview, "최근 파일 목록에 없는 경로입니다.");
                        return;
                    }
                    nav_generation = nav_generation.wrapping_add(1);
                    let req_gen = nav_generation;
                    if config::is_potentially_remote_path(&path) {
                        let bg_proxy = proxy.clone();
                        let bg_path = path.clone();
                        std::thread::spawn(move || {
                            let p = Path::new(&bg_path);
                            let (exists, confirmed_missing) = match std::fs::metadata(p) {
                                Ok(m) => (m.is_file(), !m.is_file()),
                                Err(e) => (false, e.kind() == std::io::ErrorKind::NotFound),
                            };
                            let remote_root_reachable = exists || remote_root_is_reachable(p);
                            let _ = bg_proxy.send_event(UserEvent::OpenRecentResolved {
                                path: bg_path,
                                source_tab_id,
                                exists,
                                confirmed_missing,
                                remote_root_reachable,
                                generation: req_gen,
                            });
                        });
                        return;
                    }
                    let (exists, confirmed_missing) = match std::fs::metadata(Path::new(&path)) {
                        Ok(m) => (m.is_file(), !m.is_file()),
                        Err(e) => (false, e.kind() == std::io::ErrorKind::NotFound),
                    };
                    let _ = proxy.send_event(UserEvent::OpenRecentResolved {
                        path,
                        source_tab_id,
                        exists,
                        confirmed_missing,
                        remote_root_reachable: true,
                        generation: req_gen,
                    });
                }
                UserEvent::OpenRecentResolved {
                    path,
                    source_tab_id,
                    exists,
                    confirmed_missing,
                    remote_root_reachable,
                    generation,
                } => {
                    if !exists {
                        if config::is_potentially_remote_path(&path) && !remote_root_reachable {
                            show_toast(
                                webview,
                                &format!("네트워크 드라이브에 연결할 수 없습니다: {path}"),
                            );
                            return;
                        }
                        if !confirmed_missing {
                            show_toast(webview, &format!("파일에 접근할 수 없습니다: {path}"));
                            return;
                        }
                        let updated = {
                            let mut st = state.lock().unwrap();
                            if let Err(err) = st.config.remove_recent_file(&path) {
                                drop(st);
                                show_toast(
                                    webview,
                                    &format!("최근 파일 목록을 저장할 수 없습니다: {err}"),
                                );
                                return;
                            }
                            st.config.recent_items()
                        };
                        if let Ok(json) = serde_json::to_string(&updated) {
                            let _ = webview.evaluate_script(&format!(
                                "window.__mdviewSetRecentFiles && window.__mdviewSetRecentFiles({json});"
                            ));
                        }
                        show_toast(
                            webview,
                            &format!("파일을 찾을 수 없으므로 최근 파일 목록에서 제거했습니다: {path}"),
                        );
                        return;
                    }
                    let _ = proxy.send_event(UserEvent::OpenFile {
                        recent_generation: Some(generation),
                        path: PathBuf::from(path),
                        new_tab: false,
                        push_history: true,
                        current_scroll_y: 0.0,
                        fragment: None,
                        source_tab_id,
                    });
                }
                UserEvent::GoBack {
                    current_scroll_y,
                    source_tab_id,
                }
                | UserEvent::GoForward {
                    current_scroll_y,
                    source_tab_id,
                } => {
                    nav_generation = nav_generation.wrapping_add(1);
                    let forward = matches!(user_event, UserEvent::GoForward { .. });
                    if let Some(payload) =
                        navigate_history(&state, forward, current_scroll_y, source_tab_id)
                    {
                        window.set_title(&format!("{} — mdview", payload.title));
                        watcher_slot = watch_active_tab(&state, &proxy);
                        deliver_view(webview, &payload, page_ready, &mut pending_render);
                    }
                }
                UserEvent::OpenFile {
                    recent_generation,
                    path,
                    new_tab,
                    push_history,
                    current_scroll_y,
                    fragment,
                    source_tab_id,
                } => {
                    if recent_generation.is_none() {
                        nav_generation = nav_generation.wrapping_add(1);
                    }
                    if !new_tab
                        && source_tab_id.is_some()
                        && state.lock().unwrap().active_tab().map(|t| t.id) != source_tab_id
                    {
                        return;
                    }
                    if let Err(msg) = crate::markdown::verify_regular_disk_file(&path) {
                        show_toast(webview, &msg);
                        return;
                    }
                    if is_image_ext(&path) {
                        if let Some(mut url) = path_to_abs_protocol_url(&path) {
                            if let Some(frag) = fragment {
                                url.push('#');
                                url.push_str(&frag);
                            }
                            let _ = proxy.send_event(UserEvent::OpenImage {
                                recent_generation,
                                request: ImageRequest::single(url),
                                current_scroll_y,
                                source_tab_id,
                                trusted: true,
                                from_document: false,
                            });
                        }
                        return;
                    }
                    if is_text_code_ext(&path) {
                        let _ = proxy.send_event(UserEvent::OpenCode {
                            recent_generation,
                            path,
                            current_scroll_y,
                            source_tab_id,
                        });
                        return;
                    }
                    let canonical = std::fs::canonicalize(&path).unwrap_or(path);

                    // If opening in a new tab (or from a non-markdown tab that would open a new tab)
                    // and this exact file is already open, focus that existing tab instead of duplicating.
                    let would_open_new = new_tab
                        || state
                            .lock()
                            .unwrap()
                            .active_tab()
                            .is_some_and(|t| !matches!(t.content, TabContent::Markdown(_)));
                    if would_open_new {
                        let existing_idx = state.lock().unwrap().find_tab_by_path(&canonical);
                        if let Some(target_idx) = existing_idx {
                            let payload = {
                                let mut st = state.lock().unwrap();
                                if let Some(cur) = st.active_tab_mut() {
                                    if source_tab_id.is_none() || source_tab_id == Some(cur.id) {
                                        cur.scroll_y = current_scroll_y;
                                    }
                                }
                                st.active_tab = Some(target_idx);
                                refresh_tab_if_stale(&mut st.tabs[target_idx]);
                                let target_scroll = if fragment.is_some() {
                                    None
                                } else {
                                    Some(st.tabs[target_idx].scroll_y)
                                };
                                st.build_view_payload(target_scroll, fragment, None)
                            };
                            window.set_title(&format!("{} — mdview", payload.title));
                            watcher_slot = watch_active_tab(&state, &proxy);
                            deliver_view(webview, &payload, page_ready, &mut pending_render);
                            return;
                        }
                    } else {
                        // Clicking a link to the currently open file in the active tab -> just jump to fragment/top.
                        let is_same_active = {
                            let st = state.lock().unwrap();
                            st.current_file()
                                .is_some_and(|cur| normalize_abs_key(cur) == normalize_abs_key(&canonical))
                        };
                        if is_same_active {
                            if let Ok(json_frag) = serde_json::to_string(&fragment) {
                                let _ = webview.evaluate_script(&format!(
                                    "window.__mdviewScrollTo && window.__mdviewScrollTo({json_frag});"
                                ));
                            }
                            return;
                        }
                    }

                    let mtime = file_mtime(&canonical);
                    match render_markdown_file(&canonical) {
                        Ok(doc) => {
                            let title = doc.title.clone();
                            let payload = {
                                let mut st = state.lock().unwrap();
                                let preserve_scroll = st.active_tab().and_then(|cur| {
                                    (source_tab_id.is_some() && source_tab_id != Some(cur.id))
                                        .then_some(cur.scroll_y)
                                });
                                let effective_scroll = preserve_scroll.unwrap_or(current_scroll_y);
                                st.open_in_tab(
                                    canonical.clone(),
                                    doc,
                                    mtime,
                                    new_tab,
                                    push_history,
                                    effective_scroll,
                                );
                                st.build_view_payload(Some(0.0), fragment, None)
                            };
                            window.set_title(&format!("{title} — mdview"));
                            watcher_slot = watch_active_tab(&state, &proxy);
                            deliver_view(webview, &payload, page_ready, &mut pending_render);
                        }
                        Err(err) => {
                            show_toast(webview, &err);
                        }
                    }
                }
                UserEvent::SwitchTab {
                    tab_id,
                    current_scroll_y,
                    source_tab_id,
                } => {
                    nav_generation = nav_generation.wrapping_add(1);
                    let target_idx = state.lock().unwrap().find_tab_by_id(tab_id);
                    if let Some(idx) = target_idx {
                        activate_tab(
                            idx,
                            current_scroll_y,
                            source_tab_id,
                            &state,
                            &window,
                            webview,
                            &proxy,
                            &mut watcher_slot,
                            page_ready,
                            &mut pending_render,
                        );
                    }
                }
                UserEvent::CycleTab {
                    delta,
                    current_scroll_y,
                    source_tab_id,
                } => {
                    nav_generation = nav_generation.wrapping_add(1);
                    let target_idx = {
                        let st = state.lock().unwrap();
                        let len = st.tabs.len();
                        if len > 1 {
                            let cur = st.active_tab.unwrap_or(0) as isize;
                            Some(((cur + delta).rem_euclid(len as isize)) as usize)
                        } else {
                            None
                        }
                    };
                    if let Some(idx) = target_idx {
                        activate_tab(
                            idx,
                            current_scroll_y,
                            source_tab_id,
                            &state,
                            &window,
                            webview,
                            &proxy,
                            &mut watcher_slot,
                            page_ready,
                            &mut pending_render,
                        );
                    }
                }
                UserEvent::SelectTabIndex {
                    index,
                    current_scroll_y,
                    source_tab_id,
                } => {
                    nav_generation = nav_generation.wrapping_add(1);
                    let valid = {
                        let st = state.lock().unwrap();
                        st.tabs.len() > 1 && index < st.tabs.len()
                    };
                    if valid {
                        activate_tab(
                            index,
                            current_scroll_y,
                            source_tab_id,
                            &state,
                            &window,
                            webview,
                            &proxy,
                            &mut watcher_slot,
                            page_ready,
                            &mut pending_render,
                        );
                    }
                }
                UserEvent::ReorderTab { tab_id, to_index } => {
                    let tabs = {
                        let mut st = state.lock().unwrap();
                        st.reorder_tab(tab_id, to_index);
                        st.tab_summaries()
                    };
                    if page_ready {
                        set_tabs(webview, &tabs);
                    }
                }
                UserEvent::CloseTab {
                    tab_id,
                    current_scroll_y,
                    detached,
                } => {
                    nav_generation = nav_generation.wrapping_add(1);
                    enum CloseOutcome {
                        NoOp,
                        ExitApp,
                        TabsOnly(Vec<TabSummary>, NavStatePayload),
                        SwitchTo(ViewStatePayload),
                    }
                    let outcome = {
                        let mut st = state.lock().unwrap();
                        if detached && st.tabs.len() <= 1 {
                            CloseOutcome::NoOp
                        } else if st.tabs.is_empty() {
                            CloseOutcome::ExitApp
                        } else if st.tabs.len() == 1 && tab_id.is_none() {
                            CloseOutcome::ExitApp
                        } else {
                            let close_idx = match tab_id {
                                Some(id) => st.find_tab_by_id(id),
                                None => st.active_tab,
                            };
                            if let Some(idx) = close_idx {
                                if st.active_tab == Some(idx) {
                                    if let Some(cur) = st.active_tab_mut() {
                                        cur.scroll_y = current_scroll_y;
                                    }
                                }
                                let (active_changed, new_active) = st.close_tab_at(idx, detached);
                                if !active_changed {
                                    CloseOutcome::TabsOnly(
                                        st.tab_summaries(),
                                        st.nav_state_for_active(),
                                    )
                                } else if let Some(next_idx) = new_active {
                                    refresh_tab_if_stale(&mut st.tabs[next_idx]);
                                    let scroll = st.tabs[next_idx].scroll_y;
                                    CloseOutcome::SwitchTo(st.build_view_payload(Some(scroll), None, None))
                                } else {
                                    CloseOutcome::ExitApp
                                }
                            } else {
                                CloseOutcome::NoOp
                            }
                        }
                    };
                    match outcome {
                        CloseOutcome::NoOp => {}
                        CloseOutcome::ExitApp => {
                            drop(single_instance_guard.take());
                            if let Some(bounds) =
                                win_snap::finalize_exit_bounds(&window, last_normal_bounds.as_ref())
                            {
                                state.lock().unwrap().config.set_window_bounds(bounds);
                            }
                            webview_opt = None;
                            *control_flow = ControlFlow::Exit;
                        }
                        CloseOutcome::TabsOnly(tabs, nav) => {
                            if page_ready {
                                set_tabs(webview, &tabs);
                                set_nav_state(webview, &nav);
                            }
                        }
                        CloseOutcome::SwitchTo(payload) => {
                            window.set_title(&format!("{} — mdview", payload.title));
                            watcher_slot = watch_active_tab(&state, &proxy);
                            deliver_view(webview, &payload, page_ready, &mut pending_render);
                        }
                    }
                }
                UserEvent::ReloadFile {
                    tab_id,
                    path,
                    preserve_scroll,
                    manual,
                    retry_count,
                } => {
                    let target = {
                        let st = state.lock().unwrap();
                        if !manual && !st.matches_watch(tab_id, path.as_deref()) {
                            return;
                        }
                        st.active_tab().and_then(|tab| {
                            Some((tab.file_path.clone()?, tab.content.reload_kind()))
                        })
                    };
                    let Some((path, kind)) = target else {
                        if manual {
                            show_toast(webview, "새로고침할 로컬 파일이 없습니다.");
                        }
                        return;
                    };
                    let mtime = file_mtime(&path);
                    let fresh = match kind.reload(&path) {
                        Ok(content) => content,
                        Err(error) => {
                            if !manual && retry_count == 0 {
                                // Editors often briefly hold an exclusive lock during atomic save.
                                let retry_proxy = proxy.clone();
                                let retry_path = path.clone();
                                std::thread::spawn(move || {
                                    std::thread::sleep(Duration::from_millis(150));
                                    let _ = retry_proxy.send_event(UserEvent::ReloadFile {
                                        tab_id,
                                        path: Some(retry_path),
                                        preserve_scroll,
                                        manual: false,
                                        retry_count: 1,
                                    });
                                });
                                return;
                            }
                            show_toast(webview, &format!("새로고침 실패 — {error}"));
                            return;
                        }
                    };
                    if let TabContent::Markdown(doc) | TabContent::Code(doc) = &fresh {
                        window.set_title(&format!("{} — mdview", doc.title));
                        let payload = LiveUpdatePayload {
                            title: doc.title.clone(),
                            meta: format!(
                                "{} · {} lines · {}",
                                doc.encoding,
                                doc.line_count,
                                format_bytes(doc.byte_size)
                            ),
                            body_html: doc.body_html.clone(),
                            toc_html: match &fresh {
                                TabContent::Markdown(_) => render_toc_html(&doc.toc),
                                _ => String::new(),
                            },
                            preserve_scroll,
                            manual,
                        };
                        if let Some(tab) = state.lock().unwrap().active_tab_mut() {
                            tab.content = fresh;
                            tab.last_modified = mtime;
                        }
                        if !page_ready {
                            pending_render = Some(PendingRender {
                                fragment: None,
                                toast: None,
                            });
                        } else if let Ok(json) = serde_json::to_string(&payload) {
                            let _ = webview.evaluate_script(&format!(
                                "window.__mdviewUpdate && window.__mdviewUpdate({json});"
                            ));
                        }
                    } else {
                        let toast = if manual { "이미지 새로고침됨" } else { "파일 변경 감지 — 자동 갱신됨" };
                        let payload = {
                            let mut st = state.lock().unwrap();
                            if let Some(tab) = st.active_tab_mut() {
                                let mut fresh_content = fresh;
                                if let (TabContent::Image(old_img), TabContent::Image(new_img)) =
                                    (&tab.content, &mut fresh_content)
                                {
                                    new_img.inherit_gallery(old_img);
                                }
                                tab.content = fresh_content;
                                tab.last_modified = mtime;
                            }
                            st.build_view_payload(Some(0.0), None, Some(toast.to_owned()))
                        };
                        deliver_view(webview, &payload, page_ready, &mut pending_render);
                    }
                }
                }
            }
            _ => {}
        }
    });
}

fn show_toast(webview: &wry::WebView, message: &str) {
    if let Ok(json) = serde_json::to_string(message) {
        let _ = webview.evaluate_script(&format!(
            "window.__mdviewToast && window.__mdviewToast({json});"
        ));
    }
}

fn reset_gallery_nav(webview: &wry::WebView) {
    let _ = webview.evaluate_script(
        "window.__mdviewResetGalleryNav && window.__mdviewResetGalleryNav();",
    );
}

fn check_cross_share_unc_allowed(
    window: &Window,
    state: &Arc<Mutex<AppState>>,
    path: &Path,
) -> bool {
    let needs_unc_confirm = {
        let st = state.lock().unwrap();
        !ImageAuthContext::from_state_without_dir_canon(&st).allows_before_fs(path)
    };
    !needs_unc_confirm || confirm_cross_share_unc(window, path)
}

/// On Windows, `normalize_abs_key` skips `canonicalize()` on mapped network drives (`DRIVE_REMOTE`)
/// to avoid SMB stalls during parsing, storing keys like `z:\dir\img.png`, while `canonicalize()`
/// resolves them to `\\?\UNC\server\share\dir\img.png`. This verifies that a mapped-drive requested
/// path is explicitly allowlisted AND its canonicalized target remains under that drive's mapped root
/// (preventing symlink escapes to arbitrary other UNC shares).
fn mapped_drive_target_matches_allowed(
    requested: &Path,
    canonical_target: &Path,
    is_key_allowed: impl Fn(&PathBuf) -> bool,
) -> bool {
    let clean_req = strip_verbatim_prefix(requested);
    let req_str = clean_req.to_string_lossy();
    let bytes = req_str.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !matches!(bytes[2], b'\\' | b'/')
    {
        return false;
    }
    if !config::is_potentially_remote_path(&req_str) {
        return false;
    }
    let req_key = normalize_abs_key(&clean_req);
    if !is_key_allowed(&req_key) {
        return false;
    }
    let drive_root = format!("{}:\\", bytes[0] as char);
    let Ok(root_canon) = std::fs::canonicalize(&drive_root) else {
        return false;
    };
    let root_key = normalize_abs_key(&root_canon);
    let target_key = normalize_abs_key(canonical_target);
    target_key.starts_with(&root_key)
}

fn set_tabs(webview: &wry::WebView, tabs: &[TabSummary]) {
    if let Ok(json) = serde_json::to_string(tabs) {
        let _ = webview.evaluate_script(&format!(
            "window.__mdviewSetTabs && window.__mdviewSetTabs({json});"
        ));
    }
}

fn set_nav_state(webview: &wry::WebView, nav: &NavStatePayload) {
    if let Ok(json) = serde_json::to_string(nav) {
        let _ = webview.evaluate_script(&format!(
            "window.__mdviewSetNavState && window.__mdviewSetNavState({json});"
        ));
    }
}

fn render_view(webview: &wry::WebView, payload: &ViewStatePayload) {
    if let Ok(json) = serde_json::to_string(payload) {
        let _ = webview.evaluate_script(&format!(
            "window.__mdviewRenderState && window.__mdviewRenderState({json});"
        ));
    }
}

fn deliver_view(
    webview: &wry::WebView,
    payload: &ViewStatePayload,
    page_ready: bool,
    pending_render: &mut Option<PendingRender>,
) {
    if !page_ready {
        *pending_render = Some(PendingRender {
            fragment: payload.fragment.clone(),
            toast: payload.toast.clone(),
        });
    } else {
        render_view(webview, payload);
    }
}

enum ImageOpen {
    Display(Box<ViewStatePayload>),
    CacheMiss {
        tab_id: u64,
        gallery_id: u64,
        index: usize,
        dir: isize,
    },
    Stale,
}

// Both seeding and stepping must enforce the same pre-I/O share check and
// post-canonicalization authorization. Only a validated remote URL has no path.
fn resolve_image_path(
    src: &str,
    auth: Option<&ImageAuthContext>,
) -> Result<Option<PathBuf>, String> {
    if is_remote_image_url(src) {
        return Ok(None);
    }
    let invalid = "이 뷰어에서는 이미지 파일만 열 수 있습니다.";
    let denied = "허용되지 않은 로컬 이미지 경로입니다.";
    let (path, _) = parse_mdlocal_target(src).ok_or(invalid)?;
    if !is_image_ext(&path) {
        return Err(invalid.to_owned());
    }
    if auth.is_some_and(|ctx| !ctx.allows_before_fs(&path)) {
        return Err(denied.to_owned());
    }
    let canonical = std::fs::canonicalize(&path)
        .map_err(|_| format!("이미지를 찾을 수 없습니다: {}", path.display()))?;
    if !is_image_ext(&canonical) {
        return Err(invalid.to_owned());
    }
    if auth.is_some_and(|ctx| !ctx.allows_canonical(&path, &canonical)) {
        return Err(denied.to_owned());
    }
    Ok(Some(canonical))
}

fn load_image(
    src: &str,
    auth: Option<&ImageAuthContext>,
) -> Result<(Option<PathBuf>, ImageDoc), String> {
    match resolve_image_path(src, auth)? {
        Some(path) => {
            let img = build_local_image_doc(&path, raw_fragment(src), None)?;
            Ok((Some(path), img))
        }
        None => Ok((None, build_remote_image_doc(src))),
    }
}

impl ImageGallery {
    // A full list is sent on initial open and as a fallback after a cache miss.
    // Remap the target and the current position as untrusted entries are removed.
    fn seed(
        request: &mut ImageRequest,
        auth: Option<&ImageAuthContext>,
        id: u64,
    ) -> (Arc<Self>, usize, Option<usize>) {
        let raw = std::mem::take(&mut request.image_gallery);
        let requested = request.image_gallery_index.filter(|&i| i < raw.len());
        let previous = requested
            .zip(request.step_dir)
            .map(|(i, dir)| (i as isize - dir).rem_euclid(raw.len() as isize) as usize);
        let mut entries = Vec::with_capacity(raw.len());
        let mut current = 0;
        let mut target = None;
        for (i, url) in raw.into_iter().enumerate() {
            let allowed_key = match resolve_image_path(&url, auth) {
                Ok(Some(path)) => {
                    if !std::fs::metadata(&path)
                        .is_ok_and(|m| m.is_file() && m.len() <= MAX_ASSET_BYTES)
                    {
                        continue;
                    }
                    Some(markdown::resolved_abs_key(&path))
                }
                Ok(None) => None,
                Err(_) => continue,
            };
            if previous == Some(i) {
                current = entries.len();
            }
            let selected = match request.step_dir {
                Some(1) => target.is_none() && requested.is_some_and(|idx| i >= idx),
                Some(-1) => requested.is_some_and(|idx| i <= idx),
                _ => {
                    request.src.as_ref() == Some(&url) && (requested == Some(i) || target.is_none())
                }
            };
            if selected {
                target = Some(entries.len());
            }
            entries.push(GalleryEntry { url, allowed_key });
        }
        (Arc::new(Self { id, entries }), current, target)
    }
}

fn open_image(
    state: &Mutex<AppState>,
    mut request: ImageRequest,
    trusted: bool,
    from_document: bool,
    source_tab_id: Option<u64>,
    current_scroll_y: f64,
    generation: u64,
) -> Result<ImageOpen, String> {
    // Share the cached URLs, including embedded images. Probe candidates
    // outside the state lock, including on retries after a failed entry.
    let (mut ctx, cached) = {
        let st = state.lock().unwrap();
        let cached = if request.replace_tab {
            let Some(tab) = st.active_tab().filter(|tab| Some(tab.id) == source_tab_id) else {
                return Ok(ImageOpen::Stale);
            };
            let TabContent::Image(img) = &tab.content else {
                return Ok(ImageOpen::Stale);
            };
            if !img.gallery.entries.is_empty() {
                if request.gallery_id.is_some_and(|id| id != img.gallery.id) {
                    // A newer image open has reseeded this tab. Discard the old indices.
                    return Ok(ImageOpen::Display(Box::new(
                        st.build_view_payload(None, None, None),
                    )));
                }
                Some((Arc::clone(&img.gallery), img.gallery_index))
            } else if request.image_gallery.is_empty()
                && let (Some(index), Some(dir)) = (request.image_gallery_index, request.step_dir)
            {
                return Ok(ImageOpen::CacheMiss {
                    tab_id: tab.id,
                    gallery_id: request.gallery_id.unwrap_or(0),
                    index,
                    dir,
                });
            } else {
                None
            }
        } else {
            None
        };
        (ImageAuthContext::from_state_without_dir_canon(&st), cached)
    };
    ctx.populate_dir_canon();
    let auth = (!trusted).then_some(&ctx);
    let mut include_gallery = cached.is_none() || request.gallery_id.is_none();
    let (mut gallery, mut current, mut target) = if let Some((gallery, current)) = cached {
        let entries = &gallery.entries;
        let target = if let Some(dir) = request.step_dir {
            // Queued steps may still use the indices from before a deletion.
            // Follow the requested direction from the last committed position.
            let next = current
                .checked_add_signed(dir)
                .filter(|&i| i < entries.len());
            next.or_else(|| {
                request
                    .image_gallery_index
                    .filter(|&i| (dir > 0 && i == 0) || (dir < 0 && i == entries.len() - 1))
            })
        } else {
            let idx = entries
                .iter()
                .position(|e| request.src.as_ref() == Some(&e.url));
            if let Some(index) = idx.filter(|&i| i != current) {
                request.step_dir = Some(if index > current { 1 } else { -1 });
            }
            idx
        };
        (gallery, current, target)
    } else {
        ImageGallery::seed(&mut request, auth, generation)
    };

    let mut warning = None;
    let (path, mut img) = loop {
        let Some(dir) = request.step_dir else {
            break load_image(
                request.src.as_deref().ok_or("이미지 경로가 없습니다.")?,
                auth,
            )?;
        };
        let Some(index) = target.filter(|&i| i < gallery.entries.len()) else {
            // No good image remains in this direction. Keep displaying the
            // current one, but correct the count and disable the exhausted edge.
            let mut st = state.lock().unwrap();
            if let Some(TabContent::Image(img)) = st.active_tab_mut().map(|t| &mut t.content) {
                img.gallery = gallery;
                img.gallery_index = current;
            }
            return Ok(ImageOpen::Display(Box::new(
                st.build_view_payload(None, None, warning),
            )));
        };
        match load_image(&gallery.entries[index].url, auth) {
            Ok(loaded) => break loaded,
            Err(error) => {
                warning = Some(format!("이미지 건너뜀 — {error}"));
                // The entry owns its authorization, so pruning it also revokes its key.
                Arc::make_mut(&mut gallery).entries.remove(index);
                include_gallery = true;
                if index < current {
                    current -= 1;
                }
                target = if dir > 0 {
                    Some(index)
                } else {
                    index.checked_sub(1)
                };
            }
        }
    };
    img.gallery = gallery;
    img.gallery_index = target.unwrap_or(0);
    if img.doc_unc_share.is_none() {
        img.doc_unc_share = ctx.doc_unc_share;
    }
    let mtime = path.as_deref().and_then(file_mtime);
    let remote_key = path.is_none().then(|| img.src_url.clone());
    let mut st = state.lock().unwrap();
    let opener_tab_id = if !request.replace_tab && from_document {
        source_tab_id.filter(|&id| {
            st.find_tab_by_id(id)
                .is_some_and(|i| !matches!(st.tabs[i].content, TabContent::Image(_)))
        })
    } else {
        None
    };
    let existing = if request.replace_tab {
        st.active_tab
    } else if let Some(canonical) = &path {
        st.find_tab_by_local_target(canonical, img.local_fragment())
    } else {
        st.find_tab_by_remote_key(&img.src_url)
    };
    if let Some(idx) = existing {
        if let Some(cur) = st.active_tab_mut()
            && (source_tab_id.is_none() || source_tab_id == Some(cur.id))
        {
            cur.scroll_y = current_scroll_y;
        }
        let tab = &mut st.tabs[idx];
        if img.gallery.entries.is_empty()
            && let TabContent::Image(old) = &tab.content
        {
            img.inherit_gallery(old);
        }
        tab.file_path = path;
        tab.remote_key = remote_key;
        tab.content = TabContent::Image(img);
        tab.last_modified = mtime;
        if let Some(opener) = opener_tab_id
            && opener != tab.id
        {
            tab.opener_tab_id = Some(opener);
        }
        st.active_tab = Some(idx);
    } else {
        st.open_image_in_new_tab(
            path,
            remote_key,
            img,
            mtime,
            current_scroll_y,
            source_tab_id,
            opener_tab_id,
        );
    }
    Ok(ImageOpen::Display(Box::new(st.view_payload(
        Some(0.0),
        None,
        warning,
        include_gallery,
    ))))
}

fn is_remote_image_url(url: &str) -> bool {
    if url
        .as_bytes()
        .get(..11)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"data:image/"))
    {
        return true;
    }
    if url.starts_with("http://mdlocal.localhost/") || url.starts_with("https://mdlocal.localhost/") {
        return false;
    }
    url.starts_with("http://") || url.starts_with("https://")
}

/// Window a large gallery around the selected index/src so clicking image 501+ stays valid and aligned.
fn window_gallery(
    raw: Vec<String>,
    raw_index: Option<usize>,
    src: &str,
    max_len: usize,
) -> (Vec<String>, Option<usize>) {
    if raw.len() <= max_len {
        return (raw, raw_index);
    }
    let anchor = raw_index
        .filter(|&i| i < raw.len())
        .or_else(|| raw.iter().position(|u| u == src))
        .unwrap_or(0);
    let half = max_len / 2;
    let start = anchor.saturating_sub(half).min(raw.len() - max_len);
    (
        raw.into_iter().skip(start).take(max_len).collect(),
        Some(anchor - start),
    )
}

fn remote_root_is_reachable(path: &Path) -> bool {
    let clean = strip_verbatim_prefix(path);
    let s = clean.to_string_lossy();
    if let Some(share) = unc_share_prefix(&s.to_ascii_lowercase()) {
        return Path::new(share).exists();
    }
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        let root = format!("{}:\\", b[0] as char);
        return Path::new(&root).exists();
    }
    false
}

#[cfg(windows)]
fn confirm_cross_share_unc(window: &Window, path: &Path) -> bool {
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO, MessageBoxW,
    };
    let clean = strip_verbatim_prefix(path);
    let title: Vec<u16> = "원격 네트워크 경로 열기 확인".encode_utf16().chain([0]).collect();
    let body: Vec<u16> = format!(
        "현재 문서와 다른 원격 네트워크 공유 경로에 연결하려고 합니다.\n\n{}\n\n계속 여시겠습니까?",
        clean.display()
    )
    .encode_utf16()
    .chain([0])
    .collect();
    let hwnd = window.hwnd() as HWND;
    unsafe { MessageBoxW(hwnd, body.as_ptr(), title.as_ptr(), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES }
}

#[cfg(not(windows))]
fn confirm_cross_share_unc(_window: &Window, _path: &Path) -> bool {
    true
}

fn launch_editor_process(editor_exe: &str, target: &Path) -> Result<(), String> {
    // Let std::process quote the target, including for a user-selected .cmd or .bat editor.
    std::process::Command::new(editor_exe)
        .arg(target)
        .spawn()
        .map_err(|e| format!("편집기 실행 실패: {e}"))?;
    Ok(())
}

fn is_dangerous_file(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return true;
    };
    let name = name.to_string_lossy();
    // Windows shell associations ignore trailing spaces and dots. Reject streams too.
    let name = name.trim_end_matches([' ', '.']);
    if name.is_empty() || name.contains(':') {
        return true;
    }
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe"
            | "com"
            | "scr"
            | "pif"
            | "msi"
            | "msp"
            | "vbs"
            | "vbe"
            | "jse"
            | "wsf"
            | "wsh"
            | "hta"
            | "cpl"
            | "lnk"
            | "reg"
            | "inf"
            | "url"
            | "scf"
            | "application"
            | "appref-ms"
            | "msix"
            | "msixbundle"
            | "appx"
            | "appxbundle"
            | "msc"
            | "bat"
            | "cmd"
            | "js"
            | "ps1"
            | "psm1"
            | "psd1"
            | "py"
            | "pyw"
            | "pyz"
            | "pyzw"
            | "pyc"
            | "pyo"
            | "jar"
            | "jnlp"
            | "chm"
            | "ws"
            | "wsc"
            | "sct"
            | "xll"
            | "diagcab"
            | "appinstaller"
            | "settingcontent-ms"
            | "library-ms"
            | "search-ms"
            | "rdp"
            | "iso"
            | "img"
            | "vhd"
            | "vhdx"
            | "msu"
            | "docm"
            | "xlsm"
            | "pptm"
            | "dotm"
            | "xltm"
            | "website"
            | "gadget"
            | "sh"
            | "bash"
            | "zsh"
            | "rb"
            | "pl"
            | "php"
    )
}

fn is_safe_external_doc_ext(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "pdf"
            | "txt"
            | "md"
            | "markdown"
            | "csv"
            | "tsv"
            | "rtf"
            | "epub"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "svg"
            | "bmp"
            | "ico"
            | "avif"
            | "mp4"
            | "webm"
            | "mkv"
            | "mov"
            | "mp3"
            | "wav"
            | "flac"
            | "ogg"
            | "m4a"
            | "docx"
            | "xlsx"
            | "pptx"
            | "odt"
            | "ods"
            | "odp"
            | "hwp"
            | "hwpx"
            | "zip"
            | "7z"
            | "tar"
            | "gz"
            | "rar"
    )
}

#[cfg(windows)]
fn confirm_open_external_file(window: &Window, clean_path: &Path) -> bool {
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO, MessageBoxW,
    };

    let title: Vec<u16> = "외부 파일 열기 확인".encode_utf16().chain([0]).collect();
    let msg_str = format!(
        "다음 파일은 일반적인 문서 또는 미디어 형식이 아닙니다.\n\n{}\n\nWindows 기본 앱으로 계속 여시겠습니까?",
        clean_path.display()
    );
    let text: Vec<u16> = msg_str.encode_utf16().chain([0]).collect();
    let hwnd = window.hwnd() as HWND;
    unsafe {
        MessageBoxW(
            hwnd,
            text.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    }
}

#[cfg(not(windows))]
fn confirm_open_external_file(_window: &Window, _clean_path: &Path) -> bool {
    true
}

struct ImageAuthContext {
    doc_dir: Option<PathBuf>,
    doc_dir_canon: Option<PathBuf>,
    doc_unc_share: Option<String>,
    allowed_keys: HashSet<PathBuf>,
}

impl ImageAuthContext {
    fn from_state_without_dir_canon(st: &AppState) -> Self {
        let mut allowed_keys = HashSet::new();
        let doc_file = st.current_file();
        let doc_dir = doc_file.and_then(|p| p.parent()).map(Path::to_path_buf);
        let mut doc_unc_share = doc_file.and_then(|p| {
            let clean = strip_verbatim_prefix(p);
            let lower = clean.to_string_lossy().to_ascii_lowercase();
            unc_share_prefix(&lower).map(str::to_owned)
        });
        if let Some(tab) = st.active_tab() {
            match &tab.content {
                TabContent::Markdown(doc) => {
                    allowed_keys.extend(doc.allowed_abs_assets.iter().cloned());
                }
                TabContent::Code(_) => {}
                TabContent::Image(cur) => {
                    if doc_unc_share.is_none() {
                        doc_unc_share = cur.doc_unc_share.clone();
                    }
                    if let Some(ref k) = cur.allowed_abs_path {
                        allowed_keys.insert(k.clone());
                    }
                    allowed_keys.extend(
                        cur.gallery
                            .entries
                            .iter()
                            .filter_map(|e| e.allowed_key.clone()),
                    );
                }
            }
        }
        Self {
            doc_dir,
            doc_dir_canon: None,
            doc_unc_share,
            allowed_keys,
        }
    }

    fn populate_dir_canon(&mut self) {
        self.doc_dir_canon = self
            .doc_dir
            .as_deref()
            .and_then(|d| std::fs::canonicalize(d).ok());
    }

    fn allows_before_fs(&self, path: &Path) -> bool {
        let clean = strip_verbatim_prefix(path);
        let key = normalize_abs_key(&clean);
        if self.allowed_keys.contains(&key) {
            return true;
        }
        let s = clean.to_string_lossy().to_ascii_lowercase();
        if s.starts_with(r"\\") {
            let Some(ref doc_share) = self.doc_unc_share else {
                return false;
            };
            if unc_share_prefix(&s) != Some(doc_share.as_str()) {
                return false;
            }
        }
        true
    }

    fn allows_canonical(&self, requested: &Path, canonical: &Path) -> bool {
        let key = normalize_abs_key(canonical);
        if self.allowed_keys.contains(&key) {
            return true;
        }
        if mapped_drive_target_matches_allowed(requested, canonical, |k| {
            self.allowed_keys.contains(k)
        }) {
            return true;
        }
        if !self.allows_before_fs(canonical) {
            return false;
        }
        if let Some(ref dir_canon) = self.doc_dir_canon {
            return within_asset_root(canonical, dir_canon);
        }
        is_safe_asset_path(canonical, self.doc_dir.as_deref())
    }
}

fn system_notepad_exe() -> PathBuf {
    if let Some(root) = std::env::var_os("SystemRoot").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(&root).join("System32").join("notepad.exe");
        if p.is_file() {
            return p;
        }
        let p2 = PathBuf::from(root).join("notepad.exe");
        if p2.is_file() {
            return p2;
        }
    }
    PathBuf::from("notepad.exe")
}

fn system_explorer_exe() -> PathBuf {
    if let Some(root) = std::env::var_os("SystemRoot").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(root).join("explorer.exe");
        if p.is_file() {
            return p;
        }
    }
    PathBuf::from("explorer.exe")
}

fn resolve_external_target(path: &Path) -> Result<(PathBuf, bool), String> {
    let canonical = std::fs::canonicalize(path)
        .map_err(|_| format!("파일을 열 수 없습니다: {}", path.display()))?;
    let is_dir = canonical.is_dir();
    if !is_dir {
        // Check both names in case the link used a symlink or short alias.
        if is_dangerous_file(path) || is_dangerous_file(&canonical) {
            return Err(
                "보안을 위해 실행 파일, 스크립트 및 바로 가기 열기가 차단되었습니다.".to_owned(),
            );
        }
        if !canonical.is_file() {
            return Err(format!("파일을 찾을 수 없습니다: {}", path.display()));
        }
    }
    Ok((strip_verbatim_prefix(&canonical), is_dir))
}

fn open_external_file(
    window: &Window,
    proxy: &EventLoopProxy<UserEvent>,
    webview: &wry::WebView,
    path: &Path,
) {
    let (clean, is_dir) = match resolve_external_target(path) {
        Ok(target) => target,
        Err(error) => {
            show_toast(webview, &error);
            return;
        }
    };
    if is_dir {
        let bg_proxy = proxy.clone();
        std::thread::spawn(move || {
            if let Err(error) = open::that_detached(&clean) {
                let _ = bg_proxy.send_event(UserEvent::ShowToast(format!(
                    "폴더 열기 실패: {error}"
                )));
            }
        });
        return;
    }
    if !is_safe_external_doc_ext(&clean) && !confirm_open_external_file(window, &clean) {
        return;
    }
    let bg_proxy = proxy.clone();
    std::thread::spawn(move || {
        if let Err(error) = open::that_detached(&clean) {
            let _ = bg_proxy.send_event(UserEvent::ShowToast(format!(
                "기본 앱 실행 실패: {error}"
            )));
        }
    });
}

fn open_external_url(proxy: &EventLoopProxy<UserEvent>, webview: &wry::WebView, url: &str) {
    // Invalid internal links must never fall through to the system browser.
    if url.starts_with("http://mdlocal.localhost/") || url.starts_with("https://mdlocal.localhost/")
    {
        show_toast(webview, "로컬 링크 경로가 올바르지 않습니다.");
    } else if url.starts_with("http://")
        || url.starts_with("https://")
        || url.starts_with("mailto:")
    {
        let bg_proxy = proxy.clone();
        let target = url.to_owned();
        std::thread::spawn(move || {
            if let Err(error) = open::that_detached(&target) {
                let _ = bg_proxy.send_event(UserEvent::ShowToast(format!(
                    "기본 앱 실행 실패: {error}"
                )));
            }
        });
    } else {
        show_toast(webview, "지원하지 않는 링크 형식입니다.");
    }
}

fn parse_mdlocal_target(url: &str) -> Option<(PathBuf, Option<String>)> {
    let rest = url.strip_prefix("http://mdlocal.localhost")?;
    // Only filesystem segments are decoded here. The viewer tries the exact
    // fragment first, then decodes it once when resolving a text anchor.
    let path_only = rest.split(['?', '#']).next()?;
    let (_is_abs, local_path) = resolve_local_asset_path(path_only)?;
    Some((local_path, raw_fragment(rest).map(str::to_owned)))
}

fn navigate_history(
    state: &Mutex<AppState>,
    forward: bool,
    current_scroll_y: f64,
    source_tab_id: Option<u64>,
) -> Option<ViewStatePayload> {
    {
        let mut st = state.lock().unwrap();
        let active_idx = st.active_tab?;
        if source_tab_id.is_some() && Some(st.tabs[active_idx].id) != source_tab_id {
            return None;
        }
        if !forward && matches!(st.tabs[active_idx].content, TabContent::Image(_)) {
            let opener_id = st.tabs[active_idx].opener_tab_id?;
            let opener_idx = st.find_tab_by_id(opener_id)?;
            if opener_idx == active_idx {
                return None;
            }
            let removed = st.tabs.remove(active_idx);
            for tab in &mut st.tabs {
                if tab.opener_tab_id == Some(removed.id) {
                    tab.opener_tab_id = None;
                }
            }
            let next_idx = st.find_tab_by_id(opener_id)?;
            st.active_tab = Some(next_idx);
            refresh_tab_if_stale(&mut st.tabs[next_idx]);
            let scroll = st.tabs[next_idx].scroll_y;
            return Some(st.build_view_payload(Some(scroll), None, None));
        }
    }
    let mut skipped = None;
    loop {
        let entry = {
            let mut st = state.lock().unwrap();
            let tab = st.active_tab_mut()?;
            let stack = if forward {
                &mut tab.forward_stack
            } else {
                &mut tab.back_stack
            };
            let Some(entry) = stack.pop() else {
                // Exhausted after skips: keep the current document and disable the button.
                return skipped
                    .map(|msg| st.build_view_payload(Some(current_scroll_y), None, Some(msg)));
            };
            entry
        };

        let mtime = file_mtime(&entry.path);
        let doc = match render_markdown_file(&entry.path) {
            Ok(doc) => doc,
            Err(error) => {
                // Includes missing, locked, oversized and no-longer-regular files.
                skipped = Some(format!("파일 건너뜀 — {error}"));
                continue;
            }
        };
        let mut st = state.lock().unwrap();
        let tab = st.active_tab_mut()?;
        if let Some(path) = tab.file_path.replace(entry.path) {
            let to = if forward {
                &mut tab.back_stack
            } else {
                &mut tab.forward_stack
            };
            to.push(HistoryEntry {
                path,
                scroll_y: current_scroll_y,
                fragment: None,
            });
        }
        tab.content = TabContent::Markdown(doc);
        tab.last_modified = mtime;
        tab.scroll_y = entry.scroll_y;
        let fragment = if entry.scroll_y > 1.0 {
            None
        } else {
            entry.fragment
        };
        return Some(st.build_view_payload(Some(entry.scroll_y), fragment, skipped));
    }
}

enum ReloadKind {
    Markdown,
    Code,
    Image(Option<String>),
}

impl TabContent {
    fn reload_kind(&self) -> ReloadKind {
        match self {
            Self::Markdown(_) => ReloadKind::Markdown,
            Self::Code(_) => ReloadKind::Code,
            Self::Image(img) => ReloadKind::Image(img.local_fragment().map(str::to_owned)),
        }
    }
}

impl ReloadKind {
    fn reload(self, path: &Path) -> Result<TabContent, String> {
        match self {
            Self::Markdown => render_markdown_file(path).map(TabContent::Markdown),
            Self::Code => render_code_file(path).map(TabContent::Code),
            Self::Image(fragment) => {
                let bust = SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(1);
                build_local_image_doc(path, fragment.as_deref(), Some(bust)).map(TabContent::Image)
            }
        }
    }
}

fn refresh_tab_if_stale(tab: &mut TabState) -> bool {
    let Some(ref path) = tab.file_path else {
        return false;
    };
    let mtime = file_mtime(path);
    if tab.last_modified != mtime {
        if let Ok(mut fresh) = tab.content.reload_kind().reload(path) {
            if let (TabContent::Image(old_img), TabContent::Image(new_img)) =
                (&tab.content, &mut fresh)
            {
                new_img.inherit_gallery(old_img);
            }
            tab.content = fresh;
            tab.last_modified = mtime;
            return true;
        }
    }
    false
}

fn activate_tab(
    target_idx: usize,
    current_scroll_y: f64,
    source_tab_id: Option<u64>,
    state: &Arc<Mutex<AppState>>,
    window: &Window,
    webview: &wry::WebView,
    proxy: &EventLoopProxy<UserEvent>,
    watcher_slot: &mut Option<FileWatchHandle>,
    page_ready: bool,
    pending_render: &mut Option<PendingRender>,
) {
    let payload = {
        let mut st = state.lock().unwrap();
        if target_idx >= st.tabs.len() {
            return;
        }
        if st.active_tab == Some(target_idx) {
            if !refresh_tab_if_stale(&mut st.tabs[target_idx]) {
                return;
            }
            let tab = &mut st.tabs[target_idx];
            if source_tab_id.is_none() || source_tab_id == Some(tab.id) {
                tab.scroll_y = current_scroll_y;
            }
            let scroll = tab.scroll_y;
            st.build_view_payload(Some(scroll), None, None)
        } else {
            if let Some(cur) = st.active_tab_mut() {
                if source_tab_id.is_none() || source_tab_id == Some(cur.id) {
                    cur.scroll_y = current_scroll_y;
                }
            }
            st.active_tab = Some(target_idx);
            refresh_tab_if_stale(&mut st.tabs[target_idx]);
            let scroll = st.tabs[target_idx].scroll_y;
            st.build_view_payload(Some(scroll), None, None)
        }
    };
    window.set_title(&format!("{} — mdview", payload.title));
    *watcher_slot = watch_active_tab(state, proxy);
    deliver_view(webview, &payload, page_ready, pending_render);
}

#[derive(Debug, PartialEq)]
enum CliArgs {
    Uninstall {
        quiet: bool,
    },
    Open {
        files: Vec<PathBuf>,
        fragment: Option<String>,
        new_window: bool,
    },
}

fn parse_cli_args(args: impl IntoIterator<Item = OsString>) -> CliArgs {
    let mut args = args.into_iter().peekable();
    if args
        .peek()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("--uninstall"))
    {
        let quiet = args.any(|s| {
            s.to_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("--quiet") || s.eq_ignore_ascii_case("/S"))
        });
        return CliArgs::Uninstall { quiet };
    }

    let mut files = Vec::new();
    let mut fragment = None;
    let mut new_window = false;
    while let Some(arg) = args.next() {
        let flag = arg.to_str().unwrap_or_default();
        if flag == "--" {
            files.extend(args.map(PathBuf::from));
            break;
        } else if flag.eq_ignore_ascii_case("--new-window") {
            new_window = true;
        } else if flag.eq_ignore_ascii_case("--fragment") {
            // Keep the new-window fragment intact for SVG or raw-first anchor lookup.
            if let Some(value) = args.next().filter(|s| !s.is_empty()) {
                fragment = Some(value.to_string_lossy().into_owned());
            }
        } else if !flag.starts_with("--") {
            files.push(PathBuf::from(arg));
        }
    }
    CliArgs::Open {
        files,
        fragment,
        new_window,
    }
}

fn handle_custom_protocol(
    state: &Arc<Mutex<AppState>>,
    uri_path: &str,
    start_maximized: bool,
) -> Response<Cow<'static, [u8]>> {
    if uri_path == "/__mdview_doc__" {
        let mut st = state.lock().unwrap();
        let fragment = st.initial_fragment.take();
        let toast = st.initial_toast.take();
        let base_href = st.current_file().and_then(|p| file_parent_base_href(p));
        let image_info;
        let initial = match st.active_tab().map(|tab| &tab.content) {
            Some(TabContent::Markdown(doc)) => InitialContent::Markdown {
                doc,
                base_href: base_href.as_deref(),
                fragment: fragment.as_deref(),
            },
            Some(TabContent::Code(doc)) => InitialContent::Code { doc },
            Some(TabContent::Image(img)) => {
                image_info = ImageViewInfo {
                    title: img.title.clone(),
                    meta: img.meta.clone(),
                    src_url: img.src_url.clone(),
                    path_display: img.path_display.clone(),
                    is_local: img.is_local,
                    image_gallery: img.gallery.urls(),
                    gallery_id: img.gallery.id,
                    image_gallery_index: img.gallery_index,
                };
                InitialContent::Image(&image_info)
            }
            None => InitialContent::Empty,
        };
        let recent_files = if st.active_tab().is_none() {
            st.config.recent_items()
        } else {
            Vec::new()
        };
        let html = build_document_html(
            initial,
            &st.config.editor_info(),
            st.current_file().is_some(),
            &st.tab_summaries(),
            &recent_files,
            toast.as_deref(),
            start_maximized,
        );
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CACHE_CONTROL, "no-store")
            .body(Cow::Owned(html.into_bytes()))
            .unwrap();
    }

    if let Some(resp) = vendor::serve_vendor_asset(uri_path) {
        return resp;
    }

    if let Some((is_abs, requested)) = resolve_local_asset_path(uri_path) {
        if !is_allowed_media_ext(&requested) {
            return protocol_error(StatusCode::FORBIDDEN);
        }
        // Block unapproved UNC probes before calling canonicalize() to prevent SMB NTLM leaks.
        // Only allow UNC assets when the currently open document itself resides on the exact same UNC share.
        let is_unc =
            uri_path.starts_with("/__mdview_unc__/") || uri_path.starts_with("/__mdview_abs_unc__/");
        if is_unc {
            let unc_precheck_ok = {
                let st = state.lock().unwrap();
                let same_share = st.current_file().is_some_and(|cur| {
                    let cur_clean = strip_verbatim_prefix(cur);
                    let cur_str = cur_clean.to_string_lossy().to_ascii_lowercase();
                    let req_str = requested.to_string_lossy().to_ascii_lowercase();
                    cur_str.starts_with(r"\\")
                        && unc_share_prefix(&cur_str) == unc_share_prefix(&req_str)
                });
                if !same_share {
                    false
                } else if is_abs {
                    let req_key = normalize_abs_key(&requested);
                    st.active_tab().is_some_and(|tab| match &tab.content {
                        TabContent::Markdown(doc) => doc.allowed_abs_assets.contains(&req_key),
                        TabContent::Code(_) => false,
                        TabContent::Image(img) => img.allowed_abs_path.as_ref() == Some(&req_key),
                    })
                } else {
                    true
                }
            };
            if !unc_precheck_ok {
                return protocol_error(StatusCode::FORBIDDEN);
            }
        }
        // Authorize and open the same resolved file, including for links and junctions.
        let Ok(target_path) = std::fs::canonicalize(&requested) else {
            return protocol_error(StatusCode::NOT_FOUND);
        };
        if !is_allowed_media_ext(&target_path) {
            return protocol_error(StatusCode::FORBIDDEN);
        }
        let allowed = if is_abs {
            let key = normalize_abs_key(&target_path);
            let st = state.lock().unwrap();
            let check_key = |k: &PathBuf| {
                st.active_tab().is_some_and(|tab| match &tab.content {
                    TabContent::Markdown(doc) => doc.allowed_abs_assets.contains(k),
                    TabContent::Code(_) => false,
                    TabContent::Image(img) => img.allowed_abs_path.as_ref() == Some(k),
                })
            };
            check_key(&key)
                || (!is_unc && mapped_drive_target_matches_allowed(&requested, &target_path, check_key))
        } else {
            let current = state.lock().unwrap().current_file().cloned();
            is_safe_asset_path(&target_path, current.as_deref().and_then(Path::parent))
        };

        if allowed {
            let Ok(mut file) = std::fs::File::open(&target_path) else {
                return protocol_error(StatusCode::NOT_FOUND);
            };
            #[cfg(windows)]
            {
                if !opened_handle_matches_target(&file, &target_path) {
                    return protocol_error(StatusCode::FORBIDDEN);
                }
            }
            let Ok(meta) = file.metadata() else {
                return protocol_error(StatusCode::NOT_FOUND);
            };
            if !meta.is_file() || meta.len() > MAX_ASSET_BYTES {
                return protocol_error(StatusCode::PAYLOAD_TOO_LARGE);
            }
            // Bound the read itself, even if the file grows after metadata() returns.
            let mut bytes = vec![0; meta.len() as usize];
            if file.read_exact(&mut bytes).is_ok() {
                let mime = mime_guess::from_path(&target_path).first_or_octet_stream();
                return Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, mime.as_ref())
                    .header(header::CACHE_CONTROL, "no-store")
                    .body(Cow::Owned(bytes))
                    .unwrap();
            }
        }
    }
    protocol_error(StatusCode::NOT_FOUND)
}

#[cfg(windows)]
fn opened_handle_matches_target(file: &std::fs::File, expected_canonical: &Path) -> bool {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NAME_NORMALIZED, FILE_TYPE_DISK, GetFileType, GetFinalPathNameByHandleW,
    };

    let handle = file.as_raw_handle();
    if unsafe { GetFileType(handle) } != FILE_TYPE_DISK {
        return false;
    }
    let mut buf = vec![0u16; 1024];
    let mut len = unsafe {
        GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), buf.len() as u32, FILE_NAME_NORMALIZED)
    };
    if len == 0 {
        return false;
    }
    if len as usize >= buf.len() {
        buf.resize(len as usize + 1, 0);
        len = unsafe {
            GetFinalPathNameByHandleW(
                handle,
                buf.as_mut_ptr(),
                buf.len() as u32,
                FILE_NAME_NORMALIZED,
            )
        };
        if len == 0 || len as usize >= buf.len() {
            return false;
        }
    }
    let final_path = PathBuf::from(OsString::from_wide(&buf[..len as usize]));
    is_allowed_media_ext(&final_path)
        && markdown::resolved_abs_key(&final_path) == markdown::resolved_abs_key(expected_canonical)
}

fn unc_share_prefix(path_lower: &str) -> Option<&str> {
    let rest = path_lower.strip_prefix(r"\\")?;
    let mut slashes = rest.match_indices('\\');
    let (s1, _) = slashes.next()?;
    let end = match slashes.next() {
        Some((s2, _)) => 2 + s2,
        None => path_lower.len(),
    };
    (s1 > 0).then_some(&path_lower[..end])
}

fn protocol_error(status: StatusCode) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Cow::Borrowed(
            status.canonical_reason().unwrap_or("Error").as_bytes(),
        ))
        .unwrap()
}

fn is_app_origin(uri: &Uri) -> bool {
    // Compare the entire authority to exclude userinfo, ports and lookalike hosts.
    uri.scheme_str() == Some("http")
        && uri.authority().map(|a| a.as_str()) == Some("mdlocal.localhost")
}

fn handle_navigation(url: &str) -> bool {
    // User-initiated links go through the IPC policy. Never launch a blocked navigation.
    url == "about:blank" || url.split(['?', '#']).next() == Some(DOCUMENT_URL)
}

/// Convert a file's parent directory into a custom-protocol `<base href>` URL.
fn file_parent_base_href(file_path: &Path) -> Option<String> {
    let parent = file_path.parent()?;
    let cleaned = strip_verbatim_prefix(parent);
    let mut segments = Vec::new();
    let mut is_unc = false;

    for comp in cleaned.components() {
        match comp {
            Component::Prefix(prefix) => {
                let raw = prefix.as_os_str().to_string_lossy();
                if let Some(stripped) = raw.strip_prefix(r"\\") {
                    is_unc = true;
                    for part in stripped.split('\\').filter(|s| !s.is_empty()) {
                        segments.push(encode_segment(part));
                    }
                } else {
                    segments.push(encode_segment(&raw));
                }
            }
            Component::RootDir => {}
            Component::Normal(os) => {
                segments.push(encode_segment(&os.to_string_lossy()));
            }
            _ => {}
        }
    }

    let prefix = if is_unc {
        "__mdview_unc__"
    } else {
        "__mdview_file__"
    };
    if segments.is_empty() {
        None
    } else {
        Some(format!(
            "http://mdlocal.localhost/{}/{}/",
            prefix,
            segments.join("/")
        ))
    }
}

fn encode_segment(seg: &str) -> String {
    utf8_percent_encode(seg, NON_ALPHANUMERIC).to_string()
}

fn resolve_local_asset_path(uri_path: &str) -> Option<(bool, PathBuf)> {
    let (is_abs, is_unc, tail) = if let Some(rest) = uri_path.strip_prefix("/__mdview_file__/") {
        (false, false, rest)
    } else if let Some(rest) = uri_path.strip_prefix("/__mdview_unc__/") {
        (false, true, rest)
    } else if let Some(rest) = uri_path.strip_prefix("/__mdview_abs__/") {
        (true, false, rest)
    } else if let Some(rest) = uri_path.strip_prefix("/__mdview_abs_unc__/") {
        (true, true, rest)
    } else {
        return None;
    };

    let mut parts = Vec::new();
    for (i, encoded) in tail
        .strip_suffix('/')
        .unwrap_or(tail)
        .split('/')
        .enumerate()
    {
        let part = percent_decode_str(encoded).decode_utf8().ok()?;
        let drive = !is_unc
            && i == 0
            && part.len() == 2
            && part.as_bytes()[0].is_ascii_alphabetic()
            && part.ends_with(':');
        if part.is_empty()
            || matches!(part.as_ref(), "." | "..")
            || part.contains(['/', '\\', '\0', '?'])
            || (part.contains(':') && !drive)
            || (!is_unc && i == 0 && !drive)
        {
            return None;
        }
        parts.push(part);
    }

    let (mut path, rest) = if is_unc {
        let [server, share, rest @ ..] = parts.as_slice() else {
            return None;
        };
        (PathBuf::from(format!(r"\\{server}\{share}\")), rest)
    } else {
        (PathBuf::from(format!(r"{}\", parts.first()?)), &parts[1..])
    };
    for segment in rest {
        path.push(segment.as_ref());
    }
    path.is_absolute().then_some((is_abs, path))
}

fn is_allowed_media_ext(target: &Path) -> bool {
    let ext = target
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "avif" | "mp4" | "webm"
    )
}

fn is_safe_asset_path(target: &Path, current_dir: Option<&Path>) -> bool {
    if !is_allowed_media_ext(target) {
        return false;
    }

    let Some(base_dir) = current_dir else {
        return false;
    };

    let Ok(canon_target) = std::fs::canonicalize(target) else {
        return false;
    };
    let Ok(canon_base) = std::fs::canonicalize(base_dir) else {
        return false;
    };

    within_asset_root(&canon_target, &canon_base)
}

// Both paths must be canonical. Permit a sibling directory but never a drive or share root.
fn within_asset_root(target: &Path, base: &Path) -> bool {
    base.ancestors()
        .take(2)
        .any(|dir| dir.parent().is_some() && target.starts_with(dir))
}

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if s.get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case(r"\\?\UNC\"))
    {
        PathBuf::from(format!(r"\\{}", &s[8..]))
    } else if let Some(local) = s.strip_prefix(r"\\?\") {
        PathBuf::from(local)
    } else {
        path.to_path_buf()
    }
}

fn watch_active_tab(
    state: &Mutex<AppState>,
    proxy: &EventLoopProxy<UserEvent>,
) -> Option<FileWatchHandle> {
    let (tab_id, path) = {
        let st = state.lock().unwrap();
        let tab = st.active_tab()?;
        (tab.id, tab.file_path.clone()?)
    };
    start_watching(tab_id, path, proxy.clone())
}

/// Watch the directory to catch atomic saves as well as in-place writes.
fn start_watching(
    tab_id: u64,
    file_path: PathBuf,
    proxy: EventLoopProxy<UserEvent>,
) -> Option<FileWatchHandle> {
    let target_name = file_path.file_name()?.to_os_string();
    let (tx, rx) = mpsc::sync_channel(1);
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(event) = res else { return };
        if matches!(event.kind, EventKind::Modify(notify::event::ModifyKind::Metadata(_))) {
            return;
        }
        if matches!(
            event.kind,
            EventKind::Modify(_) | EventKind::Create(_) | EventKind::Any
        ) && event.paths.iter().any(|p| {
            p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(&target_name))
        }) {
            // A queued signal already guarantees a new quiet period after it is received.
            let _ = tx.try_send(());
        }
    })
    .ok()?;
    watcher
        .watch(file_path.parent()?, RecursiveMode::NonRecursive)
        .ok()?;

    // Dropping the watcher disconnects its sender and cancels a pending refresh.
    // Enforce a 1s maximum debounce window so continuously appended logs still refresh.
    std::thread::Builder::new()
        .name("mdview-debounce".into())
        .spawn(move || {
            const QUIET: Duration = Duration::from_millis(200);
            const MAX_WAIT: Duration = Duration::from_millis(1000);
            while rx.recv().is_ok() {
                let deadline = Instant::now() + MAX_WAIT;
                loop {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    match rx.recv_timeout(QUIET.min(remaining)) {
                        Ok(()) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                    }
                }
                if proxy
                    .send_event(UserEvent::ReloadFile {
                        tab_id: Some(tab_id),
                        path: Some(file_path.clone()),
                        preserve_scroll: true,
                        manual: false,
                        retry_count: 0,
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .ok()?;
    Some(FileWatchHandle { _watcher: watcher })
}

const STARTUP_REVEAL_FALLBACK_MS: u64 = 2500;

fn initial_webview_background_rgba(system_dark: bool) -> (u8, u8, u8, u8) {
    if system_dark {
        (17, 19, 23, 255) // #111317 dark --bg
    } else {
        (255, 255, 255, 255) // #ffffff light --bg
    }
}

#[cfg(windows)]
fn system_prefers_dark_mode() -> bool {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW,
    };

    let subkey: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
        .encode_utf16()
        .chain([0])
        .collect();
    let value_name: Vec<u16> = "AppsUseLightTheme".encode_utf16().chain([0]).collect();
    let mut data: u32 = 1;
    let mut data_size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value_name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut data_size,
        )
    };
    status == ERROR_SUCCESS && data == 0
}

#[cfg(not(windows))]
fn system_prefers_dark_mode() -> bool {
    false
}

fn reveal_startup_window(
    window: &Window,
    window_revealed: &mut bool,
    start_maximized: bool,
    last_normal_bounds: &mut Option<config::WindowBounds>,
    minimized: &AtomicBool,
    webview: Option<&wry::WebView>,
) {
    if *window_revealed {
        return;
    }
    *window_revealed = true;
    if start_maximized {
        window.set_maximized(true);
        if !window.is_visible() {
            window.set_visible(true);
        }
    } else {
        window.set_visible(true);
        if let Some(b) = win_snap::capture_normal_bounds(window) {
            *last_normal_bounds = Some(b);
        }
    }
    window.set_focus();
    minimized.store(window.is_minimized(), Ordering::Relaxed);
    if let Some(wv) = webview {
        let maxed = window.is_maximized();
        let _ = wv.evaluate_script(&format!(
            "window.__mdviewSetMaximized && window.__mdviewSetMaximized({maxed});"
        ));
    }
}

#[cfg(windows)]
fn apply_windows_frameless_chrome(window: &Window, system_dark: bool) {
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Controls::MARGINS;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        ICON_BIG, ICON_SMALL, LoadIconW, SendMessageW, WM_SETICON,
    };

    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWCP_ROUND: u32 = 2;

    let hwnd = window.hwnd() as *mut core::ffi::c_void;
    unsafe {
        let dark_mode: i32 = if system_dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_mode as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        // Keep native Windows 11 rounded corners and subtle drop shadow on frameless window
        let pref: u32 = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&pref as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let margins = MARGINS {
            cxLeftWidth: 1,
            cxRightWidth: 1,
            cyTopHeight: 1,
            cyBottomHeight: 1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        // Apply embedded resource icon (#1) to window & taskbar
        let hinst = GetModuleHandleW(std::ptr::null());
        let hicon = LoadIconW(hinst, 1usize as *const u16);
        if !hicon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, hicon as isize);
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, hicon as isize);
        }
    }
}

#[cfg(not(windows))]
fn apply_windows_frameless_chrome(_window: &Window, _system_dark: bool) {}

fn start_native_resize(window: &Window, dir: &str) {
    let direction = match dir {
        "n" => ResizeDirection::North,
        "s" => ResizeDirection::South,
        "e" => ResizeDirection::East,
        "w" => ResizeDirection::West,
        "ne" => ResizeDirection::NorthEast,
        "nw" => ResizeDirection::NorthWest,
        "se" => ResizeDirection::SouthEast,
        "sw" => ResizeDirection::SouthWest,
        _ => return,
    };
    let _ = window.drag_resize_window(direction);
}

#[cfg(windows)]
fn show_webview_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

    let title: Vec<u16> = "mdview".encode_utf16().chain([0]).collect();
    let text: Vec<u16> = message.encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
fn show_webview_error(message: &str) {
    eprintln!("{message}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn dummy_doc(name: &str) -> RenderedDoc {
        RenderedDoc {
            title: name.to_owned(),
            path_display: format!(r"C:\docs\{name}"),
            encoding: "UTF-8".to_owned(),
            body_html: format!("<p>{name}</p>"),
            toc: Vec::new(),
            line_count: 1,
            byte_size: name.len(),
            allowed_abs_assets: HashSet::new(),
        }
    }

    #[test]
    fn cli_preserves_paths_and_only_uninstalls_in_first_position() {
        let args = [
            "a.md",
            "--fragment",
            "--uninstall",
            "missing.txt",
            "--uninstall",
        ];
        assert_eq!(
            parse_cli_args(args.map(OsString::from)),
            CliArgs::Open {
                files: vec![PathBuf::from("a.md"), PathBuf::from("missing.txt")],
                fragment: Some("--uninstall".into()),
                new_window: false,
            }
        );
        assert_eq!(
            parse_cli_args(["--new-window", "a.md"].map(OsString::from)),
            CliArgs::Open {
                files: vec![PathBuf::from("a.md")],
                fragment: None,
                new_window: true,
            }
        );
        assert_eq!(
            parse_cli_args(["--UNINSTALL", "/S"].map(OsString::from)),
            CliArgs::Uninstall { quiet: true }
        );
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            let path = OsString::from_wide(&[0xd800, 46, 109, 100]);
            assert_eq!(
                parse_cli_args([path.clone()]),
                CliArgs::Open {
                    files: vec![PathBuf::from(path)],
                    fragment: None,
                    new_window: false,
                }
            );
        }
    }

    #[test]
    fn webview_requires_exact_origin_and_document() {
        assert!(is_app_origin(&DOCUMENT_URL.parse().unwrap()));
        assert!(handle_navigation("about:blank"));
        for suffix in ["", "?v=1", "#section", "?v=1#section"] {
            assert!(handle_navigation(&format!("{DOCUMENT_URL}{suffix}")));
        }
        for url in [
            "https://mdlocal.localhost/__mdview_doc__",
            "http://mdlocal.localhost.evil.example/__mdview_doc__",
            "http://mdlocal.localhost:1234/__mdview_doc__",
            "http://user@mdlocal.localhost/__mdview_doc__",
        ] {
            assert!(!is_app_origin(&url.parse().unwrap()));
            assert!(!handle_navigation(url));
        }
        for suffix in ["/extra", "evil", "%2Fextra"] {
            assert!(!handle_navigation(&format!("{DOCUMENT_URL}{suffix}")));
        }
    }

    #[test]
    fn picker_covers_all_viewer_extensions() {
        let filter = open_file_extensions();
        for ext in markdown::TEXT_CODE_EXTENSIONS {
            assert!(filter.contains(ext), "{ext}");
        }
        for ext in [
            "md", "svg", "pyi", "cc", "kts", "proto", "graphql", "gql", "psm1",
        ] {
            assert!(filter.contains(&ext), "{ext}");
        }
        for ext in filter {
            let path = PathBuf::from(format!("File.{}", ext.to_ascii_uppercase()));
            assert!(is_markdown_ext(&path) || is_image_ext(&path) || is_text_code_ext(&path));
        }
    }

    #[test]
    fn directory_links_bypass_file_extension_checks_only_for_directories() {
        let dir = std::env::temp_dir().join(format!("mdview-dirs-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let root = dir.ancestors().last().unwrap();
        assert!(resolve_external_target(root).unwrap().1);
        for name in ["scripts.js", "docs.py"] {
            let path = dir.join(name);
            std::fs::create_dir(&path).unwrap();
            assert!(resolve_external_target(&path).unwrap().1);
            std::fs::remove_dir(&path).unwrap();
            std::fs::write(&path, "").unwrap();
            assert!(resolve_external_target(&path).is_err());
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn rejects_invalid_asset_segments_and_shell_targets() {
        for path in [
            "/__mdview_file__/relative/asset.png",
            "/__mdview_file__/bad%3A/asset.png",
            "/__mdview_unc__/%3F/UNC/server/share/asset.png",
            "/__mdview_abs_unc__/C%3A/share/asset.png",
        ] {
            assert!(resolve_local_asset_path(path).is_none(), "{path}");
        }
        for part in ["%ff", ".", "%2e%2e", "a%2fb", "a%5cb", "%00", "a:b", "D%3A"] {
            let path = format!("/__mdview_abs__/C%3A/docs/{part}/photo.png");
            assert!(resolve_local_asset_path(&path).is_none(), "{path}");
        }
        for name in [
            "file.ExE",
            "doc.md.sCr. ",
            "test.lnk",
            "open.hta",
            "a.reg",
            "x.cmd",
            "app.jar",
            "tool.pyz",
            "help.chm",
            "disk.vhdx",
            "sheet.xlsm",
            "remote.rdp",
        ] {
            assert!(is_dangerous_file(Path::new(name)), "{name}");
        }
        for name in ["doc.md", "photo.jpg", "link.lnk.txt", "notes.pdf"] {
            assert!(!is_dangerous_file(Path::new(name)), "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn asset_roots_stop_at_one_parent_and_exclude_drive_and_share_roots() {
        let docs = Path::new(r"C:\projects\demo\docs");
        assert!(within_asset_root(
            Path::new(r"C:\projects\demo\docs\one.png"),
            docs
        ));
        assert!(within_asset_root(
            Path::new(r"C:\projects\demo\assets\two.png"),
            docs
        ));
        assert!(!within_asset_root(
            Path::new(r"C:\projects\other\three.png"),
            docs
        ));
        assert!(!within_asset_root(
            Path::new(r"C:\elsewhere\img.png"),
            Path::new(r"C:\docs")
        ));
        assert!(!within_asset_root(
            Path::new(r"C:\img.png"),
            Path::new(r"C:\")
        ));
        assert!(!within_asset_root(
            Path::new(r"\\server\share\other\img.png"),
            Path::new(r"\\server\share\docs"),
        ));
        for (root, target) in [
            (r"C:\", r"C:\elsewhere\img.png"),
            (r"\\server\share\", r"\\server\share\elsewhere\img.png"),
        ] {
            let ctx = ImageAuthContext {
                doc_dir: None,
                doc_dir_canon: Some(PathBuf::from(root)),
                doc_unc_share: Some(r"\\server\share".to_owned()),
                allowed_keys: HashSet::new(),
            };
            assert!(!ctx.allows_canonical(Path::new(target), Path::new(target)));
        }
    }

    #[test]
    fn verbatim_unc_prefix_is_case_insensitive() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\uNc\Host\Share\Notes.md")),
            PathBuf::from(r"\\Host\Share\Notes.md")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\C:\Notes.md")),
            PathBuf::from(r"C:\Notes.md")
        );
    }

    #[cfg(windows)]
    #[test]
    fn unc_path_decodes_once_and_fragment_reaches_viewer_intact() {
        let (path, fragment) = parse_mdlocal_target(
            "http://mdlocal.localhost/__mdview_unc__/server/share/a%20b.md?v=1#%2520",
        )
        .unwrap();
        assert_eq!(path, PathBuf::from(r"\\server\share\a b.md"));
        assert_eq!(fragment.as_deref(), Some("%2520"));
    }

    #[test]
    fn watch_requires_both_the_active_tab_and_its_current_file() {
        let mut st = AppState::new();
        let a = PathBuf::from("first.md");
        let b = PathBuf::from("second.md");
        st.open_in_tab(a.clone(), dummy_doc("first.md"), None, true, false, 0.0);
        let id = Some(st.active_tab().unwrap().id);
        assert!(st.matches_watch(id, Some(&a)));
        st.open_in_tab(b.clone(), dummy_doc("second.md"), None, false, true, 50.0);
        assert!(!st.matches_watch(id, Some(&a)));
        assert!(st.matches_watch(id, Some(&b)));
        st.open_in_tab(b.clone(), dummy_doc("second.md"), None, true, false, 0.0);
        assert!(!st.matches_watch(id, Some(&b)));
        assert!(!st.matches_watch(None, None));
    }

    #[test]
    fn batch_keeps_order_and_existing_history_while_reporting_failures() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut st = AppState::new();
        st.open_in_tab("a.md".into(), dummy_doc("a.md"), None, true, false, 0.0);
        st.open_in_tab("b.md".into(), dummy_doc("b.md"), None, false, true, 25.0);
        let (opened, toast) = st.open_batch(
            vec![
                root.join("missing-test-file.md"),
                root.join("Cargo.toml"),
                root.join("src/config.rs"),
            ],
            240.0,
            None,
            None,
        );
        assert!(opened);
        assert!(toast.unwrap().contains("missing-test-file.md"));
        assert_eq!(st.active_tab, Some(1));
        assert_eq!(st.tabs[0].title(), "b.md");
        assert_eq!(st.tabs[0].scroll_y, 240.0);
        assert_eq!(st.tabs[0].back_stack[0].path, PathBuf::from("a.md"));
        assert_eq!(st.tabs[1].title(), "Cargo.toml");
        assert_eq!(st.tabs[2].title(), "config.rs");
    }

    #[test]
    fn document_uses_startup_fragment_and_error_only_once() {
        let mut st = AppState::new();
        st.open_in_tab("a.md".into(), dummy_doc("a.md"), None, true, false, 0.0);
        st.initial_fragment = Some("first-fragment".into());
        st.initial_toast = Some("startup-failure".into());
        let state = Arc::new(Mutex::new(st));
        assert_eq!(
            handle_custom_protocol(&state, "/", false).status(),
            StatusCode::NOT_FOUND
        );
        for first in [true, false] {
            let response = handle_custom_protocol(&state, "/__mdview_doc__", false);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            let html = std::str::from_utf8(response.body()).unwrap();
            assert_eq!(html.contains("first-fragment"), first);
            assert_eq!(html.contains("startup-failure"), first);
        }
    }

    #[test]
    fn recent_opens_recheck_navigation_and_source_at_every_dispatch() {
        let state = Mutex::new(AppState::new());
        let origin = None;
        let requests = [
            UserEvent::OpenRecentResolved {
                path: "recent.md".into(),
                source_tab_id: origin,
                generation: 42,
                exists: true,
                confirmed_missing: false,
                remote_root_reachable: true,
            },
            UserEvent::OpenFile {
                recent_generation: Some(42),
                source_tab_id: origin,
                path: "recent.md".into(),
                new_tab: false,
                push_history: true,
                current_scroll_y: 0.0,
                fragment: None,
            },
            UserEvent::OpenCode {
                recent_generation: Some(42),
                source_tab_id: origin,
                path: "recent.py".into(),
                current_scroll_y: 0.0,
            },
            UserEvent::OpenImage {
                recent_generation: Some(42),
                source_tab_id: origin,
                request: ImageRequest::single("recent.png".into()),
                current_scroll_y: 0.0,
                trusted: true,
                from_document: false,
            },
        ];
        for request in &requests {
            assert!(!request.stale_recent_open(42, &state));
            assert!(request.stale_recent_open(43, &state));
        }
        state.lock().unwrap().open_in_tab(
            "other.md".into(),
            dummy_doc("other.md"),
            None,
            true,
            false,
            0.0,
        );
        for request in &requests {
            assert!(request.stale_recent_open(42, &state));
        }
        let in_tab = UserEvent::OpenFile {
            recent_generation: Some(42),
            source_tab_id: Some(1),
            path: "recent.md".into(),
            new_tab: false,
            push_history: true,
            current_scroll_y: 0.0,
            fragment: None,
        };
        assert!(!in_tab.stale_recent_open(42, &state));
        assert!(in_tab.stale_recent_open(43, &state));
    }

    #[test]
    fn offline_reopen_goes_below_local_tabs_and_preserves_scroll() {
        let mut st = AppState::new();
        let offline = PathBuf::from(r"\\offline\share\doc.md");
        for name in ["old.md", "new.md"] {
            st.closed_tabs.push(ClosedTab {
                path: name.into(),
                scroll_y: 0.0,
                fragment: None,
            });
        }
        st.restore_closed_tab(
            ClosedTab {
                path: offline.clone(),
                scroll_y: 45.0,
                fragment: None,
            },
            true,
        );
        assert_eq!(st.closed_tabs.pop().unwrap().path, Path::new("new.md"));
        assert_eq!(st.closed_tabs.pop().unwrap().path, Path::new("old.md"));
        let last = st.closed_tabs.pop().unwrap();
        assert_eq!(last.path, offline);
        assert_eq!(last.scroll_y, 45.0);
        for i in 0..20 {
            st.restore_closed_tab(
                ClosedTab {
                    path: format!("{i}.md").into(),
                    scroll_y: 0.0,
                    fragment: None,
                },
                false,
            );
        }
        assert_eq!(st.closed_tabs.len(), 16);
        assert_eq!(st.closed_tabs.pop().unwrap().path, Path::new("19.md"));
    }

    #[cfg(windows)]
    #[test]
    fn history_skips_unreadable_oversize_and_directory_entries_and_handles_exhaustion() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!("mdview-history-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let big = root.join("huge.md");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(markdown::TEXT_FILE_MAX_BYTES as u64 + 1)
            .unwrap();
        let locked = root.join("locked.md");
        let handle = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&locked)
            .unwrap();
        let valid = root.join("valid.md");
        std::fs::write(&valid, "# ok").unwrap();
        let entry = |path: &Path| HistoryEntry {
            path: path.to_owned(),
            scroll_y: 123.0,
            fragment: None,
        };
        for forward in [false, true] {
            let mut st = AppState::new();
            st.open_in_tab(
                "start.md".into(),
                dummy_doc("start.md"),
                None,
                true,
                false,
                0.0,
            );
            let tab = st.active_tab_mut().unwrap();
            let from = if forward {
                &mut tab.forward_stack
            } else {
                &mut tab.back_stack
            };
            from.extend([
                entry(&big),
                entry(&valid),
                entry(&locked),
                entry(&root),
                entry(&big),
            ]);
            let state = Mutex::new(st);
            let arrived = navigate_history(&state, forward, 456.0, None).unwrap();
            assert!(arrived.toast.unwrap().contains("locked.md"));
            assert!(arrived.can_back && arrived.can_forward);
            assert_eq!(arrived.scroll_y, Some(123.0));
            let exhausted = navigate_history(&state, forward, 12.0, None).unwrap();
            assert!(exhausted.toast.unwrap().contains("huge.md"));
            assert_eq!(exhausted.can_forward, !forward);
            assert_eq!(exhausted.can_back, forward);
            assert_eq!(exhausted.scroll_y, Some(12.0));
            assert!(navigate_history(&state, forward, 12.0, None).is_none());
            let st = state.lock().unwrap();
            assert_eq!(st.current_file(), Some(&valid));
            let tab = st.active_tab().unwrap();
            let to = if forward {
                &tab.back_stack
            } else {
                &tab.forward_stack
            };
            assert_eq!(to.len(), 1);
            assert_eq!(to[0].scroll_y, 456.0);
        }
        drop(handle);
        for path in [locked, big, valid] {
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn history_skips_missing_entries_in_each_direction() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut st = AppState::new();
        let a = root.join("Cargo.toml");
        let b = root.join("src/config.rs");
        let missing = root.join("missing-test-file.md");
        st.open_in_tab(a.clone(), dummy_doc("a.md"), None, true, false, 0.0);
        st.open_in_tab(
            missing.clone(),
            dummy_doc("missing.md"),
            None,
            false,
            true,
            42.0,
        );
        st.open_in_tab(b.clone(), dummy_doc("b.md"), None, false, true, 0.0);
        let state = Mutex::new(st);
        let back = navigate_history(&state, false, 100.0, None).unwrap();
        assert!(back.toast.is_some() && !back.can_back && back.can_forward);
        assert_eq!(back.scroll_y, Some(42.0));
        assert_eq!(state.lock().unwrap().current_file(), Some(&a));
        state
            .lock()
            .unwrap()
            .active_tab_mut()
            .unwrap()
            .forward_stack
            .push(HistoryEntry {
                path: missing,
                scroll_y: 0.0,
                fragment: None,
            });
        let next = navigate_history(&state, true, 15.0, None).unwrap();
        assert!(next.toast.is_some() && next.can_back && !next.can_forward);
        assert_eq!(next.scroll_y, Some(100.0));
        assert_eq!(state.lock().unwrap().current_file(), Some(&b));
    }

    #[test]
    fn test_base_href_and_asset_roundtrip() {
        let p = Path::new(r"C:\Users\alice\문서 폴더\guide.md");
        let base = file_parent_base_href(p).expect("base href");
        assert!(base.starts_with("http://mdlocal.localhost/__mdview_file__/"));
        let asset_url = format!("{}images/%ED%95%9C%EA%B8%80.png", base);
        let uri_path = asset_url.strip_prefix("http://mdlocal.localhost").unwrap();
        let (is_abs, resolved) = resolve_local_asset_path(uri_path).expect("resolved");
        assert!(!is_abs);
        assert_eq!(
            resolved,
            PathBuf::from(r"C:\Users\alice\문서 폴더\images\한글.png")
        );
    }

    #[test]
    fn detached_tabs_skip_reopen_history_and_active_views_skip_recents() {
        let mut st = AppState::new();
        st.config.recent_files = vec![r"\\server\share\recent.md".to_owned()];
        assert_eq!(
            st.build_view_payload(None, None, None).recent_files.len(),
            1
        );
        for name in ["a.md", "b.md"] {
            st.open_in_tab(PathBuf::from(name), dummy_doc(name), None, true, false, 0.0);
        }
        assert!(
            st.build_view_payload(None, None, None)
                .recent_files
                .is_empty()
        );
        assert_eq!(st.close_tab_at(1, true), (true, Some(0)));
        assert!(st.closed_tabs.is_empty());
        assert_eq!(st.close_tab_at(0, false), (true, None));
        assert_eq!(st.closed_tabs.len(), 1);
    }

    #[test]
    fn test_tab_history_and_close_semantics() {
        let mut st = AppState::new();
        let p1 = PathBuf::from(r"C:\docs\a.md");
        let p2 = PathBuf::from(r"C:\docs\b.md");
        let p3 = PathBuf::from(r"C:\docs\c.md");

        st.open_in_tab(p1.clone(), dummy_doc("a.md"), None, true, false, 0.0);
        assert_eq!(st.tabs.len(), 1);
        assert_eq!(st.active_tab, Some(0));

        // Navigate in same tab -> pushes a.md with scroll 420.0 onto back_stack
        st.open_in_tab(p2.clone(), dummy_doc("b.md"), None, false, true, 420.0);
        assert_eq!(st.tabs.len(), 1);
        assert_eq!(st.active_tab().unwrap().back_stack.len(), 1);
        assert_eq!(st.active_tab().unwrap().back_stack[0].path, p1);
        assert_eq!(st.active_tab().unwrap().back_stack[0].scroll_y, 420.0);

        // Open c.md in a new tab -> saves b.md scroll 150.0, activates tab 1
        st.open_in_tab(p3.clone(), dummy_doc("c.md"), None, true, true, 150.0);
        assert_eq!(st.tabs.len(), 2);
        assert_eq!(st.active_tab, Some(1));
        assert_eq!(st.tabs[0].scroll_y, 150.0);
        assert_eq!(st.find_tab_by_path(&p3), Some(1));

        // Close active tab 1 -> returns to tab 0 (original)
        let (changed, next) = st.close_tab_at(1, false);
        assert!(changed);
        assert_eq!(next, Some(0));
        assert_eq!(st.tabs.len(), 1);
        assert_eq!(st.tabs[0].file_path, Some(p2));

        // Add another tab, switch to tab 0, close background tab 1 -> active unchanged
        st.open_in_tab(p3.clone(), dummy_doc("c.md"), None, true, true, 10.0);
        st.active_tab = Some(0);
        let (changed2, next2) = st.close_tab_at(1, false);
        assert!(!changed2);
        assert_eq!(next2, Some(0));

        // Image tab always opens as a new tab and dedups by path
        let img_path = PathBuf::from(r"C:\docs\shot.png");
        let img_doc = ImageDoc {
            title: "shot.png".to_owned(),
            path_display: r"C:\docs\shot.png".to_owned(),
            src_url: "http://mdlocal.localhost/__mdview_abs__/C%3A/docs/shot.png".to_owned(),
            meta: "PNG · 10.0 KB".to_owned(),
            allowed_abs_path: Some(normalize_abs_key(&img_path)),
            doc_unc_share: None,
            is_local: true,
            gallery: Arc::default(),
            gallery_index: 0,
        };
        st.open_image_in_new_tab(Some(img_path.clone()), None, img_doc, None, 33.0, None, None);
        assert_eq!(st.tabs.len(), 2);
        assert_eq!(st.active_tab, Some(1));
        assert_eq!(st.find_tab_by_path(&img_path), Some(1));

        // Close other tabs keeps only active image tab & records closed tab for Ctrl+Shift+T
        let keep_id = st.tabs[1].id;
        assert!(st.close_other_tabs(keep_id));
        assert_eq!(st.tabs.len(), 1);
        assert!(!st.closed_tabs.is_empty());
    }

    #[test]
    fn reorder_tab_preserves_active_tab_and_order() {
        let mut st = AppState::new();
        let dummy = |name: &str| markdown::RenderedDoc {
            title: name.to_owned(),
            path_display: format!(r"C:\docs\{name}"),
            body_html: String::new(),
            toc: Vec::new(),
            encoding: "UTF-8".to_owned(),
            line_count: 10,
            byte_size: 120,
            allowed_abs_assets: HashSet::new(),
        };
        let p1 = PathBuf::from(r"C:\docs\1.md");
        let p2 = PathBuf::from(r"C:\docs\2.md");
        let p3 = PathBuf::from(r"C:\docs\3.md");
        st.open_in_tab(p1, dummy("1.md"), None, true, true, 0.0);
        st.open_in_tab(p2, dummy("2.md"), None, true, true, 0.0);
        st.open_in_tab(p3, dummy("3.md"), None, true, true, 0.0);
        let id1 = st.tabs[0].id;
        let id2 = st.tabs[1].id;
        let id3 = st.tabs[2].id;
        st.active_tab = Some(1); // 2.md active

        // Move 3.md to front -> [3, 1, 2], active stays on 2.md (index 2)
        assert!(st.reorder_tab(id3, 0));
        assert_eq!(st.tabs.iter().map(|t| t.id).collect::<Vec<_>>(), vec![id3, id1, id2]);
        assert_eq!(st.active_tab, Some(2));

        // Move active 2.md to index 1 -> [3, 2, 1], active follows to index 1
        assert!(st.reorder_tab(id2, 1));
        assert_eq!(st.tabs.iter().map(|t| t.id).collect::<Vec<_>>(), vec![id3, id2, id1]);
        assert_eq!(st.active_tab, Some(1));

        // Out-of-bounds target clamps cleanly to end
        assert!(st.reorder_tab(id3, 99));
        assert_eq!(st.tabs.iter().map(|t| t.id).collect::<Vec<_>>(), vec![id2, id1, id3]);
        assert_eq!(st.active_tab, Some(0));

        // TabSummary carries formatted doc meta
        let summaries = st.tab_summaries();
        assert_eq!(
            summaries
                .iter()
                .map(|t| (t.id, t.active))
                .collect::<Vec<_>>(),
            [(id2, true), (id1, false), (id3, false)]
        );
        assert!(summaries[0].meta.contains("UTF-8"));
        assert!(summaries[0].meta.contains("10 lines"));
    }

    #[test]
    fn vendor_assets_decompress_cleanly_without_content_encoding() {
        for path in [
            "/__mdview_vendor__/mermaid.min.js",
            "/__mdview_vendor__/katex.min.js",
            "/__mdview_vendor__/katex.min.css",
            "/__mdview_vendor__/fonts/KaTeX_Main-Regular.woff2",
        ] {
            let resp = vendor::serve_vendor_asset(path).expect(path);
            assert_eq!(resp.status(), StatusCode::OK);
            assert!(resp.headers().get(header::CONTENT_ENCODING).is_none());
            assert!(!resp.body().is_empty());
        }
    }

    #[test]
    fn gallery_ipc_omits_large_urls_on_cached_steps_and_recovers_a_cache_miss() {
        let urls = vec![
            "https://example.com/a.png".to_owned(),
            "https://example.com/b.png".to_owned(),
            format!("data:image/png;base64,{}", "A".repeat(200_000)),
        ];
        let state = Mutex::new(AppState::new());
        let initial = display_image(
            &state,
            serde_json::json!({
                "src": urls[0], "image_gallery": urls, "image_gallery_index": 0,
            }),
            8,
        );
        assert_eq!(initial.image.unwrap().image_gallery.as_ref(), Some(&urls));
        let step = serde_json::json!({
            "replace_active": true, "image_gallery_index": 1, "step_dir": 1, "gallery_id": 8,
        });
        let request = ImageRequest::from_ipc(step.clone()).unwrap();
        assert!(request.src.is_none() && request.image_gallery.is_empty());
        assert!(matches!(
            open_image(&state, request, false, false, Some(100), 0.0, 9).unwrap(),
            ImageOpen::Stale
        ));
        let payload = display_image(&state, step.clone(), 9);
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["image"]["src_url"], urls[1]);
        assert_eq!(json["image"]["image_gallery_index"], 1);
        assert_eq!(json["image"]["gallery_id"], 8);
        assert!(json["image"].get("image_gallery").is_none());
        assert!(json.to_string().len() < 10_000);
        {
            let mut st = state.lock().unwrap();
            let TabContent::Image(img) = &mut st.active_tab_mut().unwrap().content else {
                panic!()
            };
            img.gallery = Arc::default();
        }
        let mut reverse = serde_json::json!({
            "replace_tab": true, "image_gallery_index": 0, "step_dir": -1, "gallery_id": 8,
        });
        let request = ImageRequest::from_ipc(reverse.clone()).unwrap();
        assert!(matches!(
            open_image(&state, request, false, false, Some(1), 0.0, 10).unwrap(),
            ImageOpen::CacheMiss {
                tab_id: 1,
                gallery_id: 8,
                index: 0,
                dir: -1
            }
        ));
        reverse["image_gallery"] = serde_json::json!(urls);
        reverse["src"] = serde_json::json!(urls[0]);
        let reseeded = display_image(&state, reverse, 11).image.unwrap();
        assert_eq!(reseeded.src_url, urls[0]);
        assert_eq!(reseeded.gallery_id, 11);
        assert_eq!(reseeded.image_gallery.as_ref(), Some(&urls));
        let stale = display_image(&state, step, 12).image.unwrap();
        assert_eq!(stale.src_url, urls[0]);
        assert_eq!(stale.gallery_id, 11);
        assert!(
            ImageRequest::from_ipc(serde_json::json!({
                "replace_active": true, "image_gallery_index": 0, "step_dir": 0,
            }))
            .is_none()
        );
        assert!(ImageRequest::from_ipc(serde_json::json!({"image_gallery_index": 1})).is_none());
    }

    #[test]
    fn gallery_fallback_filters_invalid_targets_and_rejects_malformed_steps() {
        for payload in [
            serde_json::json!({"image_gallery_index": 1, "step_dir": 1}),
            serde_json::json!({"replace_active": true, "step_dir": -1}),
            serde_json::json!({"replace_active": true, "step_dir": 1, "image_gallery_index": 500}),
            serde_json::json!({
                "replace_active": true, "step_dir": 1, "image_gallery_index": 2,
                "image_gallery": ["https://example.com/a.png"],
            }),
        ] {
            assert!(ImageRequest::from_ipc(payload).is_none());
        }

        let state = Mutex::new(AppState::new());
        let a = "https://example.com/a.png";
        let b = "https://example.com/b.png";
        display_image(&state, serde_json::json!({ "src": a }), 1);
        let fallback = display_image(
            &state,
            serde_json::json!({
                "replace_active": true, "image_gallery_index": 1, "step_dir": 1,
                "src": "data:text/plain,invalid",
                "image_gallery": [
                    a, "data:text/plain,invalid",
                    "http://mdlocal.localhost/__mdview_abs__/C%3A/tool.exe", b
                ],
            }),
            2,
        );
        let img = fallback.image.unwrap();
        assert_eq!(img.src_url, b);
        assert_eq!(img.image_gallery_index, 1);
        assert_eq!(img.image_gallery.unwrap(), [a, b]);
    }

    fn display_image(
        state: &Mutex<AppState>,
        payload: serde_json::Value,
        id: u64,
    ) -> ViewStatePayload {
        let request = ImageRequest::from_ipc(payload).unwrap();
        let from_document = !request.replace_tab;
        let source = state.lock().unwrap().active_tab().map(|t| t.id);
        let result = open_image(state, request, false, from_document, source, 0.0, id).unwrap();
        let ImageOpen::Display(view) = result else {
            panic!("expected an image render")
        };
        *view
    }

    #[cfg(windows)]
    fn local_gallery_fixture(name: &str) -> (PathBuf, Mutex<AppState>) {
        let dir = std::env::temp_dir().join(format!("mdview-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut st = AppState::new();
        st.open_in_tab(
            dir.join("doc.md"),
            dummy_doc("doc.md"),
            None,
            true,
            false,
            0.0,
        );
        (dir, Mutex::new(st))
    }

    #[cfg(windows)]
    #[test]
    fn gallery_skips_deleted_locked_and_oversize_files_in_both_directions_and_at_edges() {
        use std::os::windows::fs::OpenOptionsExt;
        let (dir, state) = local_gallery_fixture("gallery");
        let files = ["a", "b", "c", "d", "e", "f", "g"].map(|name| dir.join(format!("{name}.svg")));
        let urls = files.each_ref().map(|path| {
            std::fs::write(path, "<svg/>").unwrap();
            path_to_abs_protocol_url(path).unwrap()
        });
        let first = display_image(
            &state,
            serde_json::json!({
                "src": urls[0], "image_gallery": urls, "image_gallery_index": 0,
            }),
            10,
        );
        assert_eq!(first.image.unwrap().image_gallery.unwrap().len(), 7);
        let step = |index: usize, dir: isize| {
            display_image(
                &state,
                serde_json::json!({
                    "replace_active": true, "gallery_id": 10, "image_gallery_index": index, "step_dir": dir,
                }),
                11,
            )
        };
        std::fs::remove_file(&files[1]).unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&files[2])
            .unwrap();
        let next = step(1, 1);
        assert!(next.toast.is_some());
        let image = next.image.unwrap();
        assert_eq!(image.src_url, urls[3]);
        assert_eq!(image.image_gallery_index, 1);
        assert_eq!(
            image.image_gallery.unwrap(),
            [0, 3, 4, 5, 6].map(|i| urls[i].clone())
        );
        drop(lock);
        let auth = ImageAuthContext::from_state_without_dir_canon(&state.lock().unwrap());
        assert!(!auth.allowed_keys.contains(&normalize_abs_key(&files[2])));
        for i in 2..=4 {
            let image = step(i, 1).image.unwrap();
            assert_eq!(image.src_url, urls[i + 2]);
            assert!(image.image_gallery.is_none());
        }
        std::fs::File::create(&files[4])
            .unwrap()
            .set_len(MAX_ASSET_BYTES + 1)
            .unwrap();
        std::fs::remove_file(&files[5]).unwrap();
        let prev = step(3, -1).image.unwrap();
        assert_eq!(prev.src_url, urls[3]);
        assert_eq!(prev.image_gallery_index, 1);
        assert_eq!(
            prev.image_gallery.unwrap(),
            [0, 3, 6].map(|i| urls[i].clone())
        );
        std::fs::remove_file(&files[6]).unwrap();
        let end = step(2, 1).image.unwrap();
        assert_eq!(end.src_url, urls[3]);
        assert_eq!(end.image_gallery_index, 1);
        assert_eq!(
            end.image_gallery.unwrap(),
            [urls[0].clone(), urls[3].clone()]
        );
        std::fs::remove_file(&files[0]).unwrap();
        let start = step(0, -1).image.unwrap();
        assert_eq!(start.src_url, urls[3]);
        assert_eq!(start.image_gallery_index, 0);
        assert_eq!(start.image_gallery.unwrap(), [urls[3].clone()]);
        assert_eq!(state.lock().unwrap().tabs.len(), 2);
        for i in [2, 3, 4] {
            std::fs::remove_file(&files[i]).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn svg_view_is_part_of_tab_identity_and_survives_gallery_and_reload() {
        let (dir, state) = local_gallery_fixture("svg");
        let path = dir.join("sprite#file.svg");
        std::fs::write(&path, "<svg/>").unwrap();
        let base = path_to_abs_protocol_url(&path).unwrap();
        let views = [format!("{base}#view1"), format!("{base}#view2%3A%2B")];
        let open = |index: usize| {
            display_image(
                &state,
                serde_json::json!({
                    "src": views[index], "image_gallery": views, "image_gallery_index": index,
                }),
                20 + index as u64,
            )
        };
        let first = open(0);
        let second = open(1);
        assert_ne!(first.active_tab_id, second.active_tab_id);
        assert_eq!(first.image.unwrap().src_url, views[0]);
        assert_eq!(second.image.unwrap().src_url, views[1]);
        let again = open(0);
        assert_eq!(again.active_tab_id, first.active_tab_id);
        let next = display_image(
            &state,
            serde_json::json!({
                "replace_active": true, "image_gallery_index": 1, "step_dir": 1, "gallery_id": 20,
            }),
            22,
        );
        assert_eq!(next.active_tab_id, first.active_tab_id);
        assert_eq!(next.image.unwrap().src_url, views[1]);
        let mut st = state.lock().unwrap();
        assert_eq!(st.tabs.len(), 3);
        assert!(st.find_tab_by_path(&path).is_none());
        let tab = st.active_tab_mut().unwrap();
        assert_eq!(tab.file_path, Some(std::fs::canonicalize(&path).unwrap()));
        tab.last_modified = None;
        assert!(refresh_tab_if_stale(tab));
        let TabContent::Image(img) = &tab.content else {
            panic!()
        };
        assert!(img.src_url.starts_with(&format!("{base}?t=")));
        assert!(img.src_url.ends_with("#view2%3A%2B"));
        assert_eq!(img.gallery.urls(), views);
        assert_eq!(img.gallery_index, 1);
        assert_eq!(img.allowed_abs_path, Some(normalize_abs_key(&path)));
        st.close_tab_at(1, false);
        let closed = st.closed_tabs.pop().unwrap();
        assert_eq!(closed.fragment.as_deref(), Some("view2%3A%2B"));
        let mut window = AppState::new();
        let (opened, error) =
            window.open_batch(vec![closed.path], 0.0, None, closed.fragment.as_deref());
        assert!(opened && error.is_none());
        assert_eq!(
            window.active_tab().unwrap().image_fragment(),
            Some("view2%3A%2B")
        );
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn audit_8way_image_auth_verbatim_unc_and_gallery_windowing() {
        // Critical #1: verbatim `\\?\C:\...` local path MUST be allowed before fs!
        let ctx_local = ImageAuthContext {
            doc_dir: Some(PathBuf::from(r"\\?\C:\docs")),
            doc_dir_canon: None,
            doc_unc_share: None,
            allowed_keys: HashSet::from([normalize_abs_key(Path::new(r"C:\other\pic.png"))]),
        };
        assert!(ctx_local.allows_before_fs(Path::new(r"\\?\C:\docs\shot.png")));
        assert!(ctx_local.allows_before_fs(Path::new(r"\\?\C:\other\pic.png")));
        // Cross-share UNC MUST still be blocked from local doc
        assert!(!ctx_local.allows_before_fs(Path::new(r"\\attacker\share\leak.png")));
        assert!(!ctx_local.allows_before_fs(Path::new(r"\\?\UNC\attacker\share\leak.png")));

        // Same-share UNC with verbatim `\\?\UNC\...` MUST be allowed
        let ctx_unc = ImageAuthContext {
            doc_dir: Some(PathBuf::from(r"\\?\UNC\nas\docs\sub")),
            doc_dir_canon: None,
            doc_unc_share: Some(r"\\nas\docs".to_owned()),
            allowed_keys: HashSet::new(),
        };
        assert!(ctx_unc.allows_before_fs(Path::new(r"\\?\UNC\nas\docs\img.png")));
        assert!(!ctx_unc.allows_before_fs(Path::new(r"\\?\UNC\nas\other\img.png")));

        // High #8: gallery windowing around index > 500 preserves clicked item
        let big: Vec<String> = (0..600)
            .map(|i| format!("https://example.com/img-{i}.png"))
            .collect();
        let clicked = "https://example.com/img-520.png";
        let (win, idx) = window_gallery(big, Some(520), clicked, 500);
        assert_eq!(win.len(), 500);
        assert_eq!(win[idx.unwrap()], clicked);

        // Medium #20: malformed mdlocal.localhost URL must NOT be treated as remote image
        assert!(!is_remote_image_url("http://mdlocal.localhost/__mdview_abs__/bad"));
        assert!(!is_remote_image_url("https://mdlocal.localhost/foo.png"));
        assert!(is_remote_image_url("https://example.com/photo.png?id=2"));
    }

    #[test]
    fn startup_background_matches_theme_palette() {
        assert_eq!(initial_webview_background_rgba(true), (17, 19, 23, 255));
        assert_eq!(initial_webview_background_rgba(false), (255, 255, 255, 255));
        assert!(STARTUP_REVEAL_FALLBACK_MS >= 1500 && STARTUP_REVEAL_FALLBACK_MS <= 5000);
    }

    #[test]
    fn image_tab_back_closes_photo_and_returns_to_opener_document() {
        let mut st = AppState::new();
        let doc_a = PathBuf::from(r"C:\docs\a.md");
        let doc_b = PathBuf::from(r"C:\docs\b.md");
        let doc_prev = PathBuf::from(r"C:\docs\prev.md");

        st.open_in_tab(doc_prev.clone(), dummy_doc("prev.md"), None, true, false, 0.0);
        st.open_in_tab(doc_a.clone(), dummy_doc("a.md"), None, false, true, 120.0);
        st.open_in_tab(doc_b.clone(), dummy_doc("b.md"), None, true, false, 0.0);
        let doc_a_id = st.tabs[0].id;
        let doc_b_id = st.tabs[1].id;
        // Switch back to Doc A before clicking an embedded image.
        st.active_tab = Some(0);
        let state = Mutex::new(st);

        let urls = vec![
            "https://example.com/1.png".to_owned(),
            "https://example.com/2.png".to_owned(),
        ];
        let req = ImageRequest::from_ipc(serde_json::json!({
            "src": urls[0],
            "image_gallery": urls,
            "image_gallery_index": 0,
        }))
        .unwrap();
        let ImageOpen::Display(opened) =
            open_image(&state, req, false, true, Some(doc_a_id), 640.0, 1).unwrap()
        else {
            panic!("expected image display");
        };
        let img_tab_id = opened.active_tab_id.unwrap();
        assert_eq!(opened.kind, "image");
        assert!(opened.can_back);
        assert_eq!(opened.back_title.as_deref(), Some("a.md"));
        assert!(!opened.can_forward);

        // Stepping through the gallery preserves the opener document link.
        let step = ImageRequest::from_ipc(serde_json::json!({
            "replace_active": true,
            "image_gallery_index": 1,
            "step_dir": 1,
            "gallery_id": 1,
        }))
        .unwrap();
        let ImageOpen::Display(stepped) =
            open_image(&state, step, false, false, Some(img_tab_id), 0.0, 2).unwrap()
        else {
            panic!("expected gallery step");
        };
        assert_eq!(stepped.active_tab_id, Some(img_tab_id));
        assert!(stepped.can_back);
        assert_eq!(stepped.back_title.as_deref(), Some("a.md"));

        // Reordering the image tab to index 0 (left of Doc A) must still return to Doc A.
        assert!(state.lock().unwrap().reorder_tab(img_tab_id, 0));

        // Pressing Back closes the image tab without polluting closed_tabs and returns to Doc A at scroll 640.
        let returned = navigate_history(&state, false, 0.0, Some(img_tab_id)).unwrap();
        assert_eq!(returned.kind, "markdown");
        assert_eq!(returned.active_tab_id, Some(doc_a_id));
        assert_eq!(returned.title, "a.md");
        assert_eq!(returned.scroll_y, Some(640.0));
        assert!(returned.can_back);
        assert_eq!(returned.back_title.as_deref(), Some("prev.md"));
        {
            let st = state.lock().unwrap();
            assert_eq!(st.tabs.len(), 2);
            assert!(st.find_tab_by_id(img_tab_id).is_none());
            assert!(st.closed_tabs.is_empty());
        }

        // Duplicate/bounce Back carrying the closed image tab's source_tab_id must NOT pop Doc A's history.
        assert!(navigate_history(&state, false, 640.0, Some(img_tab_id)).is_none());
        assert_eq!(state.lock().unwrap().active_tab().unwrap().id, doc_a_id);

        // Standalone image (from_document = false) must NOT enable Back or close on Back.
        let standalone_req = ImageRequest::single("https://example.com/standalone.png".to_owned());
        let ImageOpen::Display(standalone) =
            open_image(&state, standalone_req, true, false, Some(doc_a_id), 10.0, 3).unwrap()
        else {
            panic!("expected standalone image");
        };
        let standalone_id = standalone.active_tab_id.unwrap();
        assert!(!standalone.can_back);
        assert_eq!(standalone.back_title, None);
        assert!(navigate_history(&state, false, 0.0, Some(standalone_id)).is_none());
        assert_eq!(state.lock().unwrap().tabs.len(), 3);

        // Re-clicking that already-open image from Doc B links it to Doc B.
        {
            let mut st = state.lock().unwrap();
            st.active_tab = st.find_tab_by_id(doc_b_id);
        }
        let reclick = ImageRequest::single("https://example.com/standalone.png".to_owned());
        let ImageOpen::Display(linked) =
            open_image(&state, reclick, false, true, Some(doc_b_id), 250.0, 4).unwrap()
        else {
            panic!("expected reclick image");
        };
        assert_eq!(linked.active_tab_id, Some(standalone_id));
        assert!(linked.can_back);
        assert_eq!(linked.back_title.as_deref(), Some("b.md"));

        // Closing Doc B in the background immediately clears opener_tab_id and disables Back.
        {
            let mut st = state.lock().unwrap();
            let b_idx = st.find_tab_by_id(doc_b_id).unwrap();
            let (active_changed, _) = st.close_tab_at(b_idx, false);
            assert!(!active_changed);
            let nav = st.nav_state_for_active();
            assert!(!nav.can_back);
            assert_eq!(nav.back_title, None);
        }
        assert!(navigate_history(&state, false, 0.0, Some(standalone_id)).is_none());
    }
}
