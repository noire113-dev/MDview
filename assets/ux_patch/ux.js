/* mdview UX #2-#7 drop-in frontend module (classic browser script + CommonJS UMD) */
(function (root, factory) {
  const api = factory();
  if (typeof module === 'object' && module.exports) {
    module.exports = api;
  }
  if (root) {
    root.MdviewUx = api;
  }
})(typeof globalThis !== 'undefined' ? globalThis : this, function () {
  'use strict';

  const DEFAULT_VENDOR_BASE = 'http://mdlocal.localhost/__mdview_vendor__';
  // Mermaid stores its configuration globally, including the current theme.
  let mermaidRenderQueue = Promise.resolve();

  const DEFAULT_IDS = {
    content: 'md-content',
    tocList: 'toc-list',
    tocSidebar: 'toc-sidebar',
    tabbar: 'tabbar',
    docTitle: 'doc-title',
    btnTheme: 'btn-theme',
    btnBack: 'btn-back',
    btnForward: 'btn-forward',
    btnZoomIn: 'btn-zoom-in',
    btnZoomOut: 'btn-zoom-out',
    imageStage: 'image-stage',
    imageViewport: 'image-viewport',
    imageViewEl: 'image-view-el',
    imageControls: 'image-controls',
    imgZoomLabel: 'img-zoom-label',
    imgCheckerBtn: 'img-checker',
    imgGalleryGroup: 'img-gallery-group',
    imgGalleryPrev: 'img-gallery-prev',
    imgGalleryNext: 'img-gallery-next',
    imgGalleryCount: 'img-gallery-count',
    imgEdgePrev: 'img-edge-prev',
    imgEdgeNext: 'img-edge-next',
    ctxMenu: 'ctx-menu',
    editMenu: 'edit-menu',
    findOptsPop: 'find-opts-pop',
    findBar: 'find-bar',
    toast: 'toast',
    recentContainer: 'recent-files',
  };

  const THEME_MODES = ['auto', 'light', 'dark'];
  const THEME_LABELS = {
    auto: '시스템 자동',
    light: '라이트',
    dark: '다크',
  };

  const AUTO_THEME_SVG =
    '<svg width="14" height="14" viewBox="0 0 16 16" fill="none">' +
    '<circle cx="8" cy="8" r="5.5" stroke="currentColor" stroke-width="1.35"/>' +
    '<path d="M8 2.5a5.5 5.5 0 0 1 0 11V2.5Z" fill="currentColor"/>' +
    '</svg>';
  const SUN_THEME_SVG =
    '<svg width="14" height="14" viewBox="0 0 16 16" fill="none">' +
    '<circle cx="8" cy="8" r="3" stroke="currentColor" stroke-width="1.35"/>' +
    '<path d="M8 1.8v1.6M8 12.6v1.6M1.8 8h1.6M12.6 8h1.6M3.6 3.6l1.1 1.1M11.3 11.3l1.1 1.1M12.4 3.6l-1.1 1.1M4.7 11.3l-1.1 1.1" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>' +
    '</svg>';
  const MOON_THEME_SVG =
    '<svg width="14" height="14" viewBox="0 0 16 16" fill="none">' +
    '<path d="M12.6 9.8A5.4 5.4 0 0 1 6.2 3.4a5.4 5.4 0 1 0 6.4 6.4Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>' +
    '</svg>';
  const CHECKER_SVG =
    '<svg width="13" height="13" viewBox="0 0 14 14" fill="none">' +
    '<rect x="1.5" y="1.5" width="11" height="11" rx="1.8" stroke="currentColor" stroke-width="1.2"/>' +
    '<rect x="2" y="2" width="3.3" height="3.3" fill="currentColor" fill-opacity="0.55"/>' +
    '<rect x="8.7" y="2" width="3.3" height="3.3" fill="currentColor" fill-opacity="0.55"/>' +
    '<rect x="5.35" y="5.35" width="3.3" height="3.3" fill="currentColor" fill-opacity="0.55"/>' +
    '<rect x="2" y="8.7" width="3.3" height="3.3" fill="currentColor" fill-opacity="0.55"/>' +
    '<rect x="8.7" y="8.7" width="3.3" height="3.3" fill="currentColor" fill-opacity="0.55"/>' +
    '</svg>';

  // ---- Pure Helpers (directly unit-testable in Node) ----

  function normalizeTabKey(tabId) {
    if (tabId === null || tabId === undefined || tabId === '') return '__default__';
    return String(tabId);
  }

  function safeDecode(s) {
    try {
      return decodeURIComponent(s);
    } catch {
      return s;
    }
  }

  function findAnchorTarget(content, fragment) {
    if (!content || !fragment || typeof CSS === 'undefined' || !CSS.escape) return null;
    // Comrak encodes non-ASCII bytes but leaves punctuation like ':' and '+'
    // literal. Always check the exact href before trying alternate spellings.
    const decoded = safeDecode(fragment);
    const candidates = new Set([fragment, decoded]);
    try {
      candidates.add(encodeURI(decoded));
      candidates.add(encodeURIComponent(decoded));
    } catch {}
    for (const candidate of candidates) {
      const escaped = CSS.escape(candidate);
      const found = content.querySelector('[id="' + escaped + '"]') ||
        content.querySelector('[name="' + escaped + '"]');
      if (found) return found;
    }
    return null;
  }

  function isLocalPath(pathStr) {
    if (typeof pathStr !== 'string') return false;
    const t = pathStr.trim();
    if (!t) return false;
    return !/^(https?:|mailto:|data:|blob:|javascript:)/i.test(t);
  }

  function splitDirAndName(pathStr) {
    if (typeof pathStr !== 'string') return { name: '', dir: '' };
    const clean = pathStr.trim().replace(/[\\/]+$/, '');
    const sepIdx = Math.max(clean.lastIndexOf('\\'), clean.lastIndexOf('/'));
    if (sepIdx < 0) return { name: clean, dir: '' };
    return {
      name: clean.slice(sepIdx + 1) || clean,
      dir: clean.slice(0, sepIdx),
    };
  }

  function clampDocZoom(value, min, max) {
    const lo = typeof min === 'number' ? min : 0.7;
    const hi = typeof max === 'number' ? max : 1.8;
    const n = Number(value);
    if (!Number.isFinite(n)) return 1;
    const rounded = Math.round(n * 10) / 10;
    return Math.min(hi, Math.max(lo, rounded));
  }

  function formatZoomPercent(zoom) {
    const n = Number(zoom);
    return `${Math.round((Number.isFinite(n) ? n : 1) * 100)}%`;
  }

  // UX #2: Cursor-centered zoom math (transform: translate(panX, panY) scale(scale), transform-origin: center)
  function computeCursorZoom(opts) {
    const s0 = Number(opts?.scale) > 0 ? Number(opts.scale) : 1;
    const panX0 = Number.isFinite(opts?.panX) ? opts.panX : 0;
    const panY0 = Number.isFinite(opts?.panY) ? opts.panY : 0;
    const minScale = typeof opts?.minScale === 'number' ? opts.minScale : 0.05;
    const maxScale = typeof opts?.maxScale === 'number' ? opts.maxScale : 12;

    const rawNext =
      typeof opts?.nextScale === 'number' && Number.isFinite(opts.nextScale)
        ? opts.nextScale
        : s0 * (Number.isFinite(opts?.factor) && opts.factor > 0 ? opts.factor : 1);
    const s1 = Math.min(maxScale, Math.max(minScale, rawNext));
    const ratio = s1 / s0;
    const clamped = s1 !== rawNext;

    const rect = opts?.viewportRect;
    const hasRect =
      rect &&
      Number.isFinite(rect.left) &&
      Number.isFinite(rect.top) &&
      Number.isFinite(rect.width) &&
      Number.isFinite(rect.height) &&
      rect.width > 0 &&
      rect.height > 0 &&
      Number.isFinite(opts?.clientX) &&
      Number.isFinite(opts?.clientY);

    if (!hasRect) {
      return {
        scale: s1,
        panX: panX0 * ratio,
        panY: panY0 * ratio,
        ratio,
        clamped,
      };
    }

    const dx = opts.clientX - (rect.left + rect.width / 2);
    const dy = opts.clientY - (rect.top + rect.height / 2);
    const panX1 = dx - (dx - panX0) * ratio;
    const panY1 = dy - (dy - panY0) * ratio;
    return {
      scale: s1,
      panX: Object.is(panX1, -0) ? 0 : panX1,
      panY: Object.is(panY1, -0) ? 0 : panY1,
      ratio,
      clamped,
    };
  }

  // UX #2: Per-tab image zoom/pan/checkerboard/gallery state store
  function createImageStateStore() {
    const map = new Map();
    return {
      get(tabId) {
        return map.get(normalizeTabKey(tabId)) || null;
      },
      set(tabId, patch) {
        const key = normalizeTabKey(tabId);
        const prev = map.get(key) || {};
        const next = Object.assign({}, prev, patch);
        map.set(key, next);
        return next;
      },
      has(tabId) {
        return map.has(normalizeTabKey(tabId));
      },
      delete(tabId) {
        return map.delete(normalizeTabKey(tabId));
      },
      prune(liveTabIds) {
        if (!Array.isArray(liveTabIds)) return;
        const keep = new Set(liveTabIds.map(normalizeTabKey));
        for (const k of Array.from(map.keys())) {
          if (!keep.has(k)) map.delete(k);
        }
      },
      clear() {
        map.clear();
      },
      size() {
        return map.size;
      },
    };
  }

  // UX #3: Per-tab in-document anchor jump stack (back + symmetric forward)
  function createAnchorHistory(opts) {
    const maxDepth = Math.max(1, Number(opts?.maxDepth) || 50);
    const tabs = new Map();

    function getBucket(tabId, create) {
      const key = normalizeTabKey(tabId);
      let b = tabs.get(key);
      if (!b && create) {
        b = { docKey: null, back: [], forward: [] };
        tabs.set(key, b);
      }
      return b || null;
    }

    return {
      syncDocument(tabId, docKey) {
        const b = getBucket(tabId, true);
        const normKey = docKey == null ? '' : String(docKey);
        if (b.docKey !== null && b.docKey !== normKey) {
          b.back.length = 0;
          b.forward.length = 0;
        }
        b.docKey = normKey;
      },
      push(tabId, scrollY) {
        const y = Math.max(0, Math.round(Number(scrollY) || 0));
        const b = getBucket(tabId, true);
        if (b.back.length > 0 && Math.abs(b.back[b.back.length - 1] - y) <= 1) {
          b.forward.length = 0;
          return false;
        }
        b.back.push(y);
        if (b.back.length > maxDepth) {
          b.back.splice(0, b.back.length - maxDepth);
        }
        b.forward.length = 0;
        return true;
      },
      popBack(tabId, currentScrollY) {
        const b = getBucket(tabId, false);
        if (!b || b.back.length === 0) return null;
        const target = b.back.pop();
        if (typeof currentScrollY === 'number' && Number.isFinite(currentScrollY)) {
          b.forward.push(Math.max(0, Math.round(currentScrollY)));
          if (b.forward.length > maxDepth) {
            b.forward.splice(0, b.forward.length - maxDepth);
          }
        }
        return target;
      },
      popForward(tabId, currentScrollY) {
        const b = getBucket(tabId, false);
        if (!b || b.forward.length === 0) return null;
        const target = b.forward.pop();
        if (typeof currentScrollY === 'number' && Number.isFinite(currentScrollY)) {
          b.back.push(Math.max(0, Math.round(currentScrollY)));
          if (b.back.length > maxDepth) {
            b.back.splice(0, b.back.length - maxDepth);
          }
        }
        return target;
      },
      canBack(tabId) {
        const b = getBucket(tabId, false);
        return !!(b && b.back.length > 0);
      },
      canForward(tabId) {
        const b = getBucket(tabId, false);
        return !!(b && b.forward.length > 0);
      },
      clearTab(tabId) {
        const b = getBucket(tabId, false);
        if (b) {
          b.back.length = 0;
          b.forward.length = 0;
        }
      },
      prune(liveTabIds) {
        if (!Array.isArray(liveTabIds)) return;
        const keep = new Set(liveTabIds.map(normalizeTabKey));
        for (const k of Array.from(tabs.keys())) {
          if (!keep.has(k)) tabs.delete(k);
        }
      },
      size(tabId) {
        const b = getBucket(tabId, false);
        return b ? b.back.length : 0;
      },
    };
  }

  // UX #6: 3-state theme helpers
  function normalizeThemeMode(mode) {
    return THEME_MODES.includes(mode) ? mode : 'auto';
  }

  function resolveEffectiveDark(mode, systemDark) {
    const m = normalizeThemeMode(mode);
    if (m === 'dark') return true;
    if (m === 'light') return false;
    return !!systemDark;
  }

  function nextThemeToggle(mode, systemDark) {
    return resolveEffectiveDark(mode, systemDark) ? 'light' : 'dark';
  }

  function nextThemeCycle(mode) {
    const m = normalizeThemeMode(mode);
    const idx = THEME_MODES.indexOf(m);
    return THEME_MODES[(idx + 1) % THEME_MODES.length];
  }

  function getThemeTooltip(mode) {
    const m = normalizeThemeMode(mode);
    return `테마: ${THEME_LABELS[m]} (클릭: 전환 · 우클릭: 선택)`;
  }

  // UX #7: Strict inline $ math guard & tokenizer
  const ASCII_ALNUM_UNDER = /[A-Za-z0-9_]/;
  const WHITESPACE_RE = /\s/;
  const MATH_OPERATOR_OR_CMD_RE = /[=<>+\-*/^_\\|{}()[\]]/;
  const CURRENCY_COMMA_NUM_RE = /^\d{1,3}(?:,\d{3})+(?:\.\d+)?$/;
  const CURRENCY_TWO_DEC_RE = /^\d+\.\d{2}$/;
  const CURRENCY_UNIT_RE = /^\d[\d,.]*\s*(?:k|m|b|t|usd|krw|eur|jpy|gbp|cad|aud|cny|원|달러|불)\b/i;
  const CURRENCY_PROSE_RE = /^\d[\d,.]*\s+[A-Za-z가-힣]{2,}/;
  const SHELL_ALL_CAPS_RE = /^[A-Z][A-Z0-9_]+$/;
  const SHELL_SNAKE_RE = /^[A-Za-z_][A-Za-z0-9_]*_[A-Za-z0-9_]+$/;
  const MATH_SINGLE_SUBSCRIPT_RE = /^[A-Za-z]_[A-Za-z0-9]$/;
  const PLAIN_WORD_IDENT_RE = /^[A-Za-z][A-Za-z0-9]{2,}$/;
  const CODE_LETTER_DIGIT_IDENT_RE = /^[A-Za-z]+\d+$/;
  const SHELL_BRACE_EXPR_RE = /^\{[A-Za-z_][A-Za-z0-9_]*\}/;

  function isEscapedAt(str, idx) {
    let count = 0;
    for (let k = idx - 1; k >= 0 && str[k] === '\\'; k--) {
      count++;
    }
    return count % 2 === 1;
  }

  function isStrictInlineMathExpr(expr) {
    if (typeof expr !== 'string' || expr.length === 0 || expr.length > 1000) return false;
    if (/[\r\n]/.test(expr)) return false;
    if (WHITESPACE_RE.test(expr[0]) || WHITESPACE_RE.test(expr[expr.length - 1])) return false;

    const hasMathOp = MATH_OPERATOR_OR_CMD_RE.test(expr);

    // Explicit groups on both sides of a fraction are not shell substitution.
    if (/^\{[\p{L}\d]+\}\/\{[\p{L}\d]+\}$/u.test(expr)) return true;
    if (/^(?:[A-Z][A-Z0-9_]+|\{[A-Z][A-Z0-9_]+\})\\(?![A-Za-z]+[ {(^_])/.test(expr)) return false;

    // Reject shell brace substitution like ${HOME}/
    if (SHELL_BRACE_EXPR_RE.test(expr) && !expr.includes('\\')) return false;

    // Reject currency-like expressions starting with a digit
    if (/^\d/.test(expr)) {
      if (!hasMathOp && CURRENCY_COMMA_NUM_RE.test(expr)) return false;
      if (!hasMathOp && CURRENCY_TWO_DEC_RE.test(expr)) return false;
      if (!hasMathOp && CURRENCY_UNIT_RE.test(expr)) return false;
      if (!hasMathOp && CURRENCY_PROSE_RE.test(expr)) return false;
      if (!hasMathOp && /^\d[\d,.]*\s*(?:원|달러|엔|유로|만원|억원|천원)$/.test(expr)) return false;
    }

    // Allow single-letter math subscripts like $x_1$, $a_i$, $A_1$, $T_0$ before shell-var checks
    if (MATH_SINGLE_SUBSCRIPT_RE.test(expr)) return true;

    // Reject shell-variable-like single identifiers ($HOME$, $PATH$, $MY_VAR$, $foo_bar$, $username$, $v1$)
    if (SHELL_ALL_CAPS_RE.test(expr)) return false;
    if (SHELL_SNAKE_RE.test(expr)) return false;
    if (PLAIN_WORD_IDENT_RE.test(expr)) return false;
    if (CODE_LETTER_DIGIT_IDENT_RE.test(expr)) return false;

    return true;
  }

  function findNextUnescapedDollar(str, fromIndex) {
    let idx = str.indexOf('$', fromIndex);
    while (idx >= 0) {
      if (!isEscapedAt(str, idx)) return idx;
      idx = str.indexOf('$', idx + 1);
    }
    return -1;
  }

  function findNextUnescapedDoubleDollar(str, fromIndex) {
    let idx = str.indexOf('$$', fromIndex);
    while (idx >= 0) {
      if (!isEscapedAt(str, idx) && str[idx + 2] !== '$') return idx;
      idx = str.indexOf('$$', idx + 1);
    }
    return -1;
  }

  function scanMathTokens(text) {
    const tokens = [];
    if (typeof text !== 'string' || text.indexOf('$') < 0) return tokens;

    const len = text.length;
    let i = 0;
    while (i < len) {
      const pos = findNextUnescapedDollar(text, i);
      if (pos < 0) break;

      // Display math: $$...$$
      if (pos + 1 < len && text[pos + 1] === '$') {
        // Skip runs of 3+ consecutive $ signs
        if (pos + 2 < len && text[pos + 2] === '$') {
          let runEnd = pos + 3;
          while (runEnd < len && text[runEnd] === '$') runEnd++;
          i = runEnd;
          continue;
        }
        const closePos = findNextUnescapedDoubleDollar(text, pos + 2);
        if (closePos < 0) {
          i = pos + 2;
          continue;
        }
        const rawInner = text.slice(pos + 2, closePos);
        if (rawInner.trim().length > 0) {
          tokens.push({
            type: 'display',
            expr: rawInner.trim(),
            raw: text.slice(pos, closePos + 2),
            start: pos,
            end: closePos + 2,
          });
          i = closePos + 2;
          continue;
        }
        i = pos + 2;
        continue;
      }

      // Inline math: strict $...$
      const prevChar = pos > 0 ? text[pos - 1] : '';
      const nextChar = pos + 1 < len ? text[pos + 1] : '';

      // Opening $ must not be preceded by ASCII alnum/_ or followed by whitespace/EOF
      if (!nextChar || WHITESPACE_RE.test(nextChar) || (prevChar && ASCII_ALNUM_UNDER.test(prevChar))) {
        i = pos + 1;
        continue;
      }

      // Match ONLY against the very next unescaped $ (never skip over an intermediate $ like "$100 and $x$")
      const closePos = findNextUnescapedDollar(text, pos + 1);
      if (closePos < 0) break;

      // If next $ is actually $$, abandon this opening $ and let loop inspect $$
      if (closePos + 1 < len && text[closePos + 1] === '$') {
        i = closePos;
        continue;
      }

      const beforeClose = text[closePos - 1];
      const afterClose = closePos + 1 < len ? text[closePos + 1] : '';

      // Closing $ must not be preceded by whitespace, nor followed by ASCII alnum/_ (currency $100-$200 or shell $HOME/$PATH)
      const invalidCloseBoundary =
        WHITESPACE_RE.test(beforeClose) ||
        (afterClose && ASCII_ALNUM_UNDER.test(afterClose)) ||
        (afterClose === '{' && SHELL_BRACE_EXPR_RE.test(text.slice(closePos + 1))) ||
        (nextChar === '(' && afterClose === '(');

      if (invalidCloseBoundary) {
        // Abandon pos and resume at closePos (which could be a valid opener, e.g. "$100 and $x$")
        i = closePos;
        continue;
      }

      const inner = text.slice(pos + 1, closePos);
      if (!isStrictInlineMathExpr(inner)) {
        i = closePos;
        continue;
      }

      tokens.push({
        type: 'inline',
        expr: inner,
        raw: text.slice(pos, closePos + 1),
        start: pos,
        end: closePos + 1,
      });
      i = closePos + 1;
    }

    return tokens;
  }

  function hasMathInText(text) {
    return scanMathTokens(text).length > 0;
  }

  // ---- Main DOM Controller ----

  function createMdviewUx(config) {
    const cfg = config || {};
    const vendorBase = (cfg.vendorBase || DEFAULT_VENDOR_BASE).replace(/\/+$/, '');
    const idPrefix = typeof cfg.idPrefix === 'string' ? cfg.idPrefix : '';
    const minDocZoom = typeof cfg.minDocZoom === 'number' ? cfg.minDocZoom : 0.7;
    const maxDocZoom = typeof cfg.maxDocZoom === 'number' ? cfg.maxDocZoom : 1.8;
    const docZoomStep = typeof cfg.docZoomStep === 'number' ? cfg.docZoomStep : 0.1;
    const minImgScale = typeof cfg.minImgScale === 'number' ? cfg.minImgScale : 0.05;
    const maxImgScale = typeof cfg.maxImgScale === 'number' ? cfg.maxImgScale : 12;
    const galleryWrap = !!cfg.galleryWrap;

    const scriptPromises = new Map();
    const stylePromises = new Map();
    const enableTextMathFallback = cfg.enableTextMathFallback !== false;

    function getScrollY() {
      if (cfg.scrollContainer) return cfg.scrollContainer.scrollTop || 0;
      return typeof window !== 'undefined' ? window.scrollY || 0 : 0;
    }

    function setScrollY(y, smooth) {
      const top = Math.max(0, Number(y) || 0);
      if (cfg.scrollContainer && typeof cfg.scrollContainer.scrollTo === 'function') {
        cfg.scrollContainer.scrollTo({ top, behavior: smooth ? 'smooth' : 'auto' });
      } else if (typeof window !== 'undefined' && typeof window.scrollTo === 'function') {
        window.scrollTo({ top, behavior: smooth ? 'smooth' : 'auto' });
      }
    }

    function normalizeImageSrcKey(src) {
      if (typeof src !== 'string') return '';
      if (src.startsWith('data:')) return src;
      if (/^https?:\/\/mdlocal\.localhost\//i.test(src)) {
        const q = src.indexOf('?');
        const hash = src.indexOf('#');
        if (q >= 0 && (hash < 0 || q < hash)) {
          return src.slice(0, q) + (hash < 0 ? '' : src.slice(hash));
        }
      }
      return src;
    }

    // Protect UMD vendor scripts (KaTeX/Mermaid) from DOM named properties like <h1 id="exports">
    // Reference-counted so concurrent script loads (Promise.all) never restore IDs early.
    let umdStashDepth = 0;
    let umdStashedNodes = [];
    let umdSeen = new WeakSet();
    const umdReplacements = new WeakMap();

    function stashUmdIds() {
      if (typeof document !== 'undefined' && typeof document.querySelectorAll === 'function') {
        ['exports', 'module', 'define'].forEach((badId) => {
          const nodes = document.querySelectorAll(`[id="${badId}"]`);
          nodes.forEach((node) => {
            if (!umdSeen.has(node)) {
              umdSeen.add(node);
              umdStashedNodes.push({ node, id: node.id });
            }
            node.removeAttribute('id');
          });
        });
      }
    }

    function acquireUmdDomShield() {
      stashUmdIds();
      umdStashDepth += 1;
    }

    function releaseUmdDomShield() {
      if (umdStashDepth <= 0) return;
      umdStashDepth -= 1;
      if (umdStashDepth === 0) {
        const hadStashed = umdStashedNodes.length > 0;
        for (let i = 0; i < umdStashedNodes.length; i++) {
          const { node, id } = umdStashedNodes[i];
          (umdReplacements.get(node) || node).id = id;
        }
        umdStashedNodes = [];
        umdSeen = new WeakSet();
        if (hadStashed) refreshTocScrollspy();
      }
    }

    function loadScriptOnce(url) {
      if (scriptPromises.has(url)) return scriptPromises.get(url);
      const p = new Promise((resolve, reject) => {
        if (typeof document === 'undefined') {
          reject(new Error('No document available'));
          return;
        }
        const existing = document.querySelector?.(`script[data-mdview-vendor="${url}"]`);
        if (existing && existing.dataset?.loaded === '1') {
          resolve();
          return;
        }
        acquireUmdDomShield();
        const s = document.createElement('script');
        s.src = url;
        s.async = true;
        s.dataset.mdviewVendor = url;
        s.addEventListener('load', () => {
          releaseUmdDomShield();
          s.dataset.loaded = '1';
          resolve();
        });
        s.addEventListener('error', () => {
          releaseUmdDomShield();
          scriptPromises.delete(url);
          s.remove?.();
          reject(new Error(`Failed to load script: ${url}`));
        });
        document.head.appendChild(s);
      });
      scriptPromises.set(url, p);
      return p;
    }

    function loadStylesheetOnce(url) {
      if (stylePromises.has(url)) return stylePromises.get(url);
      const p = new Promise((resolve, reject) => {
        if (typeof document === 'undefined') {
          reject(new Error('No document available'));
          return;
        }
        const existing = document.querySelector?.(`link[data-mdview-vendor="${url}"]`);
        if (existing && existing.dataset?.loaded === '1') {
          resolve();
          return;
        }
        const link = document.createElement('link');
        link.rel = 'stylesheet';
        link.href = url;
        link.dataset.mdviewVendor = url;
        link.addEventListener('load', () => {
          link.dataset.loaded = '1';
          resolve();
        });
        link.addEventListener('error', () => {
          stylePromises.delete(url);
          link.remove?.();
          reject(new Error(`Failed to load stylesheet: ${url}`));
        });
        document.head.appendChild(link);
      });
      stylePromises.set(url, p);
      return p;
    }

    function getStorage() {
      if (cfg.storage) return cfg.storage;
      try {
        return window.localStorage;
      } catch {
        return null;
      }
    }

    function readStorage(key, fallback) {
      try {
        const s = getStorage();
        const v = s ? s.getItem(key) : null;
        return v === null || v === undefined ? fallback : v;
      } catch {
        return fallback;
      }
    }

    function writeStorage(key, val) {
      try {
        const s = getStorage();
        if (s) s.setItem(key, String(val));
      } catch {}
    }

    function el(key) {
      if (cfg.elements && cfg.elements[key]) return cfg.elements[key];
      if (typeof document === 'undefined') return null;
      const allowInsideDoc = key === 'content' || key === 'recentContainer';
      const guard = (node) => {
        if (!node) return null;
        if (!allowInsideDoc && node.closest && node.closest('.markdown-body')) return null;
        return node;
      };
      if (cfg.ids && cfg.ids[key]) return guard(document.getElementById(cfg.ids[key]));
      const base = DEFAULT_IDS[key];
      if (!base) return null;
      if (idPrefix) {
        return guard(document.getElementById(idPrefix + base));
      }
      return guard(document.getElementById(base));
    }

    function post(cmd, payload) {
      if (typeof cfg.post === 'function') {
        cfg.post(cmd, payload);
      } else if (typeof window !== 'undefined' && window.ipc) {
        window.ipc.postMessage(JSON.stringify({ cmd, payload }));
      }
    }

    function showToast(msg) {
      if (typeof cfg.showToast === 'function') {
        cfg.showToast(msg);
        return;
      }
      const toastEl = el('toast');
      if (!toastEl) return;
      toastEl.textContent = msg;
      toastEl.classList.add('show');
      clearTimeout(toastEl._mdviewUxTimer);
      toastEl._mdviewUxTimer = setTimeout(() => toastEl.classList.remove('show'), 1600);
    }

    async function copyText(text, okMsg) {
      if (typeof cfg.copyText === 'function') {
        return cfg.copyText(text, okMsg);
      }
      if (!text) return;
      try {
        await navigator.clipboard.writeText(text);
        showToast(okMsg || '복사됨');
      } catch {
        showToast('복사 실패');
      }
    }

    function closeCtxMenu() {
      if (typeof cfg.closeCtxMenu === 'function') {
        cfg.closeCtxMenu();
        return;
      }
      const m = el('ctxMenu');
      if (m) {
        m.classList.remove('open');
        m.innerHTML = '';
      }
    }

    function openCtxMenu(clientX, clientY, items) {
      if (!items || !items.length) return;
      if (typeof cfg.openCtxMenu === 'function') {
        cfg.openCtxMenu(clientX, clientY, items);
        return;
      }
      const m = el('ctxMenu');
      if (!m) return;
      m.innerHTML = '';
      items.forEach((entry) => {
        if (entry.sep) {
          const sep = document.createElement('div');
          sep.className = 'ctx-sep';
          m.appendChild(sep);
          return;
        }
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'ctx-item' + (entry.danger ? ' danger' : '');
        btn.disabled = !!entry.disabled;
        const lbl = document.createElement('span');
        lbl.textContent = entry.label;
        btn.appendChild(lbl);
        if (entry.hint) {
          const h = document.createElement('span');
          h.className = 'ctx-hint';
          h.textContent = entry.hint;
          btn.appendChild(h);
        }
        btn.addEventListener('click', (ev) => {
          ev.stopPropagation();
          closeCtxMenu();
          if (!entry.disabled && entry.action) entry.action();
        });
        m.appendChild(btn);
      });
      m.classList.add('open');
      const pad = 8;
      const mw = m.offsetWidth || 190;
      const mh = m.offsetHeight || 140;
      let x = clientX;
      let y = clientY;
      if (x + mw + pad > window.innerWidth) x = Math.max(pad, window.innerWidth - mw - pad);
      if (y + mh + pad > window.innerHeight) y = Math.max(pad, window.innerHeight - mh - pad);
      m.style.left = `${x}px`;
      m.style.top = `${y}px`;
    }

    // ---- Internal State ----
    let docZoom = clampDocZoom(parseFloat(readStorage('mdview_zoom', '1')), minDocZoom, maxDocZoom);
    let themeMode = normalizeThemeMode(readStorage('mdview_theme', 'auto'));
    let lastEffectiveDark = null;

    let activeTabId = null;
    let currentKind = 'empty';
    let hasDoc = false;
    let currentPathDisplay = '';
    let tabsList = [];
    const tabsById = new Map();

    let hostNavState = {
      canBack: false,
      backTitle: '',
      canForward: false,
      forwardTitle: '',
    };

    const imageStates = createImageStateStore();
    const anchorHistory = createAnchorHistory({ maxDepth: 60 });

    let galleryList = [];
    let galleryIndex = -1;
    let galleryTabId = null;
    let galleryId = null;
    const pendingGallerySteps = [];
    let checkerboardOn = false;
    let injectedCheckerBtn = null;
    let injectedGalleryGroup = null;
    let injectedGalleryPrev = null;
    let injectedGalleryNext = null;
    let injectedGalleryCount = null;

    let tocEntries = [];
    let activeTocId = null;
    let scrollspyRaf = 0;

    let wheelZoomAccum = 0;
    let wheelZoomResetTimer = 0;

    let renderToken = 0;
    let mermaidThemeToken = 0;
    let mermaidSeq = 0;
    const mermaidIdPrefix = `mdview-mmd-${Math.random().toString(36).slice(2, 10)}-`;
    let attached = false;
    const cleanups = [];

    function isImageTabNow() {
      if (typeof cfg.getIsImageTab === 'function') return !!cfg.getIsImageTab();
      return currentKind === 'image' || document.body.classList.contains('is-image-tab');
    }

    function isCodeTabNow() {
      if (typeof cfg.getIsCodeTab === 'function') return !!cfg.getIsCodeTab();
      return currentKind === 'code' || document.body.classList.contains('is-code-tab');
    }

    function getActiveTabIdNow() {
      if (typeof cfg.getActiveTabId === 'function') {
        const id = cfg.getActiveTabId();
        if (id !== undefined && id !== null) return id;
      }
      return activeTabId;
    }

    function getActiveImageObj() {
      if (typeof cfg.getActiveImage === 'function') return cfg.getActiveImage();
      return null;
    }

    function systemPrefersDark() {
      return !!(
        typeof window !== 'undefined' &&
        window.matchMedia &&
        window.matchMedia('(prefers-color-scheme: dark)').matches
      );
    }

    function isDark() {
      return resolveEffectiveDark(themeMode, systemPrefersDark());
    }

    // ---- UX #5: Doc Zoom & Toast ----
    function applyDocZoom(toast) {
      docZoom = clampDocZoom(docZoom, minDocZoom, maxDocZoom);
      if (typeof document !== 'undefined') {
        document.documentElement.style.setProperty('--doc-zoom', String(docZoom));
      }
      writeStorage('mdview_zoom', String(docZoom));
      if (typeof cfg.onDocZoomChange === 'function') {
        cfg.onDocZoomChange(docZoom);
      }
      if (toast) {
        showToast(formatZoomPercent(docZoom));
      }
      return docZoom;
    }

    function setDocZoom(nextZoom, showPctToast) {
      docZoom = clampDocZoom(nextZoom, minDocZoom, maxDocZoom);
      return applyDocZoom(showPctToast !== false);
    }

    function stepDocZoom(delta) {
      return setDocZoom(docZoom + delta, true);
    }

    function resetDocZoom() {
      return setDocZoom(1, true);
    }

    // ---- UX #5: Title Path Actions ----
    function syncTitlePath(pathDisplay) {
      currentPathDisplay = typeof pathDisplay === 'string' ? pathDisplay.trim() : '';
      const titleEl = el('docTitle');
      if (!titleEl) return;
      const hasPath = currentPathDisplay.length > 0;
      titleEl.classList.toggle('has-path', hasPath);
      if (hasPath) {
        titleEl.title = `${currentPathDisplay}\n클릭: 경로 복사 · 우클릭: 메뉴`;
      } else {
        titleEl.removeAttribute('title');
      }
    }

    function openTitleContextMenu(clientX, clientY) {
      if (!currentPathDisplay) return false;
      const local = isLocalPath(currentPathDisplay);
      openCtxMenu(clientX, clientY, [
        {
          label: '경로 복사',
          action: () => copyText(currentPathDisplay, '경로 복사됨'),
        },
        {
          label: '탐색기에서 열기',
          disabled: !local,
          action: () =>
            post('reveal_in_explorer', {
              path: currentPathDisplay,
              tab_id: getActiveTabIdNow(),
            }),
        },
      ]);
      return true;
    }

    // ---- UX #6: 3-State Theme (auto / light / dark) ----
    function applyTheme(opts) {
      const m = normalizeThemeMode(themeMode);
      themeMode = m;
      const rootEl = document.documentElement;
      if (m === 'auto') rootEl.removeAttribute('data-theme');
      else rootEl.setAttribute('data-theme', m);
      writeStorage('mdview_theme', m);

      const darkNow = isDark();
      const btn = el('btnTheme');
      if (btn) {
        btn.dataset.themeMode = m;
        btn.innerHTML = m === 'auto' ? AUTO_THEME_SVG : m === 'dark' ? MOON_THEME_SVG : SUN_THEME_SVG;
        const tip = getThemeTooltip(m);
        if (btn.dataset.tipMode === 'pill') {
          btn.dataset.tip = `테마: ${THEME_LABELS[m]}`;
          btn.dataset.key = 'Ctrl+T';
          btn.removeAttribute('title');
        } else {
          btn.title = tip;
        }
        btn.setAttribute('aria-label', tip);
      }

      const darkChanged = lastEffectiveDark !== null && lastEffectiveDark !== darkNow;
      lastEffectiveDark = darkNow;

      if (opts?.toast) {
        showToast(`테마: ${THEME_LABELS[m]}`);
      }
      if (typeof cfg.onThemeChange === 'function') {
        cfg.onThemeChange(m, darkNow);
      }
      if (darkChanged) {
        rerenderMermaidForTheme().catch(() => {});
      }
      return m;
    }

    function setTheme(mode, opts) {
      themeMode = normalizeThemeMode(mode);
      return applyTheme(opts);
    }

    function toggleTheme() {
      themeMode = nextThemeToggle(themeMode, systemPrefersDark());
      return applyTheme({ toast: false });
    }

    function openThemeMenu(clientX, clientY) {
      const items = THEME_MODES.map((mode) => ({
        label: THEME_LABELS[mode],
        hint: themeMode === mode ? '✓' : '',
        action: () => setTheme(mode, { toast: true }),
      }));
      openCtxMenu(clientX, clientY, items);
      return true;
    }

    // ---- UX #2: Pro Image Viewer ----
    function syncCheckerboardUi() {
      const vp = el('imageViewport');
      if (vp) {
        vp.classList.toggle('checkerboard', checkerboardOn);
        vp.classList.toggle('mdview-checkerboard', checkerboardOn);
      }
      const btn = el('imgCheckerBtn') || injectedCheckerBtn;
      if (btn) {
        btn.classList.toggle('active', checkerboardOn);
        btn.setAttribute('aria-pressed', checkerboardOn ? 'true' : 'false');
      }
    }

    function syncGalleryUi() {
      const hasMulti = Array.isArray(galleryList) && galleryList.length > 1 && galleryIndex >= 0;
      const group = el('imgGalleryGroup') || injectedGalleryGroup;
      const prevBtn = el('imgGalleryPrev') || injectedGalleryPrev;
      const nextBtn = el('imgGalleryNext') || injectedGalleryNext;
      const countEl = el('imgGalleryCount') || injectedGalleryCount;
      const edgePrev = el('imgEdgePrev');
      const edgeNext = el('imgEdgeNext');
      const prevDisabled = !hasMulti || (!galleryWrap && galleryIndex <= 0);
      const nextDisabled = !hasMulti || (!galleryWrap && galleryIndex >= galleryList.length - 1);

      if (group) group.classList.toggle('hidden', !hasMulti);
      if (countEl) {
        countEl.textContent = hasMulti ? `${galleryIndex + 1}/${galleryList.length}` : '';
      }
      if (prevBtn) prevBtn.disabled = prevDisabled;
      if (nextBtn) nextBtn.disabled = nextDisabled;
      if (edgePrev) {
        edgePrev.classList.toggle('hidden', !hasMulti);
        edgePrev.classList.toggle('disabled', prevDisabled);
      }
      if (edgeNext) {
        edgeNext.classList.toggle('hidden', !hasMulti);
        edgeNext.classList.toggle('disabled', nextDisabled);
      }
    }

    function ensureImageToolbarControls() {
      const controls = el('imageControls');
      if (!controls) return;

      // Checkerboard toggle button
      let checkerBtn = el('imgCheckerBtn') || injectedCheckerBtn;
      if (!checkerBtn) {
        const sep = document.createElement('span');
        sep.className = 'img-ctrl-sep';
        checkerBtn = document.createElement('button');
        checkerBtn.type = 'button';
        checkerBtn.className = 'btn mdview-img-checker-btn';
        checkerBtn.title = '투명 배경 격자 토글';
        checkerBtn.setAttribute('aria-label', '투명 배경 격자 토글');
        checkerBtn.setAttribute('aria-pressed', 'false');
        checkerBtn.innerHTML = CHECKER_SVG;
        controls.appendChild(sep);
        controls.appendChild(checkerBtn);
        injectedCheckerBtn = checkerBtn;
      }
      if (!checkerBtn.dataset.mdviewUxBound) {
        checkerBtn.dataset.mdviewUxBound = '1';
        checkerBtn.addEventListener('click', () => toggleCheckerboard());
      }

      // Sibling image gallery prev/count/next controls (visible only when gallery.length > 1)
      if (!injectedGalleryGroup && !el('imgGalleryCount')) {
        const group = document.createElement('span');
        group.className = 'mdview-img-gallery-group hidden';

        const sep = document.createElement('span');
        sep.className = 'img-ctrl-sep';
        const prevBtn = document.createElement('button');
        prevBtn.type = 'button';
        prevBtn.className = 'btn';
        prevBtn.title = '이전 이미지 (←)';
        prevBtn.setAttribute('aria-label', '이전 이미지');
        prevBtn.textContent = '‹';
        const countEl = document.createElement('span');
        countEl.className = 'mdview-img-gallery-count';
        const nextBtn = document.createElement('button');
        nextBtn.type = 'button';
        nextBtn.className = 'btn';
        nextBtn.title = '다음 이미지 (→)';
        nextBtn.setAttribute('aria-label', '다음 이미지');
        nextBtn.textContent = '›';

        prevBtn.addEventListener('click', () => navigateGallery(-1));
        nextBtn.addEventListener('click', () => navigateGallery(1));

        group.appendChild(sep);
        group.appendChild(prevBtn);
        group.appendChild(countEl);
        group.appendChild(nextBtn);
        controls.appendChild(group);

        injectedGalleryGroup = group;
        injectedGalleryPrev = prevBtn;
        injectedGalleryNext = nextBtn;
        injectedGalleryCount = countEl;
      } else {
        const prevBtn = el('imgGalleryPrev');
        const nextBtn = el('imgGalleryNext');
        if (prevBtn && !prevBtn.dataset.mdviewUxBound) {
          prevBtn.dataset.mdviewUxBound = '1';
          prevBtn.addEventListener('click', () => navigateGallery(-1));
        }
        if (nextBtn && !nextBtn.dataset.mdviewUxBound) {
          nextBtn.dataset.mdviewUxBound = '1';
          nextBtn.addEventListener('click', () => navigateGallery(1));
        }
      }

      syncCheckerboardUi();
      syncGalleryUi();
    }

    function saveActiveImageState(overrideTabId) {
      const tabId = overrideTabId !== undefined ? overrideTabId : getActiveTabIdNow();
      const img = getActiveImageObj();
      if (!img || !img.src) return;
      imageStates.set(tabId, {
        src: img.src,
        scale: img.scale,
        fitScale: img.fitScale,
        panX: img.panX,
        panY: img.panY,
        fitMode: !!img.fitMode,
        checkerboard: !!checkerboardOn,
        gallery: galleryList,
        galleryIndex,
      });
    }

    function toggleCheckerboard(forceValue) {
      checkerboardOn = typeof forceValue === 'boolean' ? forceValue : !checkerboardOn;
      syncCheckerboardUi();
      if (isImageTabNow()) saveActiveImageState();
      return checkerboardOn;
    }

    function applyImageTransformHost() {
      if (typeof cfg.applyImageTransform === 'function') {
        cfg.applyImageTransform();
        return;
      }
      const img = getActiveImageObj();
      const imgEl = el('imageViewEl');
      const labelEl = el('imgZoomLabel');
      if (!img || !imgEl) return;
      imgEl.style.transform = `translate(${img.panX}px, ${img.panY}px) scale(${img.scale})`;
      if (labelEl) {
        const pct = Math.round(img.scale * 100);
        labelEl.textContent = img.fitMode ? `맞춤 (${pct}%)` : `${pct}%`;
      }
    }

    function handleImageWheel(e) {
      if (!isImageTabNow()) return false;
      if (e.target && typeof e.target.closest === 'function' && e.target.closest('.image-controls')) return false;
      const vp = el('imageViewport');
      const imgEl = el('imageViewEl');
      const img = getActiveImageObj();
      if (!vp || !img || !imgEl || imgEl.hidden) return false;
      e.preventDefault();
      if (!e.deltaY) return true;

      let factor;
      if (e.deltaMode === 0 && Math.abs(e.deltaY) < 40) {
        factor = Math.max(1 / 1.25, Math.min(1.25, Math.exp(-e.deltaY * 0.0035)));
      } else {
        factor = e.deltaY < 0 ? 1.15 : 1 / 1.15;
      }

      const rawRect = vp.getBoundingClientRect();
      let padL = 0, padR = 0, padT = 0, padB = 0;
      if (typeof getComputedStyle === 'function') {
        const cs = getComputedStyle(vp);
        padL = parseFloat(cs.paddingLeft) || 0;
        padR = parseFloat(cs.paddingRight) || 0;
        padT = parseFloat(cs.paddingTop) || 0;
        padB = parseFloat(cs.paddingBottom) || 0;
      }
      const contentRect = {
        left: rawRect.left + padL,
        top: rawRect.top + padT,
        width: Math.max(1, rawRect.width - padL - padR),
        height: Math.max(1, rawRect.height - padT - padB),
      };
      const effectiveMin = Math.min(minImgScale, (img.fitScale || 1) * 0.5);

      const next = computeCursorZoom({
        scale: img.scale,
        panX: img.panX,
        panY: img.panY,
        factor,
        clientX: e.clientX,
        clientY: e.clientY,
        viewportRect: contentRect,
        minScale: effectiveMin,
        maxScale: maxImgScale,
      });

      if (typeof cfg.onImageWheelZoom === 'function') {
        cfg.onImageWheelZoom();
      }
      img.scale = next.scale;
      img.panX = next.panX;
      img.panY = next.panY;
      img.fitMode = false;
      applyImageTransformHost();
      saveActiveImageState();
      return true;
    }

    function setImageGallery(gallery, index, currentSrc, hostId = null) {
      const list = gallery === galleryList ? galleryList : Array.isArray(gallery)
        ? gallery.filter((u) => typeof u === 'string' && u.length > 0)
        : [];
      const tabId = getActiveTabIdNow();
      if (tabId !== galleryTabId || hostId !== galleryId || list.length !== galleryList.length ||
          (list !== galleryList && list.some((src, i) => src !== galleryList[i]))) {
        resetGalleryNav();
      }
      galleryTabId = tabId;
      galleryId = hostId;
      galleryList = list;
      if (list.length === 0) {
        galleryIndex = -1;
      } else if (typeof index === 'number' && Number.isInteger(index) && index >= 0 && index < list.length) {
        galleryIndex = index;
      } else {
        const found = currentSrc ? list.indexOf(currentSrc) : -1;
        galleryIndex = found >= 0 ? found : 0;
      }
      // A render acknowledges only the steps up to this index. Later keypresses
      // may already be in flight, including a reversal back to the same index.
      const acknowledged = pendingGallerySteps.indexOf(galleryIndex);
      if (acknowledged >= 0) pendingGallerySteps.splice(0, acknowledged + 1);
      syncGalleryUi();
    }

    function collectMarkdownGallery(clickedSrc) {
      const content = el('content');
      const urls = [];
      const seen = new Set();
      if (content) {
        content.querySelectorAll('img').forEach((imgEl) => {
          const src = imgEl.currentSrc || imgEl.src || '';
          if (src && !seen.has(src)) {
            seen.add(src);
            urls.push(src);
          }
        });
      }
      if (clickedSrc && !seen.has(clickedSrc)) {
        urls.push(clickedSrc);
      }
      const idx = clickedSrc ? urls.indexOf(clickedSrc) : -1;
      return {
        image_gallery: urls,
        image_gallery_index: idx >= 0 ? idx : 0,
      };
    }

    function resetGalleryNav() {
      pendingGallerySteps.length = 0;
    }

    function postGalleryStep(index, dir, sendList) {
      const payload = {
        replace_active: true,
        source_tab_id: galleryTabId,
        image_gallery_index: index,
        step_dir: dir,
      };
      if (sendList) {
        payload.src = galleryList[index];
        payload.image_gallery = galleryList;
      } else if (galleryId) {
        payload.gallery_id = galleryId;
      }
      post('open_image', payload);
    }

    function retryGalleryStep(tabId, id, index, dir) {
      if (!isImageTabNow() || tabId !== getActiveTabIdNow() || tabId !== galleryTabId ||
          id !== galleryId || !pendingGallerySteps.includes(index) || !galleryList[index] ||
          (dir !== -1 && dir !== 1)) return false;
      postGalleryStep(index, dir, true);
      return true;
    }

    function navigateGallery(delta) {
      if (!isImageTabNow() || galleryTabId !== getActiveTabIdNow() || galleryList.length <= 1 ||
          galleryIndex < 0 || (delta !== -1 && delta !== 1)) return false;
      const baseIdx = pendingGallerySteps.at(-1) ?? galleryIndex;
      let nextIdx = baseIdx + delta;
      if (galleryWrap) {
        nextIdx = (nextIdx % galleryList.length + galleryList.length) % galleryList.length;
      } else if (nextIdx < 0 || nextIdx >= galleryList.length) {
        return false;
      }
      if (!galleryList[nextIdx]) return false;
      pendingGallerySteps.push(nextIdx);
      postGalleryStep(nextIdx, delta, galleryId === null);
      return true;
    }

    function restoreImageTabState(tabId, imageInfo, fullData) {
      const saved = imageStates.get(tabId);
      const src = imageInfo?.src_url || '';
      const supplied = imageInfo?.image_gallery ?? fullData?.image_gallery;
      const id = imageInfo?.gallery_id ?? fullData?.gallery_id ?? 0;
      const cached = tabId === galleryTabId && galleryId === id;
      const rawGallery = supplied ?? (cached ? galleryList : saved?.gallery) ?? [];
      const rawIndex =
        imageInfo?.image_gallery_index ?? fullData?.image_gallery_index ?? saved?.galleryIndex ?? -1;

      setImageGallery(rawGallery, rawIndex, src, Array.isArray(supplied) || cached ? id : null);
      checkerboardOn = saved ? !!saved.checkerboard : false;
      syncCheckerboardUi();

      const img = getActiveImageObj();
      if (img && saved && normalizeImageSrcKey(saved.src) === normalizeImageSrcKey(src)) {
        img.scale = saved.scale;
        img.fitScale = saved.fitScale;
        img.panX = saved.panX;
        img.panY = saved.panY;
        img.fitMode = !!saved.fitMode;
        return { restored: true, fitMode: img.fitMode };
      }
      return { restored: false, fitMode: true };
    }

    function onImageLoaded() {
      if (!isImageTabNow()) return;
      const img = getActiveImageObj();
      const vp = el('imageViewport');
      const imgEl = el('imageViewEl');
      if (!img || !vp || !imgEl || imgEl.hidden) return;

      const vw = Math.max(120, vp.clientWidth - 40);
      const vh = Math.max(120, vp.clientHeight - 88);
      img.fitScale = imgEl.naturalWidth && imgEl.naturalHeight
        ? Math.min(1, vw / imgEl.naturalWidth, vh / imgEl.naturalHeight) : 1;

      if (img.fitMode) {
        if (typeof cfg.fitActiveImage === 'function') {
          cfg.fitActiveImage();
        } else {
          img.scale = img.fitScale;
          img.panX = 0;
          img.panY = 0;
          applyImageTransformHost();
        }
      } else {
        applyImageTransformHost();
      }
      saveActiveImageState();
    }

    // ---- UX #3: TOC Scrollspy + In-Doc Anchor History ----
    function findHeadingElement(id) {
      return findAnchorTarget(el('content'), id);
    }

    function scrollActiveTocIntoView() {
      if (!activeTocId || !document.body.classList.contains('toc-open')) return;
      const sidebar = el('tocSidebar');
      if (!sidebar) return;
      const entry = tocEntries.find((it) => it.id === activeTocId);
      const activeLink = entry ? entry.link : null;
      if (!activeLink) return;
      const sRect = sidebar.getBoundingClientRect();
      const lRect = activeLink.getBoundingClientRect();
      if (lRect.top < sRect.top + 12) {
        sidebar.scrollTop += lRect.top - sRect.top - 12;
      } else if (lRect.bottom > sRect.bottom - 12) {
        sidebar.scrollTop += lRect.bottom - sRect.bottom + 12;
      }
    }

    function setActiveTocLink(id) {
      if (activeTocId === id) return;
      activeTocId = id;
      for (let i = 0; i < tocEntries.length; i++) {
        const entry = tocEntries[i];
        const match = entry.id === id;
        entry.link.classList.toggle('toc-active', match);
        if (match) {
          entry.link.setAttribute('aria-current', 'location');
        } else {
          entry.link.removeAttribute('aria-current');
        }
      }
      scrollActiveTocIntoView();
    }

    function updateTocScrollspy() {
      scrollspyRaf = 0;
      if (isImageTabNow() || isCodeTabNow() || !tocEntries.length) return;
      if (typeof document !== 'undefined' && !document.body.classList.contains('toc-open')) return;

      const scrollEl = cfg.scrollContainer;
      const topEdge = scrollEl ? scrollEl.getBoundingClientRect().top : (document.body.classList.contains('has-tabs') ? 72 : 40);
      const bottomEdge = scrollEl ? scrollEl.getBoundingClientRect().bottom : window.innerHeight;
      const threshold = topEdge + 28;
      let currentId = null;
      let firstVisibleId = null;
      let lastVisibleEntry = null;

      for (let i = 0; i < tocEntries.length; i++) {
        const rect = tocEntries[i].heading.getBoundingClientRect();
        if (rect.width === 0 && rect.height === 0) continue;
        if (firstVisibleId === null) firstVisibleId = tocEntries[i].id;
        lastVisibleEntry = tocEntries[i];
        if (rect.top <= threshold) {
          currentId = tocEntries[i].id;
        }
      }

      if (!currentId && firstVisibleId) {
        currentId = firstVisibleId;
      }

      const scrollHeight = scrollEl ? scrollEl.scrollHeight : document.documentElement.scrollHeight;
      const viewHeight = scrollEl ? scrollEl.clientHeight : window.innerHeight;
      const hasOverflow = scrollHeight > viewHeight + 24;
      const nearBottom = hasOverflow && getScrollY() + viewHeight >= scrollHeight - 4;
      if (nearBottom && lastVisibleEntry) {
        if (lastVisibleEntry.heading.getBoundingClientRect().top < bottomEdge) {
          currentId = lastVisibleEntry.id;
        }
      }

      setActiveTocLink(currentId);
    }

    function scheduleTocScrollspy() {
      if (scrollspyRaf) return;
      if (typeof requestAnimationFrame === 'function') {
        scrollspyRaf = requestAnimationFrame(updateTocScrollspy);
      } else {
        updateTocScrollspy();
      }
    }

    function refreshTocScrollspy() {
      tocEntries = [];
      activeTocId = null;
      const tocList = el('tocList');
      if (!tocList || isImageTabNow() || isCodeTabNow()) return;

      const links = tocList.querySelectorAll('a[href^="#"]');
      links.forEach((link) => {
        const raw = link.getAttribute('href') || '';
        const heading = findHeadingElement(raw.slice(1));
        if (heading) {
          tocEntries.push({ id: heading.id || safeDecode(raw.slice(1)), heading, link });
        }
      });
      updateTocScrollspy();
    }

    function syncNavButtonsUi() {
      const tabId = getActiveTabIdNow();
      const isImg = currentKind === 'image' || isImageTabNow();
      const localBack = !isImg && anchorHistory.canBack(tabId);
      const localFwd = !isImg && anchorHistory.canForward(tabId);
      const backBtn = el('btnBack');
      const fwdBtn = el('btnForward');

      if (backBtn) {
        backBtn.disabled = !(hostNavState.canBack || localBack);
        const label = localBack
          ? '이전 위치로 돌아가기'
          : isImg && hostNavState.canBack
          ? (hostNavState.backTitle ? `문서로 돌아가기: ${hostNavState.backTitle}` : '문서로 돌아가기')
          : hostNavState.backTitle
          ? `이전 문서: ${hostNavState.backTitle}`
          : '이전 문서';
        if (typeof backBtn.setAttribute === 'function') backBtn.setAttribute('aria-label', label);
        if (backBtn.dataset.tipMode === 'pill') {
          backBtn.dataset.tip = label;
          backBtn.dataset.key = 'Alt+←';
          backBtn.removeAttribute('title');
        } else {
          backBtn.title = `${label} (Alt+←)`;
        }
      }
      if (fwdBtn) {
        fwdBtn.disabled = !(hostNavState.canForward || localFwd);
        const label = localFwd
          ? '다음 위치로 이동'
          : hostNavState.forwardTitle
          ? `다음 문서: ${hostNavState.forwardTitle}`
          : '다음 문서';
        if (typeof fwdBtn.setAttribute === 'function') fwdBtn.setAttribute('aria-label', label);
        if (fwdBtn.dataset.tipMode === 'pill') {
          fwdBtn.dataset.tip = label;
          fwdBtn.dataset.key = 'Alt+→';
          fwdBtn.removeAttribute('title');
        } else {
          fwdBtn.title = `${label} (Alt+→)`;
        }
      }
    }

    function setHostNavState(canBack, backTitle, canForward, forwardTitle) {
      hostNavState = {
        canBack: !!canBack,
        backTitle: backTitle || '',
        canForward: !!canForward,
        forwardTitle: forwardTitle || '',
      };
      syncNavButtonsUi();
    }

    function jumpToAnchor(frag, smooth) {
      if (typeof cfg.onProgrammaticScroll === 'function') cfg.onProgrammaticScroll();
      const targetId = frag === null || frag === undefined ? '' : String(frag);
      const targetEl = targetId ? findHeadingElement(targetId) : null;
      if (!targetEl) {
        if (targetId === '' || targetId.toLowerCase() === 'top') {
          const tabId = getActiveTabIdNow();
          anchorHistory.push(tabId, getScrollY());
          setScrollY(0, smooth !== false);
          syncNavButtonsUi();
          scheduleTocScrollspy();
          return true;
        }
        return false;
      }

      const tabId = getActiveTabIdNow();
      anchorHistory.push(tabId, getScrollY());
      if (typeof cfg.scrollToFragment === 'function') {
        cfg.scrollToFragment(targetId, smooth !== false);
      } else {
        targetEl.scrollIntoView({ behavior: smooth !== false ? 'smooth' : 'auto', block: 'start' });
      }
      setActiveTocLink(targetEl.id || targetId);
      syncNavButtonsUi();
      return true;
    }

    function goBackOrPost() {
      if (typeof cfg.onProgrammaticScroll === 'function') cfg.onProgrammaticScroll();
      const tabId = getActiveTabIdNow();
      if (!isImageTabNow() && anchorHistory.canBack(tabId)) {
        const prevY = anchorHistory.popBack(tabId, getScrollY());
        if (prevY !== null) {
          setScrollY(prevY, true);
          syncNavButtonsUi();
          scheduleTocScrollspy();
          return true;
        }
      }
      post('back', { scroll_y: getScrollY() });
      return false;
    }

    function goForwardOrPost() {
      if (typeof cfg.onProgrammaticScroll === 'function') cfg.onProgrammaticScroll();
      const tabId = getActiveTabIdNow();
      if (!isImageTabNow() && anchorHistory.canForward(tabId)) {
        const nextY = anchorHistory.popForward(tabId, getScrollY());
        if (nextY !== null) {
          setScrollY(nextY, true);
          syncNavButtonsUi();
          scheduleTocScrollspy();
          return true;
        }
      }
      post('forward', { scroll_y: getScrollY() });
      return false;
    }

    // ---- UX #4: Tab Context Menu + Welcome Recent Files ----
    function setTabs(tabs) {
      tabsList = Array.isArray(tabs) ? tabs.slice() : [];
      tabsById.clear();
      let foundActive = null;
      for (let i = 0; i < tabsList.length; i++) {
        const t = tabsList[i];
        tabsById.set(String(t.id), t);
        if (t.active) foundActive = t;
      }
      if (foundActive) {
        activeTabId = foundActive.id;
      }
      if (tabsList.length > 0) {
        const liveIds = tabsList.map((t) => t.id);
        imageStates.prune(liveIds);
        anchorHistory.prune(liveIds);
      }
    }

    function openTabContextMenu(tabItemEl, clientX, clientY) {
      if (!tabItemEl) return false;
      const rawId = tabItemEl.dataset.tabId;
      const tab = tabsById.get(String(rawId)) || {
        id: rawId ? Number(rawId) : null,
        title: tabItemEl.querySelector('.tab-label')?.textContent || '',
        path_display: tabItemEl.title || '',
      };
      const pathStr = tab.path_display || '';
      const local = typeof tab.is_local === 'boolean' ? tab.is_local : isLocalPath(pathStr);
      const hasOthers = tabsList.length > 1 || (tabItemEl.parentElement?.querySelectorAll('.tab-item').length || 0) > 1;

      openCtxMenu(clientX, clientY, [
        {
          label: '경로 복사',
          disabled: !pathStr,
          action: () => copyText(pathStr, '경로 복사됨'),
        },
        {
          label: '탐색기에서 열기',
          disabled: !local,
          action: () => post('reveal_in_explorer', { tab_id: tab.id, path: pathStr }),
        },
        {
          label: '새 창으로 분리',
          disabled: !local || !hasOthers,
          action: () =>
            post('open_new_window', {
              tab_id: tab.id,
              ...(tab.url ? { url: tab.url } : {}),
              detach: true,
            }),
        },
        { sep: true },
        {
          label: '다른 탭 모두 닫기',
          disabled: !hasOthers,
          action: () => post('close_other_tabs', { tab_id: tab.id, scroll_y: getScrollY() }),
        },
        {
          label: '닫기',
          hint: 'Ctrl+W',
          action: () => post('close_tab', { tab_id: tab.id, scroll_y: getScrollY() }),
        },
      ]);
      return true;
    }

    function renderRecentFiles(items, containerOverride) {
      const normalized = Array.isArray(items)
        ? items
            .map((entry) => {
              if (typeof entry === 'string') {
                const parts = splitDirAndName(entry);
                return { title: parts.name, path: entry, dir: parts.dir };
              }
              if (entry && typeof entry.path === 'string' && entry.path.trim()) {
                const parts = splitDirAndName(entry.path);
                return {
                  title: entry.title || parts.name,
                  path: entry.path,
                  dir: parts.dir,
                };
              }
              return null;
            })
            .filter(Boolean)
        : [];

      let host = containerOverride || el('recentContainer');
      const content = el('content');

      if (!host && content) {
        host = content.querySelector('.mdview-recent-section');
        if (!host && normalized.length > 0) {
          const welcome = content.querySelector('.welcome');
          if (welcome) {
            host = document.createElement('section');
            host.className = 'mdview-recent-section';
            host.setAttribute('aria-label', '최근 연 파일');
            welcome.insertAdjacentElement('afterend', host);
          }
        }
      }

      if (!host) return false;
      host.innerHTML = '';

      if (normalized.length === 0) {
        host.hidden = true;
        return false;
      }

      host.hidden = false;
      if (!host.classList.contains('mdview-recent-section')) {
        host.classList.add('mdview-recent-section');
      }

      const heading = document.createElement('div');
      heading.className = 'mdview-recent-heading';
      heading.textContent = '최근 파일';
      host.appendChild(heading);

      const list = document.createElement('ul');
      list.className = 'mdview-recent-list';

      normalized.forEach((item) => {
        const li = document.createElement('li');
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'mdview-recent-item';
        btn.title = item.path;

        const titleSpan = document.createElement('span');
        titleSpan.className = 'mdview-recent-title';
        titleSpan.textContent = item.title;
        btn.appendChild(titleSpan);

        if (item.dir) {
          const dirSpan = document.createElement('span');
          dirSpan.className = 'mdview-recent-dir';
          dirSpan.textContent = item.dir;
          btn.appendChild(dirSpan);
        }

        btn.addEventListener('click', () => {
          post('open_recent_file', { path: item.path });
        });

        li.appendChild(btn);
        list.appendChild(li);
      });

      host.appendChild(list);
      return true;
    }

    // ---- UX #7: Lazy On-Demand Mermaid 11 + KaTeX 0.16 ----
    const MATH_SKIP_SELECTOR =
      'code, pre, a, script, style, textarea, kbd, svg, .katex, .mdview-mermaid, .mdview-mermaid-error, .mdview-math-block, .mdview-math-inline, .mdview-math-display, .copy-code-btn, .code-gutter';

    function extractCodeBlockSource(blockEl) {
      const codeEl = blockEl.tagName === 'CODE' ? blockEl : blockEl.querySelector('code');
      if (codeEl) return codeEl.textContent || '';
      const clone = blockEl.cloneNode(true);
      clone.querySelectorAll('.copy-code-btn').forEach((n) => n.remove());
      return clone.textContent || '';
    }

    function richCodeTarget(node) {
      const parent = node.parentElement;
      return node.tagName === 'CODE' && parent?.tagName === 'PRE' &&
        Array.from(parent.childNodes).every((child) =>
          child === node || (child.nodeType === 3 && !child.nodeValue.trim()))
        ? parent : node;
    }

    function findRichBlocks(content, language) {
      if (!content) return [];
      const blocks = [];
      content.querySelectorAll('pre').forEach((pre) => {
        if ((pre.getAttribute('lang') || '').toLowerCase() !== language) return;
        // Explicitly tagged code is handled below. A mixed fence may still
        // contain a rendered block on the next pass.
        if (pre.querySelector('code.language-math, code.language-mermaid, .mdview-math-block, .mdview-math-inline, .mdview-mermaid, .mdview-mermaid-error')) return;
        const code = pre.querySelector('code');
        blocks.push(code ? richCodeTarget(code) : pre);
      });
      content.querySelectorAll('code.language-' + language).forEach((node) => {
        blocks.push(richCodeTarget(node));
      });
      return blocks;
    }

    function extractPureDisplayParagraphExpr(p) {
      if (!p || p.tagName !== 'P') return null;
      let combined = '';
      for (let i = 0; i < p.childNodes.length; i++) {
        const n = p.childNodes[i];
        if (n.nodeType === 3) {
          combined += n.nodeValue || '';
        } else if (n.nodeType === 1 && n.tagName === 'BR') {
          combined += '\n';
        } else {
          return null;
        }
      }
      const trimmed = combined.trim();
      if (trimmed.length < 5 || !trimmed.startsWith('$$') || !trimmed.endsWith('$$')) return null;
      if (trimmed.startsWith('$$$') || trimmed.endsWith('$$$')) return null;
      const inner = trimmed.slice(2, -2);
      if (findNextUnescapedDoubleDollar(inner, 0) >= 0) return null;
      const expr = inner.trim();
      return expr.length > 0 ? expr : null;
    }

    function collectMathTextNodes(content) {
      const nodes = [];
      if (!content || typeof document.createTreeWalker !== 'function') return nodes;
      const walker = document.createTreeWalker(content, NodeFilter.SHOW_TEXT, {
        acceptNode(node) {
          const val = node.nodeValue;
          if (!val || val.indexOf('$') < 0) return NodeFilter.FILTER_REJECT;
          const parent = node.parentElement;
          if (!parent || parent.closest(MATH_SKIP_SELECTOR)) return NodeFilter.FILTER_REJECT;
          return NodeFilter.FILTER_ACCEPT;
        },
      });
      let n;
      while ((n = walker.nextNode())) {
        if (hasMathInText(n.nodeValue)) {
          nodes.push(n);
        }
      }
      return nodes;
    }

    function hasMathContent(content) {
      if (!content) return false;
      if (content.querySelector('[data-math-style]')) return true;
      if (findRichBlocks(content, 'math').length > 0) return true;
      if (!enableTextMathFallback) return false;
      const paragraphs = content.querySelectorAll('p');
      for (let i = 0; i < paragraphs.length; i++) {
        if (extractPureDisplayParagraphExpr(paragraphs[i])) return true;
      }
      return collectMathTextNodes(content).length > 0;
    }

    function replaceRichElement(original, replacement, inner) {
      // One vendor can finish rendering while another still needs the UMD shield.
      const anchor = (original.id || umdSeen.has(original)) ? original : inner;
      if (anchor?.id) replacement.id = anchor.id;
      else if (umdSeen.has(anchor)) umdReplacements.set(anchor, replacement);
      original.replaceWith(replacement);
    }

    function renderMermaidElements(containers, isStillValid) {
      const job = mermaidRenderQueue.then(() => renderMermaidBatch(containers, isStillValid));
      // A failed batch must not block subsequent documents or theme changes.
      mermaidRenderQueue = job.catch(() => {});
      return job;
    }

    function showMermaidError(box, label, err) {
      box.className = 'mdview-mermaid-error';
      box.innerHTML = '';
      const msg = document.createElement('div');
      msg.className = 'mdview-mermaid-error-msg';
      msg.textContent = `${label}: ${err?.message || String(err)}`;
      const pre = document.createElement('pre');
      const code = document.createElement('code');
      code.textContent = box.__mdviewMermaidSource || '';
      pre.appendChild(code);
      box.appendChild(msg);
      box.appendChild(pre);
    }

    async function renderMermaidBatch(containers, isStillValid) {
      const mermaid = typeof window !== 'undefined' ? window.mermaid : null;
      if (!mermaid || !containers.length || !isStillValid()) return;
      const mmdTheme = isDark() ? 'dark' : 'default';
      try {
        await mermaid.initialize({
          securityLevel: 'strict',
          startOnLoad: false,
          theme: mmdTheme,
        });
      } catch (err) {
        if (!isStillValid()) return;
        for (const box of containers) {
          if (box.isConnected) showMermaidError(box, 'Mermaid를 초기화할 수 없습니다', err);
        }
        return;
      }

      for (let i = 0; i < containers.length; i++) {
        if (!isStillValid()) return;
        const box = containers[i];
        if (!box.isConnected) continue;
        const source = box.__mdviewMermaidSource || '';
        const svgId = `${mermaidIdPrefix}${++mermaidSeq}`;
        try {
          const res = await mermaid.render(svgId, source);
          if (!isStillValid() || !box.isConnected) {
            document.getElementById(`d${svgId}`)?.remove();
            document.getElementById(svgId)?.remove();
            return;
          }
          box.className = 'mdview-mermaid';
          box.innerHTML = res && typeof res.svg === 'string' ? res.svg : '';
          if (res && typeof res.bindFunctions === 'function') {
            res.bindFunctions(box);
          }
        } catch (err) {
          document.getElementById(`d${svgId}`)?.remove();
          document.getElementById(svgId)?.remove();
          if (!isStillValid() || !box.isConnected) return;
          showMermaidError(box, 'Mermaid 구문 오류', err);
        }
      }
    }

    async function renderMermaidIfNeeded(content, token) {
      const blocks = findRichBlocks(content, 'mermaid');
      if (!blocks.length) return;

      const themeTok = ++mermaidThemeToken;
      await loadScriptOnce(`${vendorBase}/mermaid.min.js`);
      if (token !== renderToken || themeTok !== mermaidThemeToken) return;
      if (!window.mermaid || typeof window.mermaid.render !== 'function') return;

      const containers = [];
      blocks.forEach((pre) => {
        if (!pre.isConnected) return;
        const source = extractCodeBlockSource(pre).trim();
        const div = document.createElement('div');
        div.className = 'mdview-mermaid';
        div.__mdviewMermaidSource = source;
        replaceRichElement(pre, div, pre.querySelector('code'));
        containers.push(div);
      });

      await renderMermaidElements(containers, () => token === renderToken && themeTok === mermaidThemeToken);
      if (token === renderToken) scheduleTocScrollspy();
    }

    async function rerenderMermaidForTheme() {
      const content = el('content');
      if (!content || isImageTabNow() || isCodeTabNow()) return;
      const rendered = Array.from(content.querySelectorAll('.mdview-mermaid, .mdview-mermaid-error')).filter(
        (n) => typeof n.__mdviewMermaidSource === 'string'
      );
      if (!rendered.length) return;
      const docToken = renderToken;
      const themeTok = ++mermaidThemeToken;
      if (!window.mermaid) {
        await loadScriptOnce(`${vendorBase}/mermaid.min.js`);
      }
      if (docToken !== renderToken || themeTok !== mermaidThemeToken) return;
      await renderMermaidElements(rendered, () => docToken === renderToken && themeTok === mermaidThemeToken);
      if (docToken === renderToken && themeTok === mermaidThemeToken && typeof cfg.onRichContentRendered === 'function') {
        cfg.onRichContentRendered();
      }
    }

    function renderKatexString(expr, displayMode) {
      const katex = typeof window !== 'undefined' ? window.katex : null;
      if (!katex || typeof katex.renderToString !== 'function') return null;
      try {
        return katex.renderToString(expr, {
          displayMode: !!displayMode,
          throwOnError: false,
          strict: 'ignore',
          trust: false,
        });
      } catch {
        return null;
      }
    }

    async function renderKatexIfNeeded(content, token) {
      if (!hasMathContent(content)) return;

      await Promise.all([
        loadStylesheetOnce(`${vendorBase}/katex.min.css`),
        loadScriptOnce(`${vendorBase}/katex.min.js`),
      ]);
      if (token !== renderToken || !content.isConnected) return;

      // 0. Comrak native math nodes (<span/code data-math-style="inline|display">)
      const nativeMathNodes = Array.from(content.querySelectorAll('[data-math-style]'));
      nativeMathNodes.forEach((node) => {
        if (!node.isConnected) return;
        const style = node.getAttribute('data-math-style');
        const displayMode = style === 'display';
        const src = (node.textContent || '').trim();
        if (!src) return;
        const html = renderKatexString(src, displayMode);
        if (html === null) return;
        if (displayMode) {
          const div = document.createElement('div');
          div.className = 'mdview-math-block';
          div.innerHTML = html;
          const parent = node.parentElement;
          // Comrak marks both the fence and its code. Remove the fence before pass 1.
          const soleChild = parent?.tagName === 'P' && parent.childNodes.length === 1 && parent.firstChild === node;
          replaceRichElement(soleChild ? parent : richCodeTarget(node), div, node);
        } else {
          const span = document.createElement('span');
          span.className = 'mdview-math-inline';
          span.innerHTML = html;
          replaceRichElement(node, span);
        }
      });

      // 1. Fenced ```math blocks
      const mathBlocks = findRichBlocks(content, 'math');
      mathBlocks.forEach((pre) => {
        if (!pre.isConnected) return;
        // Pass 0 owns native equations, including mixed fences and failed renders.
        if (pre.getAttribute('data-math-style') ||
            pre.querySelector('[data-math-style], .mdview-math-block, .mdview-math-inline')) return;
        const src = extractCodeBlockSource(pre).trim();
        const html = renderKatexString(src, true);
        if (html === null) return;
        const div = document.createElement('div');
        div.className = 'mdview-math-block';
        div.innerHTML = html;
        replaceRichElement(pre, div, pre.querySelector('code'));
      });

      if (enableTextMathFallback) {
        // 2. Pure $$...$$ display paragraphs (including <br> soft breaks)
        const paragraphs = Array.from(content.querySelectorAll('p'));
        paragraphs.forEach((p) => {
          if (!p.isConnected) return;
          const expr = extractPureDisplayParagraphExpr(p);
          if (!expr) return;
          const html = renderKatexString(expr, true);
          if (html === null) return;
          const div = document.createElement('div');
          div.className = 'mdview-math-block';
          div.innerHTML = html;
          replaceRichElement(p, div);
        });

        // 3. Remaining text nodes ($$...$$ and strict inline $...$)
        const textNodes = collectMathTextNodes(content);
        textNodes.forEach((node) => {
          if (!node.isConnected) return;
          const raw = node.nodeValue || '';
          const tokens = scanMathTokens(raw);
          if (!tokens.length) return;

          const frag = document.createDocumentFragment();
          let cursor = 0;
          for (let i = 0; i < tokens.length; i++) {
            const tok = tokens[i];
            if (tok.start > cursor) {
              frag.appendChild(document.createTextNode(raw.slice(cursor, tok.start)));
            }
            const html = renderKatexString(tok.expr, tok.type === 'display');
            if (html === null) {
              frag.appendChild(document.createTextNode(tok.raw));
            } else {
              const span = document.createElement('span');
              span.className = tok.type === 'display' ? 'mdview-math-display' : 'mdview-math-inline';
              span.innerHTML = html;
              frag.appendChild(span);
            }
            cursor = tok.end;
          }
          if (cursor < raw.length) {
            frag.appendChild(document.createTextNode(raw.slice(cursor)));
          }
          node.parentNode.replaceChild(frag, node);
        });
      }

      if (token === renderToken) scheduleTocScrollspy();
    }

    function renderRichContent() {
      const token = ++renderToken;
      const content = el('content');
      if (!content || isImageTabNow() || isCodeTabNow() || !hasDoc) {
        return Promise.resolve();
      }
      return Promise.all([
        renderMermaidIfNeeded(content, token).catch(() => {}),
        renderKatexIfNeeded(content, token).catch(() => {}),
      ]).then(() => {
        if (token === renderToken && typeof cfg.onRichContentRendered === 'function') {
          cfg.onRichContentRendered();
        }
      });
    }

    // ---- Unified Event Handlers & Lifecycle Hooks ----
    function handleContextMenu(e) {
      const tabbarEl = el('tabbar');
      const tabItem = tabbarEl && tabbarEl.contains(e.target) ? e.target?.closest?.('.tab-item') : null;
      if (tabItem) {
        e.preventDefault();
        e.stopPropagation();
        return openTabContextMenu(tabItem, e.clientX, e.clientY);
      }

      const titleEl = el('docTitle');
      if (titleEl && (e.target === titleEl || titleEl.contains(e.target))) {
        if (currentPathDisplay) {
          e.preventDefault();
          e.stopPropagation();
          return openTitleContextMenu(e.clientX, e.clientY);
        }
      }

      const themeBtn = el('btnTheme');
      if (themeBtn && (e.target === themeBtn || themeBtn.contains(e.target))) {
        e.preventDefault();
        e.stopPropagation();
        return openThemeMenu(e.clientX, e.clientY);
      }

      return false;
    }

    function handleWheel(e) {
      if (!e.ctrlKey) return false;
      if (isImageTabNow()) {
        // Prevent Chromium browser zoom while on image tab; image viewport handles its own wheel
        e.preventDefault();
        return false;
      }
      e.preventDefault();
      if (!e.deltaY) return true;

      if (e.deltaMode === 0 && Math.abs(e.deltaY) < 20) {
        wheelZoomAccum += e.deltaY;
        clearTimeout(wheelZoomResetTimer);
        wheelZoomResetTimer = setTimeout(() => {
          wheelZoomAccum = 0;
        }, 200);
        if (Math.abs(wheelZoomAccum) < 25) return true;
        const step = wheelZoomAccum < 0 ? docZoomStep : -docZoomStep;
        wheelZoomAccum = 0;
        stepDocZoom(step);
        return true;
      }

      wheelZoomAccum = 0;
      stepDocZoom(e.deltaY < 0 ? docZoomStep : -docZoomStep);
      return true;
    }

    function handleKeydown(e) {
      if (e.isComposing || e.keyCode === 229) return false;
      const inInput =
        document.activeElement &&
        (document.activeElement.tagName === 'INPUT' ||
          document.activeElement.tagName === 'TEXTAREA' ||
          document.activeElement.isContentEditable);

      // UX #4: Ctrl+Shift+T -> reopen closed tab (takes priority over Ctrl+T theme toggle)
      if (e.ctrlKey && e.shiftKey && !e.altKey && !e.metaKey && e.key.toLowerCase() === 't') {
        e.preventDefault();
        e.stopImmediatePropagation();
        post('reopen_closed_tab', { scroll_y: getScrollY() });
        return true;
      }

      // UX #2: ArrowLeft / ArrowRight sibling image gallery navigation
      if (isImageTabNow() && !inInput && !e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
        if (['ctxMenu', 'editMenu', 'findOptsPop', 'findBar'].some((key) => el(key)?.classList.contains('open'))) {
          return false;
        }
        if (e.key === 'ArrowLeft') {
          if (navigateGallery(-1)) {
            e.preventDefault();
            return true;
          }
        } else if (e.key === 'ArrowRight') {
          if (navigateGallery(1)) {
            e.preventDefault();
            return true;
          }
        }
      }

      return false;
    }

    function beforeRenderState() {
      if (isImageTabNow() && activeTabId !== null) {
        saveActiveImageState(activeTabId);
      }
    }

    function onRenderState(data) {
      if (!data) return null;
      if (umdStashDepth > 0) stashUmdIds();

      hasDoc = !!data.has_doc;
      currentKind = data.kind || (hasDoc ? 'markdown' : 'empty');

      if (Array.isArray(data.tabs)) {
        setTabs(data.tabs);
      }
      if (data.active_tab_id !== undefined && data.active_tab_id !== null) {
        activeTabId = data.active_tab_id;
      }

      const activeTab = activeTabId !== null ? tabsById.get(String(activeTabId)) : null;
      const resolvedPath =
        data.path_display ||
        data.image?.path_display ||
        activeTab?.path_display ||
        '';
      syncTitlePath(hasDoc ? resolvedPath : '');

      anchorHistory.syncDocument(getActiveTabIdNow(), `${currentKind}:${resolvedPath || data.title || ''}`);
      setHostNavState(!!data.can_back, data.back_title || '', !!data.can_forward, data.forward_title || '');

      if (currentKind === 'image' && data.image) {
        tocEntries = [];
        activeTocId = null;
        ensureImageToolbarControls();
        const result = restoreImageTabState(getActiveTabIdNow(), data.image, data);
        renderToken++;
        return result;
      }

      if (galleryList.length) setImageGallery([], -1);
      if (!hasDoc && Array.isArray(data.recent_files)) {
        renderRecentFiles(data.recent_files);
      }

      refreshTocScrollspy();
      renderRichContent();
      return null;
    }

    function onLiveUpdate() {
      if (umdStashDepth > 0) stashUmdIds();
      refreshTocScrollspy();
      renderRichContent();
    }

    function init(initialState) {
      attach();
      const initData = initialState || {};
      hasDoc = initData.has_doc !== undefined ? !!initData.has_doc : document.body.classList.contains('has-doc');
      currentKind =
        initData.kind ||
        (document.body.classList.contains('is-image-tab')
          ? 'image'
          : document.body.classList.contains('is-code-tab')
          ? 'code'
          : hasDoc
          ? 'markdown'
          : 'empty');

      if (Array.isArray(initData.tabs)) setTabs(initData.tabs);
      if (initData.active_tab_id !== undefined) activeTabId = initData.active_tab_id;

      applyDocZoom(false);
      applyTheme({ toast: false });
      ensureImageToolbarControls();
      syncTitlePath(initData.path_display || '');
      anchorHistory.syncDocument(getActiveTabIdNow(), `${currentKind}:${initData.path_display || document.title || ''}`);
      syncNavButtonsUi();

      if (currentKind === 'image' && initData.image) {
        restoreImageTabState(getActiveTabIdNow(), initData.image, initData);
      } else if (!hasDoc && Array.isArray(initData.recent_files)) {
        renderRecentFiles(initData.recent_files);
      } else if (hasDoc && currentKind === 'markdown') {
        refreshTocScrollspy();
        renderRichContent();
      }
    }

    function addListener(target, type, fn, options) {
      if (!target) return;
      target.addEventListener(type, fn, options);
      cleanups.push(() => target.removeEventListener(type, fn, options));
    }

    function attach() {
      if (attached || typeof window === 'undefined' || typeof document === 'undefined') return;
      attached = true;

      ensureImageToolbarControls();

      // UX #2: Cursor-centered wheel zoom across entire image stage (including edge nav zones)
      if (cfg.bindImageWheel !== false) {
        addListener(el('imageStage') || el('imageViewport'), 'wheel', handleImageWheel, { passive: false });
      }

      // UX #3: TOC scrollspy on scroll container (or window) & resize
      addListener(cfg.scrollContainer || window, 'scroll', scheduleTocScrollspy, { passive: true });
      addListener(window, 'resize', scheduleTocScrollspy, { passive: true });

      // UX #5: Ctrl+Wheel doc zoom
      addListener(window, 'wheel', handleWheel, { passive: false });

      // UX #2 + #4: Keyboard shortcuts (capture phase so Ctrl+Shift+T precedes Ctrl+T)
      addListener(window, 'keydown', handleKeydown, { capture: true });

      // UX #4 + #5 + #6: Context menus on .tab-item, #doc-title, #btn-theme (capture phase)
      if (cfg.bindContextMenu !== false) {
        addListener(document, 'contextmenu', handleContextMenu, { capture: true });
      }

      // UX #5: Click doc title to copy file path (let double-click bubble to maximize window)
      const titleEl = el('docTitle');
      if (titleEl) {
        addListener(titleEl, 'mousedown', (e) => {
          if (e.button === 0 && e.detail === 1 && currentPathDisplay) {
            e.stopPropagation();
          }
        });
        addListener(titleEl, 'click', (e) => {
          if (e.button === 0 && e.detail === 1 && currentPathDisplay) {
            e.stopPropagation();
            copyText(currentPathDisplay, '경로 복사됨');
          }
        });
      }

      // UX #6: OS color-scheme live listener
      if (window.matchMedia) {
        const mq = window.matchMedia('(prefers-color-scheme: dark)');
        const onSchemeChange = () => {
          if (themeMode === 'auto') applyTheme({ toast: false });
        };
        if (typeof mq.addEventListener === 'function') {
          mq.addEventListener('change', onSchemeChange);
          cleanups.push(() => mq.removeEventListener('change', onSchemeChange));
        }
      }
    }

    function destroy() {
      while (cleanups.length) {
        const fn = cleanups.pop();
        try {
          fn();
        } catch {}
      }
      if (scrollspyRaf && typeof cancelAnimationFrame === 'function') cancelAnimationFrame(scrollspyRaf);
      clearTimeout(wheelZoomResetTimer);
      attached = false;
    }

    return {
      // Lifecycle
      init,
      attach,
      destroy,
      beforeRenderState,
      onRenderState,
      onLiveUpdate,
      setTabs,
      el,

      // UX #2: Pro Image Viewer
      handleImageWheel,
      toggleCheckerboard,
      saveActiveImageState,
      restoreImageTabState,
      onImageLoaded,
      setImageGallery,
      collectMarkdownGallery,
      navigateGallery,
      resetGalleryNav,
      retryGalleryStep,
      imageStates,

      // UX #3: TOC Scrollspy + In-Doc Anchor History
      refreshTocScrollspy,
      updateTocScrollspy,
      scrollActiveTocIntoView,
      jumpToAnchor,
      goBackOrPost,
      goForwardOrPost,
      canGoBack: () => hostNavState.canBack || (!isImageTabNow() && anchorHistory.canBack(getActiveTabIdNow())),
      canGoForward: () => hostNavState.canForward || (!isImageTabNow() && anchorHistory.canForward(getActiveTabIdNow())),
      setHostNavState,
      syncNavButtonsUi,
      anchorHistory,

      // UX #4: Tab Context Menu + Recent Files
      openTabContextMenu,
      renderRecentFiles,

      // UX #5: Doc Zoom + Title Path Actions
      getDocZoom: () => docZoom,
      setDocZoom,
      stepDocZoom,
      resetDocZoom,
      applyDocZoom,
      syncTitlePath,
      openTitleContextMenu,

      // UX #6: 3-State Theme
      getTheme: () => themeMode,
      isDark,
      setTheme,
      toggleTheme,
      applyTheme,
      openThemeMenu,

      // UX #7: Lazy Mermaid + KaTeX
      renderRichContent,
      rerenderMermaidForTheme,
      hasMathContent,

      // Event hooks (usable manually if bind* flags are disabled)
      handleContextMenu,
      handleWheel,
      handleKeydown,
    };
  }

  return {
    DEFAULT_VENDOR_BASE,
    DEFAULT_IDS,
    THEME_MODES,
    THEME_LABELS,
    normalizeTabKey,
    safeDecode,
    findAnchorTarget,
    isLocalPath,
    splitDirAndName,
    clampDocZoom,
    formatZoomPercent,
    computeCursorZoom,
    createImageStateStore,
    createAnchorHistory,
    normalizeThemeMode,
    resolveEffectiveDark,
    nextThemeToggle,
    nextThemeCycle,
    getThemeTooltip,
    isEscapedAt,
    isStrictInlineMathExpr,
    scanMathTokens,
    hasMathInText,
    createMdviewUx,
  };
});
