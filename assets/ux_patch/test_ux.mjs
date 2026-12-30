import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const uxJsPath = path.join(__dirname, 'ux.js');
const uxCssPath = path.join(__dirname, 'ux.css');

const require = createRequire(import.meta.url);
const ux = require('./ux.js');

// Exercise the viewer script directly, undoing Rust format! escapes without building the app.
const viewerScript = fs.readFileSync(path.join(__dirname, '../../src/template.rs'), 'utf8')
  .split('<script>').at(-1).split('</script>')[0]
  .replace(/\{\{|\}\}|\{[a-z_0-9]+\}/gi, (token) => token.length === 2 ? token[0] : 'null');

function viewerSection(start, end) {
  const i = viewerScript.indexOf(start);
  const j = viewerScript.indexOf(end, i + start.length);
  assert.ok(i >= 0 && j > i, start);
  return viewerScript.slice(i, j);
}

test('the inline viewer script parses after Rust format substitution', () => {
  new vm.Script(viewerScript, { filename: 'template.rs' });
});

test('whole-word Find retries overlaps, respects Unicode neighbors and bounds long queries', () => {
  const input = {};
  const text = { nodeType: 3, parentElement: { tagName: 'P' } };
  const context = {
    isImageTab: false,
    ui: (id) => id === 'mdview-ui-find-input' ? input : {},
    NodeFilter: { SHOW_TEXT: 4, SHOW_ELEMENT: 1 },
    Node: { ELEMENT_NODE: 1 },
    document: {
      createTreeWalker() {
        const nodes = [text];
        return { nextNode: () => nodes.shift() };
      },
      createRange: () => ({
        setStart(_node, offset) { this.start = offset; },
        setEnd(_node, offset) { this.end = offset; },
      }),
    },
    paintFindHighlights() {},
  };
  const find = vm.runInNewContext(
    viewerSection('const findInputEl =', 'function closeFindOpts') +
    viewerSection('function isWordBoundaryChar', 'function scrollRangeIntoView') +
    viewerSection('const FIND_BLOCK_TAGS =', 'function stepFind') +
    'findOpen = findWholeWord = true; () => { runFind(false); return findRanges; }', context);
  const offsets = (source, query) => {
    input.value = query;
    text.nodeValue = source;
    return Array.from(find(), (r) => [r.start, r.end]);
  };
  assert.deepEqual(offsets('za a a', 'a a'), [[3, 6]]);
  assert.deepEqual(offsets('𐐀x x𐐀 x\u0301 \u0301x', 'x'), []);
  assert.deepEqual(offsets('😀x😀', 'x'), [[2, 3]]);
  assert.deepEqual(offsets('İ a.b', 'a.b'), [[2, 5]]);
  assert.deepEqual(offsets('\u{10400} \u{10428}', '\u{10428}'), [[0, 2], [3, 5]]);
  assert.deepEqual(offsets('z𐐀 𐐨 𐐀', '𐐨 𐐨'), [[4, 9]]);
  assert.ok(input.maxLength > 0);
  assert.deepEqual(offsets('short', '['.repeat(500000)), []);
});

function eventTarget() {
  const listeners = new Map();
  return {
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, new Set());
      listeners.get(type).add(fn);
    },
    removeEventListener(type, fn) { listeners.get(type)?.delete(fn); },
    emit(type, values = {}) {
      for (const fn of [...(listeners.get(type) || [])]) {
        fn({ type, preventDefault() {}, stopPropagation() {}, ...values });
      }
    },
    count(type) { return listeners.get(type)?.size || 0; },
  };
}

function findFixture(parts, tagName = 'P', className = '') {
  const input = eventTarget();
  const window = eventTarget();
  const container = {};
  const classes = new Set(className.split(/\s+/).filter(Boolean));
  const parentElement = {
    tagName, parentElement: container,
    closest(selector) {
      const tokens = selector.split(',').map((s) => s.trim());
      return tokens.some((tok) => tok.startsWith('.')
        ? classes.has(tok.slice(1))
        : tok.toUpperCase() === tagName) ? this : null;
    },
  };
  const nodes = parts.map((part, i) => typeof part === 'string'
    ? { nodeType: 3, nodeValue: part, parentElement, i }
    : { nodeType: 1, tagName: part.tag, parentElement, i });
  const paints = [];
  let timer;
  const context = {
    window, isImageTab: false,
    ui: (id) => id === 'mdview-ui-find-input' ? input : id === 'mdview-ui-md-content' ? container : null,
    NodeFilter: { SHOW_TEXT: 4, SHOW_ELEMENT: 1, FILTER_ACCEPT: 1, FILTER_SKIP: 3, FILTER_REJECT: 2 },
    Node: { ELEMENT_NODE: 1 },
    document: {
      createTreeWalker(_root, _what, filter) {
        const accepted = nodes.filter((n) => filter.acceptNode(n) === 1);
        return { nextNode: () => accepted.shift() };
      },
      createRange: () => ({
        setStart(node, offset) { this.start = [node.i, offset]; },
        setEnd(node, offset) { this.end = [node.i, offset]; },
      }),
    },
    setTimeout(fn, ms) { assert.equal(ms, 45); return timer = fn; },
    clearTimeout() { timer = null; },
    paints,
  };
  const find = vm.runInNewContext(
    viewerSection('const findInputEl =', 'function closeFindOpts') +
    viewerSection('function isWordBoundaryChar', 'function scrollRangeIntoView') +
    viewerSection('const FIND_BLOCK_TAGS =', 'function openFindBar') +
    viewerSection("findInputEl?.addEventListener('input'", "findClearEl?.addEventListener('click'") +
    viewerSection("window.addEventListener('keydown'", '// Full SPA state switch') +
    'function paintFindHighlights() { paints.push(findIndex); } findOpen = true;' +
    '(sensitive) => { findCaseSensitive = sensitive; runFind(false); return findRanges; }', context);
  return {
    ranges(query, sensitive = false) {
      input.value = query;
      return Array.from(find(sensitive), (range) => [...range.start, ...range.end]);
    },
    step(query, key, shiftKey) {
      input.value = query;
      input.emit('input');
      assert.ok(timer);
      (key === 'F3' ? window : input).emit('keydown', { key, shiftKey });
      assert.equal(timer, null);
      return paints.splice(0);
    },
  };
}

test('reverse Enter and F3 flush pending Find to the final match in one paint', () => {
  const { step } = findFixture(['one one one']);
  for (const key of ['Enter', 'F3']) {
    assert.deepEqual(step('one', key, true), [2]);
    assert.deepEqual(step('one', key, false), [0]);
    assert.deepEqual(step('absent', key, true), [-1]);
  }
});

test('Find maps collapsed whitespace to exact UTF-16 DOM boundaries across inline nodes', () => {
  const { ranges } = findFixture(['alpha\nbeta  \t\r\n\f😀\tend']);
  assert.deepEqual(ranges('alpha beta'), [[0, 0, 0, 10]]);
  assert.deepEqual(ranges('beta 😀'), [[0, 6, 0, 18]]);
  assert.deepEqual(ranges('😀 end'), [[0, 16, 0, 22]]);
  const split = findFixture(['alpha \t', '\n', '  beta', 'tail']);
  assert.deepEqual(split.ranges('alpha beta'), [[0, 0, 2, 6]]);
  assert.deepEqual(split.ranges('alpha '), [[0, 0, 2, 2]]);
  assert.deepEqual(split.ranges('beta'), [[2, 2, 2, 6]]);
  assert.deepEqual(split.ranges('tail'), [[3, 0, 3, 4]]);
  assert.deepEqual(findFixture(['a\u00a0b']).ranges('a b'), []);
  assert.deepEqual(findFixture(['𐐀 𐐨']).ranges('𐐨', true), [[0, 3, 0, 5]]);
});

test('Find preserves pre and code whitespace and cannot concatenate across hr or br', () => {
  for (const [tag, cls] of [['PRE', ''], ['CODE', ''], ['DIV', 'code-viewer']]) {
    const { ranges } = findFixture(['alpha\n  beta'], tag, cls);
    assert.deepEqual(ranges('alpha beta'), []);
    assert.deepEqual(ranges('alpha\n  beta'), [[0, 0, 0, 12]]);
  }
  for (const tag of ['HR', 'BR']) {
    const { ranges } = findFixture(['alpha', { tag }, 'beta']);
    assert.deepEqual(ranges('alphabeta'), []);
    assert.deepEqual(ranges('alpha beta'), []);
    assert.deepEqual(ranges('beta'), [[2, 0, 2, 4]]);
  }
});

test('tab scrollbar tracks one pointer and releases capture and listeners on every exit', () => {
  const window = eventTarget();
  const tabbar = { scrollWidth: 600, clientWidth: 100, scrollLeft: 0 };
  const classes = new Set();
  let captured = null;
  const tabsTrack = {
    ...eventTarget(),
    setPointerCapture(id) { captured = id; },
    hasPointerCapture(id) { return captured === id; },
    releasePointerCapture(id) { assert.equal(captured, id); captured = null; },
    getBoundingClientRect() { return { width: 120, left: 0 }; },
  };
  vm.runInNewContext(viewerSection('let scrubPointerId', 'function animateSiblingTabFlip'), {
    window, tabsTrack, tabbar, tabThumbW: 20, hidePillTip() {},
    tabsWrap: { classList: { add: (c) => classes.add(c), remove: (c) => classes.delete(c) } },
  });
  for (const end of ['pointerup', 'pointercancel', 'lostpointercapture', 'blur']) {
    tabbar.scrollLeft = 0;
    tabsTrack.emit('pointerdown', { button: 0, pointerId: 0, clientX: 10 });
    tabsTrack.emit('pointerdown', { button: 0, pointerId: 2, clientX: 70 });
    tabsTrack.emit('pointermove', { pointerId: 2, clientX: 90 });
    for (const type of ['pointerup', 'pointercancel', 'lostpointercapture']) {
      tabsTrack.emit(type, { pointerId: 2 });
    }
    assert.equal(captured, 0);
    assert.equal(tabbar.scrollLeft, 0);
    assert.ok(classes.has('scrubbing'));
    tabsTrack.emit('pointermove', { pointerId: 0, clientX: 60 });
    assert.equal(tabbar.scrollLeft, 250);
    if (end === 'lostpointercapture') captured = null;
    if (end === 'blur') window.emit(end);
    else tabsTrack.emit(end, { pointerId: 0 });
    assert.equal(captured, null);
    assert.ok(!classes.has('scrubbing'));
    assert.equal(window.count('blur'), 0);
    for (const type of ['pointermove', 'pointerup', 'pointercancel', 'lostpointercapture']) {
      assert.equal(tabsTrack.count(type), 0, end);
    }
  }
});

test('image edge responds only to a left-button release and blur cancels the gesture', () => {
  const window = eventTarget();
  const zone = { ...eventTarget(), classList: { contains: () => false } };
  const steps = [];
  vm.runInNewContext(viewerSection('function endImagePan', "imgViewportEl?.addEventListener('dblclick'"), {
    window, imgViewportEl: { classList: { remove() {} } }, imgEdgeNextEl: zone, imgEdgePrevEl: null,
    isImageTab: true, imgDrag: null, activeEdgeCleanup: null,
    ux: { navigateGallery: (delta) => steps.push(delta) },
  });
  zone.emit('mousedown', { button: 0 });
  window.emit('mouseup', { button: 2, buttons: 1 });
  assert.deepEqual(steps, []);
  window.emit('mouseup', { button: 0 });
  assert.deepEqual(steps, [1]);
  zone.emit('mousedown', { button: 0 });
  window.emit('blur');
  window.emit('mouseup', { button: 0 });
  assert.deepEqual(steps, [1]);
});

test('recent-file IPC records the source tab and authoritative reorder updates both tab lists', () => {
  const messages = [];
  const lists = [];
  const window = { ipc: { postMessage: (msg) => messages.push(JSON.parse(msg)) } };
  const context = {
    window, activeTabId: null, isImageTab: false,
    renderTabs: (tabs) => lists.push(tabs.map((t) => t.id)),
    ux: { setTabs: (tabs) => lists.push(tabs.map((t) => t.id)) },
  };
  const post = vm.runInNewContext(
    viewerSection('function post(cmd, payload)', 'function showToast') +
    viewerSection('window.__mdviewSetTabs =', 'window.__mdviewScrollTo =') + 'post', context);
  post('open_recent_file', { path: 'a.md' });
  context.activeTabId = 8;
  post('open_recent_file', { path: 'b.md' });
  assert.deepEqual(messages.map(({ payload }) => payload.source_tab_id), [null, 8]);
  window.__mdviewSetTabs([{ id: 8, active: true }, { id: 2 }]);
  assert.deepEqual(lists, [[8, 2], [8, 2]]);
});

test('keyboard focus scrolls the selected menu item into view', () => {
  const calls = [];
  const first = {};
  const last = {
    focus: () => calls.push('focus'),
    scrollIntoView: ({ block }) => calls.push(block),
  };
  const handle = vm.runInNewContext(
    viewerSection('const handleMenuArrowKeys =', 'editMenuEl?.addEventListener') + 'handleMenuArrowKeys',
    { document: { activeElement: first } });
  const menu = { classList: { contains: () => true }, querySelectorAll: () => [first, last] };
  handle(menu)({ key: 'ArrowUp', preventDefault() {}, stopPropagation() {} });
  assert.deepEqual(calls, ['focus', 'nearest']);
});

test('a responsive SVG without intrinsic size is shown, fitted and given usable metadata', () => {
  const activeImage = { src: 'art.svg', baseMeta: 'SVG', scale: 4 };
  const imgViewEl = {
    hidden: true, naturalWidth: 0, naturalHeight: 0, getAttribute: () => activeImage.src,
    classList: { toggle(name, on) { this[name] = on; } },
  };
  const context = {
    activeImage, imgViewEl, imgViewportEl: { clientWidth: 900, clientHeight: 500 },
    imgErrorEl: {}, imgStageEl: { classList: { remove() {} } }, isImageTab: true,
    ux: null, ui: () => null, applyImageTransform() {}, updateActiveTabMetaTip() {},
  };
  const loaded = vm.runInNewContext(
    viewerSection('function fitActiveImage', 'function setActiveImageScale') +
    viewerSection('function imageLoaded', 'function loadImageTabView') + 'imageLoaded', context);
  loaded();
  assert.equal(imgViewEl.hidden, false);
  assert.equal(imgViewEl.classList['responsive-image'], true);
  assert.equal(activeImage.scale, 1);
  assert.match(activeImage.loadedMeta, /SVG/);
  assert.doesNotMatch(activeImage.loadedMeta, /0 × 0/);
  imgViewEl.hidden = true;
  imgViewEl.naturalWidth = 1720;
  imgViewEl.naturalHeight = 600;
  loaded();
  assert.equal(imgViewEl.classList['responsive-image'], false);
  assert.equal(activeImage.fitScale, 0.5);
});

// ---- 1. Asset Syntax & Classic Browser Script Sanity ----

test('ux.js loads cleanly as classic browser script (no module/exports) and contains no literal </script>', () => {
  const src = fs.readFileSync(uxJsPath, 'utf8');
  assert.equal(src.includes('</script>'), false, 'must not contain literal </script>');
  const sandbox = {};
  sandbox.globalThis = sandbox;
  sandbox.window = sandbox;
  vm.runInNewContext(src, sandbox, { filename: 'ux.js' });
  assert.equal(typeof sandbox.MdviewUx, 'object');
  assert.equal(typeof sandbox.MdviewUx.createMdviewUx, 'function');
  assert.equal(typeof sandbox.MdviewUx.computeCursorZoom, 'function');
  assert.equal(typeof sandbox.MdviewUx.scanMathTokens, 'function');
  assert.equal(typeof sandbox.MdviewUx.createAnchorHistory, 'function');
});

test('ux.css has balanced braces and uses semantic classes without hardcoded UI IDs', () => {
  const css = fs.readFileSync(uxCssPath, 'utf8');
  let depth = 0;
  for (const ch of css) {
    if (ch === '{') depth++;
    else if (ch === '}') depth--;
    assert.ok(depth >= 0, 'unexpected closing brace in ux.css');
  }
  assert.equal(depth, 0, 'unclosed brace in ux.css');
  // Must not target hardcoded #id selectors (ids will be prefixed mdview-ui-*)
  const linesWithoutComments = css.replace(/\/\*[\s\S]*?\*\//g, '');
  const selectors = linesWithoutComments.match(/[^{}]+\{/g) || [];
  for (const sel of selectors) {
    assert.equal(/(^|[\s,>+~])#[a-zA-Z]/.test(sel), false, `avoid hardcoded ID selector: ${sel.trim()}`);
  }
});

// ---- 2. UX #2: Cursor-Centered Zoom Math & Per-Tab Image State Store ----

test('computeCursorZoom keeps image centered when cursor is at viewport center', () => {
  const rect = { left: 100, top: 50, width: 800, height: 600 };
  const res = ux.computeCursorZoom({
    scale: 1,
    panX: 0,
    panY: 0,
    factor: 2,
    clientX: 500,
    clientY: 350,
    viewportRect: rect,
  });
  assert.equal(res.scale, 2);
  assert.equal(res.panX, 0);
  assert.equal(res.panY, 0);
  assert.equal(res.clamped, false);
});

test('computeCursorZoom preserves exact visual anchor under off-center cursor across repeated zooms', () => {
  const rect = { left: 40, top: 72, width: 1000, height: 700 };
  const cx = rect.left + rect.width / 2;
  const cy = rect.top + rect.height / 2;
  const cursorX = 790; // dx = +250
  const cursorY = 222; // dy = -200

  let state = { scale: 0.8, panX: 35, panY: -20 };
  const anchorImgX = (cursorX - cx - state.panX) / state.scale;
  const anchorImgY = (cursorY - cy - state.panY) / state.scale;

  for (const factor of [1.15, 1.15, 1.5, 1 / 1.15, 0.7, 2.0]) {
    state = ux.computeCursorZoom({
      scale: state.scale,
      panX: state.panX,
      panY: state.panY,
      factor,
      clientX: cursorX,
      clientY: cursorY,
      viewportRect: rect,
    });
    const screenX = cx + state.panX + anchorImgX * state.scale;
    const screenY = cy + state.panY + anchorImgY * state.scale;
    assert.ok(Math.abs(screenX - cursorX) < 1e-9, `X anchor drifted: ${screenX} vs ${cursorX}`);
    assert.ok(Math.abs(screenY - cursorY) < 1e-9, `Y anchor drifted: ${screenY} vs ${cursorY}`);
  }
});

test('computeCursorZoom does not drift pan when clamped at maxScale or minScale', () => {
  const rect = { left: 0, top: 0, width: 800, height: 600 };
  const atMax = ux.computeCursorZoom({
    scale: 12,
    panX: 120,
    panY: -80,
    factor: 1.15,
    clientX: 700,
    clientY: 100,
    viewportRect: rect,
    minScale: 0.05,
    maxScale: 12,
  });
  assert.equal(atMax.scale, 12);
  assert.equal(atMax.panX, 120);
  assert.equal(atMax.panY, -80);
  assert.equal(atMax.clamped, true);

  const atMin = ux.computeCursorZoom({
    scale: 0.05,
    panX: -40,
    panY: 55,
    factor: 1 / 1.15,
    clientX: 100,
    clientY: 500,
    viewportRect: rect,
    minScale: 0.05,
    maxScale: 12,
  });
  assert.equal(atMin.scale, 0.05);
  assert.equal(atMin.panX, -40);
  assert.equal(atMin.panY, 55);
  assert.equal(atMin.clamped, true);
});

test('createImageStateStore preserves per-tab transform & checkerboard and prunes closed tabs', () => {
  const store = ux.createImageStateStore();
  store.set(1, { src: 'http://mdlocal.localhost/a.png', scale: 2.5, panX: 40, panY: -15, fitMode: false, checkerboard: true });
  store.set(2, { src: 'http://mdlocal.localhost/b.png', scale: 0.75, panX: 0, panY: 0, fitMode: true, checkerboard: false });

  assert.equal(store.get(1).scale, 2.5);
  assert.equal(store.get(1).checkerboard, true);
  assert.equal(store.get(2).scale, 0.75);

  store.prune([1]);
  assert.equal(store.has(1), true);
  assert.equal(store.has(2), false);
});

// ---- 3. UX #3: In-Document Anchor History Stack ----

test('createAnchorHistory tracks per-tab back/forward stacks independently', () => {
  const hist = ux.createAnchorHistory({ maxDepth: 4 });
  hist.syncDocument(1, 'markdown:a.md');
  hist.syncDocument(2, 'markdown:b.md');

  assert.equal(hist.canBack(1), false);
  assert.equal(hist.push(1, 0), true);
  assert.equal(hist.push(1, 420), true);
  assert.equal(hist.push(1, 980), true);
  assert.equal(hist.push(2, 150), true);

  assert.equal(hist.size(1), 3);
  assert.equal(hist.size(2), 1);

  assert.equal(hist.popBack(1, 1600), 980);
  assert.equal(hist.canForward(1), true);
  assert.equal(hist.popBack(1, 980), 420);
  assert.equal(hist.popForward(1, 420), 980);
  assert.equal(hist.popForward(1, 980), 1600);
  assert.equal(hist.popForward(1, 1600), null);

  // Tab 2 untouched
  assert.equal(hist.popBack(2, 600), 150);
  assert.equal(hist.popBack(2, 150), null);
});

test('createAnchorHistory resets on document change in same tab, preserves on same doc, caps maxDepth, and prunes closed tabs', () => {
  const hist = ux.createAnchorHistory({ maxDepth: 3 });
  hist.syncDocument(10, 'markdown:doc1.md');
  hist.push(10, 100);
  hist.push(10, 200);
  hist.push(10, 300);
  hist.push(10, 400); // drops 100
  assert.equal(hist.size(10), 3);
  assert.equal(hist.popBack(10, 500), 400);
  assert.equal(hist.popBack(10, 400), 300);
  assert.equal(hist.popBack(10, 300), 200);
  assert.equal(hist.popBack(10, 200), null);

  // Same doc switch-back keeps stack
  hist.push(10, 50);
  hist.syncDocument(10, 'markdown:doc1.md');
  assert.equal(hist.canBack(10), true);

  // Navigating to different doc in same tab clears stack
  hist.syncDocument(10, 'markdown:doc2.md');
  assert.equal(hist.canBack(10), false);
  assert.equal(hist.canForward(10), false);

  // Duplicate adjacent push suppressed
  assert.equal(hist.push(10, 300), true);
  assert.equal(hist.push(10, 300), false);
  assert.equal(hist.size(10), 1);

  hist.prune([99]);
  assert.equal(hist.canBack(10), false);
});

// ---- 4. UX #5 & #6: Zoom Clamp/Format & 3-State Theme ----

test('doc zoom clamp and percentage formatting handle floating-point steps cleanly', () => {
  assert.equal(ux.clampDocZoom(1.1 + 0.1), 1.2);
  assert.equal(ux.clampDocZoom(0.3), 0.7);
  assert.equal(ux.clampDocZoom(2.5), 1.8);
  assert.equal(ux.formatZoomPercent(1.1), '110%');
  assert.equal(ux.formatZoomPercent(1.0), '100%');
  assert.equal(ux.formatZoomPercent(0.7), '70%');
});

test('3-state theme helpers resolve system auto/light/dark and Korean tooltips', () => {
  assert.equal(ux.THEME_LABELS.auto, '시스템 자동');
  assert.equal(ux.THEME_LABELS.light, '라이트');
  assert.equal(ux.THEME_LABELS.dark, '다크');
  assert.ok(ux.getThemeTooltip('auto').includes('시스템 자동'));
  assert.ok(ux.getThemeTooltip('light').includes('라이트'));
  assert.ok(ux.getThemeTooltip('dark').includes('다크'));

  assert.equal(ux.resolveEffectiveDark('auto', true), true);
  assert.equal(ux.resolveEffectiveDark('auto', false), false);
  assert.equal(ux.resolveEffectiveDark('light', true), false);
  assert.equal(ux.resolveEffectiveDark('dark', false), true);
  assert.equal(ux.nextThemeToggle('auto', true), 'light');
  assert.equal(ux.nextThemeToggle('auto', false), 'dark');
  assert.equal(ux.nextThemeCycle('auto'), 'light');
  assert.equal(ux.nextThemeCycle('light'), 'dark');
  assert.equal(ux.nextThemeCycle('dark'), 'auto');
});

// ---- 5. UX #7: Strict Inline $ Math Guard & Display Math Tokenizer ----

test('scanMathTokens accepts valid inline math expressions including Korean particles and escaped $', () => {
  const validCases = [
    ['$x$', ['x']],
    ['$x_i$ and $A_1$ and $T_0$', ['x_i', 'A_1', 'T_0']],
    ['$E = mc^2$', ['E = mc^2']],
    ['$2xy$ and ${x}/{y}$ and $AB\\cdot CD$', ['2xy', '{x}/{y}', 'AB\\cdot CD']],
    ['$a + b = c$', ['a + b = c']],
    ['Let $f(x) = x^2 + 1$ for $x \\in \\mathbb{R}$.', ['f(x) = x^2 + 1', 'x \\in \\mathbb{R}']],
    ['시간 복잡도는 $O(n \\log n)$이고 공간은 $O(1)$이다.', ['O(n \\log n)', 'O(1)']],
    ['$\\frac{a}{b}$ + $\\alpha + \\beta$', ['\\frac{a}{b}', '\\alpha + \\beta']],
    ['$2 + 2 = 4$ and $10^6$', ['2 + 2 = 4', '10^6']],
    ['($x$), [$y$], "$z$"!', ['x', 'y', 'z']],
    ['$x$+$y$', ['x', 'y']],
    ['$a + \\$5$', ['a + \\$5']],
    ['$a\\\\$', ['a\\\\']],
  ];

  for (const [input, expected] of validCases) {
    const tokens = ux.scanMathTokens(input);
    assert.deepEqual(
      tokens.map((t) => t.expr),
      expected,
      `Expected valid inline math for: ${input}`
    );
    assert.ok(tokens.every((t) => t.type === 'inline'));
  }
});

test('scanMathTokens rejects currency false positives', () => {
  const currencyCases = [
    'Price is $100 and $200 today.',
    'Between $50-$100 or $200~$300.',
    'Compare $100/$200 and $10.50, $20.00.',
    '($100) to ($200)',
    '$5+$10',
    'Total $1,000 to $2,500.',
    'USD $ 100 and $ 200',
    '$100 $',
    '$ 100$',
    '$100$200',
    'Item costs $1,000$ total',
    'Discount $19.99$ only',
    'Budget $100 per month$ max',
    'Price $50 USD$ approx',
    '$100원 ~ $200원',
    '$100원~$200원',
    'Single $100 only',
    '\\$100 and \\$200',
  ];

  for (const input of currencyCases) {
    const tokens = ux.scanMathTokens(input);
    assert.deepEqual(tokens, [], `Currency pattern must be rejected: ${input}`);
  }
});

test('scanMathTokens rejects shell variables and single identifiers', () => {
  const shellCases = [
    'Set $HOME and $PATH in profile.',
    'echo $HOME/$USER',
    'export PATH=$HOME/bin:$PATH',
    '$HOME\\bin$',
    '$HOME\\bin:$PATH',
    '$MY_VAR\\dir\\name$',
    'Use $HOME$ or $PATH$ or $MY_VAR$.',
    'Check $foo_bar$ and $username$ and $v1$.',
    'Path ${HOME}/${PATH} expanded',
    'Run $(cmd1)/$(cmd2)',
    'foo$bar$baz',
    'Single $HOME variable',
    'Multi-line $a\n+ b$ span',
  ];

  for (const input of shellCases) {
    const tokens = ux.scanMathTokens(input);
    assert.deepEqual(tokens, [], `Shell/identifier pattern must be rejected: ${input}`);
  }
});

test('scanMathTokens recovers valid math after literal currency or shell var on same line', () => {
  const t1 = ux.scanMathTokens('Cost is $100 and formula is $E = mc^2$.');
  assert.deepEqual(
    t1.map((t) => ({ type: t.type, expr: t.expr })),
    [{ type: 'inline', expr: 'E = mc^2' }]
  );

  const t2 = ux.scanMathTokens('Set $HOME and compute $x + 1$ with $y^2$.');
  assert.deepEqual(
    t2.map((t) => ({ type: t.type, expr: t.expr })),
    [
      { type: 'inline', expr: 'x + 1' },
      { type: 'inline', expr: 'y^2' },
    ]
  );

  const t3 = ux.scanMathTokens('Range $50-$100, then $$\\int_0^1 x\\,dx = \\frac{1}{2}$$ and $n$.');
  assert.deepEqual(
    t3.map((t) => ({ type: t.type, expr: t.expr })),
    [
      { type: 'display', expr: '\\int_0^1 x\\,dx = \\frac{1}{2}' },
      { type: 'inline', expr: 'n' },
    ]
  );

  const t4 = ux.scanMathTokens('Inline \\$5 inside $x + y$');
  assert.deepEqual(
    t4.map((t) => t.expr),
    ['x + y']
  );
});

test('scanMathTokens handles display math $$...$$ and ignores empty/triple dollars', () => {
  const d1 = ux.scanMathTokens('$$\n\\sum_{i=1}^n i\n$$');
  assert.equal(d1.length, 1);
  assert.equal(d1[0].type, 'display');
  assert.equal(d1[0].expr, '\\sum_{i=1}^n i');

  assert.deepEqual(ux.scanMathTokens('$$   $$'), []);
  assert.deepEqual(ux.scanMathTokens('$$$'), []);
  assert.deepEqual(ux.scanMathTokens('$$$$'), []);
});

// ---- 6. Controller Contract Smoke Tests (prefixed mdview-ui-* IDs + IPC) ----

test('createMdviewUx resolves mdview-ui-* prefixed IDs and dispatches expected IPC commands', () => {
  // Minimal mock DOM environment for controller contract verification
  const posted = [];
  const toasts = [];
  const menus = [];
  const listeners = new Map();

  class FakeClassList {
    constructor(initial = []) {
      this._set = new Set(initial);
    }
    add(...cls) { cls.forEach((c) => this._set.add(c)); }
    remove(...cls) { cls.forEach((c) => this._set.delete(c)); }
    toggle(c, force) {
      const next = force !== undefined ? !!force : !this._set.has(c);
      if (next) this._set.add(c);
      else this._set.delete(c);
      return next;
    }
    contains(c) { return this._set.has(c); }
  }

  class FakeElement {
    constructor(tag, id = '', classes = []) {
      this.tagName = tag.toUpperCase();
      this.id = id;
      this.classList = new FakeClassList(classes);
      this.dataset = {};
      this.style = { setProperty(k, v) { this[k] = v; } };
      this.attributes = {};
      this.children = [];
      this.childNodes = [];
      this.parentElement = null;
      this.textContent = '';
      this.innerHTML = '';
      this.title = '';
      this.disabled = false;
      this.hidden = false;
      this._listeners = new Map();
    }
    setAttribute(k, v) { this.attributes[k] = String(v); }
    removeAttribute(k) { delete this.attributes[k]; }
    getAttribute(k) { return this.attributes[k] ?? null; }
    appendChild(child) {
      child.parentElement = this;
      this.children.push(child);
      this.childNodes.push(child);
      return child;
    }
    addEventListener(type, fn) {
      if (!this._listeners.has(type)) this._listeners.set(type, []);
      this._listeners.get(type).push(fn);
    }
    removeEventListener(type, fn) {
      const arr = this._listeners.get(type) || [];
      this._listeners.set(type, arr.filter((f) => f !== fn));
    }
    dispatch(type, ev = {}) {
      for (const fn of this._listeners.get(type) || []) fn(ev);
    }
    contains(target) {
      if (target === this) return true;
      return this.children.some((c) => c.contains(target));
    }
    querySelector() { return null; }
    querySelectorAll() { return []; }
    closest(sel) {
      if (sel === '.tab-item' && this.classList.contains('tab-item')) return this;
      return null;
    }
    getBoundingClientRect() { return { left: 0, top: 0, width: 800, height: 600 }; }
  }

  const byId = new Map();
  const reg = (tag, id, classes = []) => {
    const e = new FakeElement(tag, id, classes);
    byId.set(id, e);
    return e;
  };

  const docTitle = reg('span', 'mdview-ui-doc-title', ['doc-title']);
  const btnTheme = reg('button', 'mdview-ui-btn-theme', ['btn-theme-toggle']);
  const btnBack = reg('button', 'mdview-ui-btn-back');
  const btnForward = reg('button', 'mdview-ui-btn-forward');
  const imgViewport = reg('div', 'mdview-ui-image-viewport', ['image-viewport']);
  const imgControls = reg('div', 'mdview-ui-image-controls', ['image-controls']);
  const recentHost = reg('section', 'mdview-ui-recent-files');
  const content = reg('article', 'mdview-ui-md-content');

  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;

  const storageMap = new Map();
  const fakeStorage = {
    getItem: (k) => (storageMap.has(k) ? storageMap.get(k) : null),
    setItem: (k, v) => storageMap.set(k, String(v)),
  };

  globalThis.document = {
    documentElement: new FakeElement('html'),
    body: new FakeElement('body'),
    activeElement: null,
    getElementById: (id) => byId.get(id) || null,
    createElement: (tag) => new FakeElement(tag),
    addEventListener: (t, fn) => listeners.set(`doc:${t}`, fn),
    removeEventListener: (t) => listeners.delete(`doc:${t}`),
  };

  let scrolledTo = null;
  globalThis.window = {
    scrollY: 120,
    innerWidth: 1200,
    innerHeight: 800,
    scrollTo: (opts) => { scrolledTo = opts; },
    addEventListener: (t, fn) => listeners.set(`win:${t}`, fn),
    removeEventListener: (t) => listeners.delete(`win:${t}`),
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
  };

  try {
    const activeImage = { src: 'http://mdlocal.localhost/a.png', scale: 1, fitScale: 1, panX: 0, panY: 0, fitMode: true };
    let isImg = false;

    const controller = ux.createMdviewUx({
      idPrefix: 'mdview-ui-',
      storage: fakeStorage,
      post: (cmd, payload) => posted.push({ cmd, payload }),
      showToast: (msg) => toasts.push(msg),
      openCtxMenu: (x, y, items) => menus.push({ x, y, items }),
      getIsImageTab: () => isImg,
      getActiveImage: () => activeImage,
    });

    assert.equal(controller.el('docTitle'), docTitle);
    assert.equal(controller.el('btnTheme'), btnTheme);
    assert.equal(controller.el('content'), content);

    controller.init({
      has_doc: true,
      kind: 'markdown',
      path_display: 'C:\\docs\\readme.md',
      tabs: [
        { id: 1, title: 'readme.md', path_display: 'C:\\docs\\readme.md', active: true },
        { id: 2, title: 'notes.md', path_display: 'C:\\docs\\notes.md', active: false },
      ],
    });

    // UX #5: Ctrl+Wheel adjusts --doc-zoom & shows toast
    let prevented = false;
    controller.handleWheel({
      ctrlKey: true,
      deltaY: -120,
      deltaMode: 0,
      preventDefault() { prevented = true; },
    });
    assert.equal(prevented, true);
    assert.equal(controller.getDocZoom(), 1.1);
    assert.equal(toasts[toasts.length - 1], '110%');

    // UX #4: Ctrl+Shift+T sends reopen_closed_tab
    let stopImm = false;
    controller.handleKeydown({
      ctrlKey: true,
      shiftKey: true,
      altKey: false,
      metaKey: false,
      key: 'T',
      preventDefault() {},
      stopImmediatePropagation() { stopImm = true; },
    });
    assert.equal(stopImm, true);
    assert.equal(posted[posted.length - 1].cmd, 'reopen_closed_tab');

    // UX #4: Tab context menu items & IPC
    const tabItem = new FakeElement('div', '', ['tab-item']);
    tabItem.dataset.tabId = '2';
    controller.openTabContextMenu(tabItem, 100, 50);
    const tabMenu = menus[menus.length - 1].items.filter((i) => !i.sep);
    assert.deepEqual(
      tabMenu.map((i) => i.label),
      ['경로 복사', '탐색기에서 열기', '새 창으로 분리', '다른 탭 모두 닫기', '닫기']
    );
    tabMenu[1].action();
    assert.equal(posted[posted.length - 1].cmd, 'reveal_in_explorer');
    assert.equal(posted[posted.length - 1].payload.path, 'C:\\docs\\notes.md');
    tabMenu[3].action();
    assert.equal(posted[posted.length - 1].cmd, 'close_other_tabs');
    assert.equal(posted[posted.length - 1].payload.tab_id, 2);
    assert.equal(tabMenu[2].disabled, false);
    controller.setTabs([{ id: 2, is_local: true, active: true }]);
    controller.openTabContextMenu(tabItem, 100, 50);
    assert.equal(menus.at(-1).items[2].disabled, true);
    controller.setTabs([{ id: 1, active: true }, { id: 2, is_local: false }]);
    controller.openTabContextMenu(tabItem, 100, 50);
    assert.equal(menus.at(-1).items[2].disabled, true);

    // UX #4: Welcome recent files flat render & IPC open_recent_file
    controller.renderRecentFiles([
      { title: 'guide.md', path: 'C:\\docs\\guide.md' },
      { title: 'spec.md', path: 'D:\\work\\spec.md' },
    ]);
    assert.equal(recentHost.hidden, false);
    const ul = recentHost.children[1];
    assert.equal(ul.children.length, 2);
    ul.children[0].children[0].dispatch('click');
    assert.equal(posted[posted.length - 1].cmd, 'open_recent_file');
    assert.equal(posted[posted.length - 1].payload.path, 'C:\\docs\\guide.md');

    // UX #5: Title right-click menu
    controller.openTitleContextMenu(200, 20);
    const titleMenu = menus[menus.length - 1].items;
    assert.deepEqual(titleMenu.map((i) => i.label), ['경로 복사', '탐색기에서 열기']);

    // UX #6: 3-state theme right-click menu returns to 'auto'
    controller.setTheme('dark');
    assert.equal(controller.getTheme(), 'dark');
    controller.openThemeMenu(500, 20);
    const themeMenu = menus[menus.length - 1].items;
    assert.deepEqual(themeMenu.map((i) => i.label), ['시스템 자동', '라이트', '다크']);
    themeMenu[0].action();
    assert.equal(controller.getTheme(), 'auto');
    assert.ok(btnTheme.title.includes('시스템 자동'));

    // UX #3: Local anchor history pops before IPC 'back'
    controller.anchorHistory.push(1, 50);
    controller.syncNavButtonsUi();
    assert.equal(btnBack.disabled, false);
    const localHandled = controller.goBackOrPost();
    assert.equal(localHandled, true);
    assert.deepEqual(scrolledTo, { top: 50, behavior: 'smooth' });
    // Now stack is empty -> sends IPC 'back'
    const secondHandled = controller.goBackOrPost();
    assert.equal(secondHandled, false);
    assert.equal(posted[posted.length - 1].cmd, 'back');

    // UX #2: Checkerboard toggle + sibling gallery ArrowRight -> open_image
    isImg = true;
    controller.toggleCheckerboard(true);
    assert.equal(imgViewport.classList.contains('checkerboard'), true);
    controller.setImageGallery(
      ['http://mdlocal.localhost/1.png', 'http://mdlocal.localhost/2.png', 'http://mdlocal.localhost/3.png'],
      0
    );
    controller.handleKeydown({
      ctrlKey: false,
      shiftKey: false,
      altKey: false,
      metaKey: false,
      key: 'ArrowRight',
      preventDefault() {},
    });
    const navCall = posted[posted.length - 1];
    assert.equal(navCall.cmd, 'open_image');
    assert.equal(navCall.payload.src, 'http://mdlocal.localhost/2.png');
    assert.equal(navCall.payload.image_gallery_index, 1);
    assert.equal(navCall.payload.image_gallery.length, 3);
    assert.equal(imgControls.children.length > 0, true);
    isImg = false;
    controller.onRenderState({ kind: 'markdown', has_doc: true });
    isImg = true;
    assert.equal(controller.navigateGallery(1), false, 'a new image must not inherit the previous gallery');

    controller.destroy();
  } finally {
    globalThis.document = prevDoc;
    globalThis.window = prevWin;
  }
});

// ---- 7. UX #7: Lazy On-Demand Mermaid & KaTeX Loader + Theme Re-render ----

async function withRichContent(options, run) {
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  const prevNodeFilter = globalThis.NodeFilter;

  const loadedAssets = [];
  const mermaidInits = [];
  const mermaidRenders = [];
  const katexCalls = [];

  class MiniNode {
    constructor(tag, attrs = {}) {
      this.nodeType = 1;
      this.tagName = tag.toUpperCase();
      this.attrs = { ...attrs };
      this.dataset = {};
      this.children = [];
      this.childNodes = [];
      this.parentElement = null;
      this.parentNode = null;
      this.isConnected = true;
      this.className = attrs.class || '';
      this._listeners = new Map();
      this.style = { setProperty() {} };
      this.classList = {
        add() {},
        remove() {},
        toggle() { return false; },
        contains() { return false; },
      };
    }
    get id() { return this.attrs.id || ''; }
    set id(value) { this.setAttribute('id', value); }
    get firstChild() { return this.childNodes[0] || null; }
    get textContent() {
      return this.childNodes.map((c) => (c.nodeType === 3 ? c.nodeValue : c.textContent)).join('');
    }
    set textContent(v) {
      this.childNodes = [{ nodeType: 3, nodeValue: String(v), parentElement: this, parentNode: this, isConnected: true }];
      this.children = [];
    }
    appendChild(child) {
      if (child && child._isFragment) {
        child.childNodes.forEach((c) => this.appendChild(c));
        return child;
      }
      child.parentElement = this;
      child.parentNode = this;
      child.isConnected = this.isConnected;
      this.childNodes.push(child);
      if (child.nodeType === 1) this.children.push(child);
      return child;
    }
    replaceChild(nextNode, oldNode) {
      const idx = this.childNodes.indexOf(oldNode);
      if (idx < 0) return oldNode;
      oldNode.isConnected = false;
      const inserted = nextNode._isFragment ? nextNode.childNodes : [nextNode];
      inserted.forEach((n) => {
        n.parentElement = this;
        n.parentNode = this;
        n.isConnected = this.isConnected;
      });
      this.childNodes.splice(idx, 1, ...inserted);
      this.children = this.childNodes.filter((n) => n.nodeType === 1);
      return oldNode;
    }
    replaceWith(nextNode) {
      if (this.parentNode) this.parentNode.replaceChild(nextNode, this);
    }
    addEventListener(t, fn) {
      if (!this._listeners.has(t)) this._listeners.set(t, []);
      this._listeners.get(t).push(fn);
    }
    removeEventListener() {}
    setAttribute(k, v) { this.attrs[k] = String(v); }
    removeAttribute(k) { delete this.attrs[k]; }
    getAttribute(k) { return this.attrs[k] ?? null; }
    matchesSingle(sel) {
      const s = sel.trim();
      if (s === '[data-math-style]') return this.attrs['data-math-style'] !== undefined;
      if (s.startsWith('[id="')) return this.id === s.slice(5, -2);
      if (s === 'pre[lang="mermaid"]') return this.tagName === 'PRE' && this.attrs.lang === 'mermaid';
      if (s === 'code.language-mermaid') return this.tagName === 'CODE' && this.className.split(/\s+/).includes('language-mermaid');
      if (s === 'pre[lang="math"]') return this.tagName === 'PRE' && this.attrs.lang === 'math';
      if (s === 'code.language-math') return this.tagName === 'CODE' && this.className.split(/\s+/).includes('language-math');
      if (s === '.mdview-mermaid') return this.className.split(/\s+/).includes('mdview-mermaid');
      if (s === '.mdview-mermaid-error') return this.className.split(/\s+/).includes('mdview-mermaid-error');
      if (s.startsWith('.')) return this.className.split(/\s+/).includes(s.slice(1));
      return this.tagName.toLowerCase() === s.toLowerCase();
    }
    matches(selector) {
      return selector.split(',').some((part) => this.matchesSingle(part));
    }
    closest(selector) {
      let cur = this;
      while (cur && cur.nodeType === 1) {
        if (cur.matches(selector)) return cur;
        cur = cur.parentElement;
      }
      return null;
    }
    querySelector(selector) {
      return this.querySelectorAll(selector)[0] || null;
    }
    querySelectorAll(selector) {
      const out = [];
      const walk = (node) => {
        for (const ch of node.children) {
          if (ch.matches(selector)) out.push(ch);
          walk(ch);
        }
      };
      walk(this);
      return out;
    }
  }

  function makeText(val) {
    return { nodeType: 3, nodeValue: val, parentElement: null, parentNode: null, isConnected: true };
  }

  const content = new MiniNode('article');
  const btnTheme = new MiniNode('button');
  const head = new MiniNode('head');
  head.appendChild = (el) => {
    const url = el.src || el.href;
    loadedAssets.push(url);
    if (url.endsWith('mermaid.min.js')) {
      globalThis.window.mermaid = {
        initialize: (cfg) => mermaidInits.push(cfg),
        render: async (id, src) => {
          mermaidRenders.push({ id, src });
          return { svg: `<svg data-id="${id}"></svg>` };
        },
      };
    } else if (url.endsWith('katex.min.js')) {
      globalThis.window.katex = {
        renderToString: (expr, opts) => {
          katexCalls.push({ expr, opts });
          return `<span class="katex">${expr}</span>`;
        },
      };
    }
    for (const fn of el._listeners.get('load') || []) fn();
    return el;
  };

  globalThis.NodeFilter = { SHOW_TEXT: 4, FILTER_ACCEPT: 1, FILTER_REJECT: 2 };
  globalThis.document = {
    head,
    documentElement: new MiniNode('html'),
    body: new MiniNode('body'),
    getElementById: (id) => (id === 'mdview-ui-md-content' ? content : id === 'mdview-ui-btn-theme' ? btnTheme : null),
    querySelector: () => null,
    querySelectorAll: (selector) => content.querySelectorAll(selector),
    createElement: (tag) => new MiniNode(tag),
    createTextNode: (v) => makeText(v),
    createDocumentFragment: () => ({
      _isFragment: true,
      childNodes: [],
      appendChild(n) { this.childNodes.push(n); return n; },
    }),
    createTreeWalker: (root, _what, filter) => {
      const list = [];
      const walk = (node) => {
        for (const ch of node.childNodes) {
          if (ch.nodeType === 3) {
            if (filter.acceptNode(ch) === 1) list.push(ch);
          } else if (ch.nodeType === 1) {
            walk(ch);
          }
        }
      };
      walk(root);
      let idx = 0;
      return { nextNode: () => (idx < list.length ? list[idx++] : null) };
    },
    addEventListener() {},
    removeEventListener() {},
  };

  globalThis.window = {
    scrollY: 0,
    innerWidth: 1200,
    innerHeight: 800,
    addEventListener() {},
    removeEventListener() {},
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
  };

  const controller = ux.createMdviewUx({
    idPrefix: 'mdview-ui-',
    storage: { getItem: () => null, setItem() {} },
    ...options,
  });
  try {
    controller.init({ has_doc: true, kind: 'markdown', path_display: 'C:\\plain.md' });
    await run({ controller, content, head, MiniNode, makeText, loadedAssets, mermaidInits, mermaidRenders, katexCalls });
  } finally {
    controller.destroy();
    globalThis.document = prevDoc;
    globalThis.window = prevWin;
    globalThis.NodeFilter = prevNodeFilter;
  }
}

test('capture shortcuts ignore IME events and gallery arrows leave open popups alone', async () => {
  const elements = {};
  const posted = [];
  await withRichContent({ elements, post: (cmd) => posted.push(cmd) }, ({ controller }) => {
    controller.onRenderState({
      kind: 'image', active_tab_id: 4,
      image: { src_url: 'b', image_gallery: ['a', 'b', 'c'], image_gallery_index: 1 },
    });
    for (const key of ['ArrowLeft', 'ArrowRight']) {
      for (const menu of ['ctxMenu', 'editMenu', 'findOptsPop', 'findBar']) {
        elements[menu] = { classList: { contains: (c) => c === 'open' } };
        assert.equal(controller.handleKeydown({ key }), false);
        delete elements[menu];
      }
    }
    for (const ime of [{ isComposing: true }, { keyCode: 229 }]) {
      assert.equal(controller.handleKeydown({ key: 'ArrowRight', ...ime }), false);
      assert.equal(controller.handleKeydown({ key: 'T', ctrlKey: true, shiftKey: true, ...ime }), false);
    }
    assert.deepEqual(posted, []);
    assert.equal(controller.handleKeydown({ key: 'ArrowRight', preventDefault() {} }), true);
    assert.deepEqual(posted, ['open_image']);
  });
});

test('footnote jumps try exact mixed-encoding IDs first, then ordinary decoded headings', async () => {
  const prevCSS = globalThis.CSS;
  globalThis.CSS = { escape: (id) => id };
  try {
    await withRichContent({}, ({ controller, content, MiniNode }) => {
      const lookup = vm.runInNewContext(
        viewerSection('function findFragmentElement', 'function scrollToFragment') + 'findFragmentElement',
        { ui: () => content, window: { MdviewUx: ux } });
      for (const id of ['fn-%EC%A3%BC:1', 'fnref-%C3%A9+1']) {
        const raw = content.appendChild(new MiniNode('a', { id }));
        let jumped = false;
        raw.scrollIntoView = () => { jumped = true; };
        assert.equal(lookup(decodeURIComponent(id)), raw);
        content.appendChild(new MiniNode('a', { id: decodeURIComponent(id) }));
        assert.equal(lookup(id), raw);
        assert.equal(controller.jumpToAnchor(id), true);
        assert.ok(jumped);
      }
      const heading = content.appendChild(new MiniNode('h1', { id: '한 글' }));
      assert.equal(lookup(encodeURIComponent(heading.id)), heading);
      content.appendChild(new MiniNode('h1', { id: ' ' }));
      const encoded = content.appendChild(new MiniNode('h1', { id: '%20' }));
      assert.equal(lookup('%2520'), encoded, 'decode only once');
    });
  } finally {
    globalThis.CSS = prevCSS;
  }
});

test('cached gallery steps omit URLs, handle compact replies and retry only a matching cache miss', async () => {
  const requests = [];
  const elements = {};
  await withRichContent({ elements, post: (cmd, data) => {
    if (cmd === 'open_image') requests.push(data);
  } }, ({ controller, MiniNode }) => {
    const urls = ['a', 'data:image/png;base64,' + 'A'.repeat(200000), 'c', 'd'];
    elements.imgGalleryCount = new MiniNode('span');
    const render = (index, list, id = 37) => {
      controller.beforeRenderState();
      controller.onRenderState({
        kind: 'image', has_doc: true, active_tab_id: 7,
        image: { src_url: (list || urls)[index], gallery_id: id,
          image_gallery: list, image_gallery_index: index },
      });
    };
    render(0, urls);
    assert.equal(controller.navigateGallery(1), true);
    assert.deepEqual(requests.at(-1), {
      replace_active: true, source_tab_id: 7, image_gallery_index: 1, step_dir: 1, gallery_id: 37,
    });
    assert.ok(JSON.stringify(requests).length < 150);
    render(1);
    assert.equal(elements.imgGalleryCount.textContent, '2/4');
    assert.equal(controller.navigateGallery(-1), true);
    assert.equal(requests.at(-1).step_dir, -1);
    assert.equal('image_gallery' in requests.at(-1), false);
    assert.equal('src' in requests.at(-1), false);
    assert.equal(controller.retryGalleryStep(7, 37, 1, 1), false, 'already acknowledged');
    assert.equal(controller.retryGalleryStep(8, 37, 0, -1), false);
    assert.equal(controller.retryGalleryStep(7, 38, 0, -1), false);
    assert.equal(controller.retryGalleryStep(7, 37, 0, -1), true);
    assert.equal(requests.at(-1).src, 'a');
    assert.deepEqual(requests.at(-1).image_gallery, urls);
    render(0, urls, 38);
    controller.navigateGallery(1);
    const pruned = ['a', 'c'];
    render(1, pruned, 38);
    assert.equal(elements.imgGalleryCount.textContent, '2/2');
    assert.equal(controller.navigateGallery(1), false);
    assert.equal(controller.navigateGallery(-1), true);
    render(0, ['c'], 38);
    assert.equal(elements.imgGalleryCount.textContent, '');
    assert.equal(controller.navigateGallery(-1), false);
  });
});

test('SVG fragments stay distinct in collected galleries and per-tab transforms across reloads', async () => {
  const sprite = 'http://mdlocal.localhost/__mdview_abs__/C%3A/sprite.svg';
  const view1 = sprite + '#view1';
  const view2 = sprite + '#view2';
  const img = { src: view1, scale: 2, panX: 4, panY: 8, fitScale: 1, fitMode: false };
  await withRichContent({ getActiveImage: () => img }, ({ controller, content, MiniNode }) => {
    for (const src of [view1, view2, view1]) content.appendChild(new MiniNode('img')).currentSrc = src;
    assert.deepEqual(controller.collectMarkdownGallery(view2), {
      image_gallery: [view1, view2], image_gallery_index: 1,
    });
    const render = (src_url) => controller.onRenderState({
      kind: 'image', active_tab_id: 5, image: { src_url },
    });
    render(view1);
    controller.beforeRenderState();
    assert.equal(render(sprite + '?t=1#view1').restored, true);
    assert.equal(render(sprite + '?t=2#view2').restored, false);
  });
});

test('gallery keypresses keep their order across partial replies and reset on failure or tab change', async () => {
  const requests = [];
  await withRichContent({ post: (cmd, payload) => {
    if (cmd === 'open_image') requests.push(payload);
  } }, async ({ controller }) => {
    const gallery = ['a', 'b', 'c', 'd'].map((name) => `https://example.com/${name}.png`);
    const render = (index, tabId = 7) => {
      controller.beforeRenderState();
      controller.onRenderState({
        kind: 'image', has_doc: true, active_tab_id: tabId,
        image: { src_url: gallery[index], image_gallery: gallery.slice(), image_gallery_index: index },
      });
    };
    const right = () => controller.handleKeydown({ key: 'ArrowRight', preventDefault() {} });
    render(0);
    right();
    right();
    render(1);
    right();
    assert.deepEqual(requests.map((p) => p.image_gallery_index), [1, 2, 3]);
    assert.ok(requests.every((p) => !('image_gallery' in p) && !('src' in p)));
    assert.ok(requests.every((p) => p.source_tab_id === 7));
    render(2);
    assert.equal(right(), false);
    controller.resetGalleryNav();
    assert.equal(right(), true);
    render(0, 8);
    right();
    assert.equal(requests.at(-1).image_gallery_index, 1);
    assert.equal(requests.at(-1).source_tab_id, 8);
  });
});

test('lazy Mermaid and KaTeX loader skips vendor assets on plain docs and loads strictly on demand', async () => {
  await withRichContent({}, async (fixture) => {
    const { controller, content, MiniNode, makeText, loadedAssets, mermaidInits, mermaidRenders, katexCalls } = fixture;
    // Case 1: Plain text with currency, shell vars, and <code>$x$</code> -> ZERO vendor loads!
    const p1 = new MiniNode('p');
    p1.appendChild(makeText('Price $100 to $200, path $HOME/$PATH'));
    const codeEl = new MiniNode('code');
    codeEl.appendChild(makeText('$x + y$'));
    const aEl = new MiniNode('a');
    aEl.appendChild(makeText('$z$'));
    p1.appendChild(codeEl);
    p1.appendChild(aEl);
    content.appendChild(p1);

    await controller.renderRichContent();
    assert.deepEqual(loadedAssets, [], 'plain doc must NOT load Mermaid or KaTeX');

    // Case 2: Mermaid block -> loads ONLY mermaid.min.js with securityLevel:'strict', re-renders on theme change
    content.childNodes = [];
    content.children = [];
    const preMmd = new MiniNode('pre', { lang: 'mermaid', id: 'flow' });
    const codeMmd = new MiniNode('code');
    codeMmd.appendChild(makeText('graph TD; A-->B;'));
    preMmd.appendChild(codeMmd);
    content.appendChild(preMmd);

    await controller.renderRichContent();
    assert.deepEqual(loadedAssets, ['http://mdlocal.localhost/__mdview_vendor__/mermaid.min.js']);
    assert.equal(mermaidInits[0].securityLevel, 'strict');
    assert.equal(mermaidInits[0].startOnLoad, false);
    assert.equal(mermaidInits[0].theme, 'default');
    assert.equal(mermaidRenders.length, 1);
    assert.equal(mermaidRenders[0].src, 'graph TD; A-->B;');
    assert.equal(content.querySelector('.mdview-mermaid').id, 'flow');

    // Switch theme to dark -> triggers Mermaid re-render with theme: 'dark'
    controller.setTheme('dark');
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(mermaidInits[mermaidInits.length - 1].theme, 'dark');
    assert.equal(mermaidRenders.length, 2);

    // Case 3: KaTeX doc -> loads katex.min.css + katex.min.js and renders inline + block math with trust:false
    content.childNodes = [];
    content.children = [];
    const pMath = new MiniNode('p');
    pMath.appendChild(makeText('Value is $x^2 + 1$ and cost is $50-$100.'));
    const preMath = new MiniNode('pre', { lang: 'math', id: 'ratio' });
    const codeMath = new MiniNode('code');
    codeMath.appendChild(makeText('\\frac{a}{b}'));
    preMath.appendChild(codeMath);
    content.appendChild(pMath);
    content.appendChild(preMath);

    await controller.renderRichContent();
    assert.ok(loadedAssets.includes('http://mdlocal.localhost/__mdview_vendor__/katex.min.css'));
    assert.ok(loadedAssets.includes('http://mdlocal.localhost/__mdview_vendor__/katex.min.js'));
    assert.equal(content.querySelector('.mdview-math-block').id, 'ratio');
    assert.deepEqual(
      katexCalls.map((c) => ({ expr: c.expr, displayMode: c.opts.displayMode, trust: c.opts.trust })),
      [
        { expr: '\\frac{a}{b}', displayMode: true, trust: false },
        { expr: 'x^2 + 1', displayMode: false, trust: false },
      ]
    );
  });
});

test('Comrak <pre lang="math"><code data-math-style="display"> renders once and preserves anchors', async () => {
  await withRichContent({ enableTextMathFallback: false }, async ({ controller, content, MiniNode, katexCalls }) => {
    const pre = content.appendChild(new MiniNode('pre', { lang: 'math', id: 'equation' }));
    const code = pre.appendChild(new MiniNode('code', { 'data-math-style': 'display' }));
    code.textContent = '\\frac{a}{b}\n';
    const inline = content.appendChild(new MiniNode('span', { 'data-math-style': 'inline', id: 'term' }));
    inline.textContent = 'x^2';
    const display = content.appendChild(new MiniNode('p', { id: 'display' }));
    display.appendChild(new MiniNode('span', { 'data-math-style': 'display' })).textContent = 'y^2';
    const paragraph = content.appendChild(new MiniNode('p', { id: 'paragraph' }));
    paragraph.textContent = '$x + y$';
    await controller.renderRichContent();
    await controller.renderRichContent();
    assert.deepEqual(katexCalls.map(({ expr, opts }) => [expr, opts.displayMode]), [
      ['\\frac{a}{b}', true],
      ['x^2', false],
      ['y^2', true],
    ]);
    assert.equal(content.querySelector('pre'), null);
    assert.equal(content.firstChild.className, 'mdview-math-block');
    assert.equal(content.firstChild.id, 'equation');
    assert.deepEqual(content.querySelectorAll('.mdview-math-block').map((el) => el.id), ['equation', 'display']);
    assert.equal(content.querySelector('.mdview-math-inline').id, 'term');
    assert.equal(paragraph.textContent, '$x + y$');
  });
});

test('one KaTeX exception preserves that equation and lets the next one render', async () => {
  await withRichContent({ enableTextMathFallback: false }, async ({ controller, content, MiniNode }) => {
    const bad = content.appendChild(new MiniNode('span', { 'data-math-style': 'inline' }));
    bad.textContent = 'bad';
    content.appendChild(new MiniNode('span', { 'data-math-style': 'inline' })).textContent = 'x+1';
    const job = controller.renderRichContent();
    const render = window.katex.renderToString;
    window.katex.renderToString = (expr, options) => {
      if (expr === 'bad') throw new Error('failed equation');
      return render(expr, options);
    };
    await job;
    assert.equal(content.firstChild, bad);
    assert.equal(bad.textContent, 'bad');
    assert.match(content.querySelector('.mdview-math-inline').innerHTML, /x\+1/);
  });
});

test('display math preserves other pre content and unwraps whitespace-only fences', async () => {
  await withRichContent({}, async ({ controller, content, MiniNode, makeText, katexCalls }) => {
    const mixed = content.appendChild(new MiniNode('pre', { lang: 'math' }));
    mixed.appendChild(makeText('before '));
    mixed.appendChild(new MiniNode('code', { 'data-math-style': 'display' })).textContent = 'x';
    const after = mixed.appendChild(new MiniNode('em'));
    after.textContent = ' after';
    const sole = content.appendChild(new MiniNode('pre'));
    sole.appendChild(makeText('  '));
    sole.appendChild(new MiniNode('code', { 'data-math-style': 'display' })).textContent = 'y';
    sole.appendChild(makeText('\n'));
    await controller.renderRichContent();
    await controller.renderRichContent();
    assert.deepEqual(katexCalls.map((c) => c.expr), ['x', 'y']);
    assert.equal(content.firstChild, mixed);
    assert.equal(mixed.firstChild.nodeValue, 'before ');
    assert.equal(mixed.childNodes[1].className, 'mdview-math-block');
    assert.equal(mixed.childNodes[2], after);
    assert.equal(content.children[1].className, 'mdview-math-block');
  });
});

test('language classes render only the matching code in a mixed pre, including repeat passes', async () => {
  await withRichContent({}, async ({ controller, content, MiniNode, makeText, katexCalls, mermaidRenders }) => {
    const mixed = content.appendChild(new MiniNode('pre', { lang: 'math' }));
    const before = mixed.appendChild(makeText('before '));
    const unrelated = mixed.appendChild(new MiniNode('code'));
    unrelated.textContent = 'ordinary';
    mixed.appendChild(new MiniNode('code', { class: 'language-math', id: 'm' })).textContent = 'x+y';
    mixed.appendChild(new MiniNode('code', { class: 'language-mermaid', id: 'd' })).textContent = 'graph TD';
    const after = mixed.appendChild(new MiniNode('em'));
    after.textContent = 'after';
    for (const lang of ['math', 'mermaid']) {
      const pre = content.appendChild(new MiniNode('pre', { id: lang }));
      pre.appendChild(makeText('\n'));
      pre.appendChild(new MiniNode('code', { class: 'language-' + lang })).textContent = lang;
      pre.appendChild(makeText(' '));
    }
    await controller.renderRichContent();
    await controller.renderRichContent();
    assert.deepEqual(katexCalls.map((c) => c.expr), ['x+y', 'math']);
    assert.deepEqual(mermaidRenders.map((c) => c.src), ['graph TD', 'mermaid']);
    assert.equal(content.firstChild, mixed);
    assert.equal(mixed.firstChild, before);
    assert.equal(mixed.childNodes[1], unrelated);
    assert.equal(mixed.childNodes[2].id, 'm');
    assert.equal(mixed.childNodes[3].id, 'd');
    assert.equal(mixed.childNodes[4], after);
    assert.equal(content.children[1].className, 'mdview-math-block');
    assert.equal(content.children[2].className, 'mdview-mermaid');
  });
});

test('Mermaid queues theme changes behind pending renders and skips obsolete batches', async () => {
  await withRichContent({}, async ({ controller, content, MiniNode }) => {
    for (const src of ['first', 'second']) {
      const pre = content.appendChild(new MiniNode('pre', { lang: 'mermaid' }));
      pre.appendChild(new MiniNode('code')).textContent = src;
    }
    const log = [];
    let release;
    const gate = new Promise((resolve) => { release = resolve; });
    const initial = controller.renderRichContent();
    window.mermaid.initialize = () => log.push('init');
    window.mermaid.render = async (_id, src) => {
      log.push(src);
      await gate;
      return { svg: '<svg></svg>' };
    };
    await new Promise(setImmediate);
    const outdated = controller.rerenderMermaidForTheme();
    const current = controller.rerenderMermaidForTheme();
    await new Promise(setImmediate);
    const beforeRelease = log.slice();
    release();
    await Promise.all([initial, outdated, current]);
    assert.deepEqual(beforeRelease, ['init', 'first']);
    assert.deepEqual(log, ['init', 'first', 'init', 'first', 'second']);
  });
});

test('a failed Mermaid initialization does not block the next render', async () => {
  await withRichContent({}, async ({ controller, content, MiniNode, mermaidRenders }) => {
    const pre = content.appendChild(new MiniNode('pre', { lang: 'mermaid' }));
    pre.appendChild(new MiniNode('code', { id: 'inner' })).textContent = 'graph LR; A-->B;';
    const initial = controller.renderRichContent();
    const initialize = window.mermaid.initialize;
    window.mermaid.initialize = () => { throw new Error('init failed'); };
    await initial;
    assert.equal(mermaidRenders.length, 0);
    const fallback = content.querySelector('.mdview-mermaid-error');
    assert.match(fallback.querySelector('.mdview-mermaid-error-msg').textContent, /init failed/);
    assert.equal(fallback.querySelector('pre').querySelector('code').textContent, 'graph LR; A-->B;');
    window.mermaid.initialize = initialize;
    await controller.rerenderMermaidForTheme();
    assert.equal(mermaidRenders.length, 1);
    assert.equal(content.querySelector('.mdview-mermaid').id, 'inner');
  });
});

test('rejected Mermaid initialization restores every connected source as text', async () => {
  await withRichContent({}, async ({ controller, content, MiniNode }) => {
    const sources = ['graph TD; A-->B;', 'graph LR; A[<b>label</b>]-->C;'];
    for (const source of sources) {
      const pre = content.appendChild(new MiniNode('pre', { lang: 'mermaid' }));
      pre.appendChild(new MiniNode('code')).textContent = source;
    }
    const job = controller.renderRichContent();
    window.mermaid.initialize = async () => { throw new Error('init rejected'); };
    await job;
    const errors = content.querySelectorAll('.mdview-mermaid-error');
    assert.deepEqual(errors.map((box) => box.querySelector('pre').querySelector('code').textContent), sources);
    assert.ok(errors.every((box) => box.textContent.includes('init rejected')));
  });
});

test('scrollspy rediscovers a heading when the UMD shield releases its id', async () => {
  const elements = {};
  await withRichContent({ elements }, async ({ controller, head, content, MiniNode }) => {
    const prevCSS = globalThis.CSS;
    globalThis.CSS = { escape: (id) => id };
    try {
      document.body.classList.contains = (name) => name === 'toc-open';
      const link = new MiniNode('a', { href: '#exports' });
      elements.tocList = { querySelectorAll: () => [link] };
      const heading = content.appendChild(new MiniNode('h1', { id: 'exports' }));
      heading.getBoundingClientRect = () => ({ width: 200, height: 24, top: 45 });
      content.appendChild(new MiniNode('span', { 'data-math-style': 'inline' })).textContent = 'x';
      const load = head.appendChild;
      let script;
      head.appendChild = (node) => node.src ? (script = node) : load(node);
      const job = controller.renderRichContent();
      controller.refreshTocScrollspy();
      assert.equal(heading.id, '');
      assert.equal(link.getAttribute('aria-current'), null);
      load(script);
      await job;
      assert.equal(heading.id, 'exports');
      assert.equal(link.getAttribute('aria-current'), 'location');
    } finally {
      globalThis.CSS = prevCSS;
    }
  });
});

test('pending vendor scripts shield new UMD ids on document switches and live updates', async () => {
  await withRichContent({}, async ({ controller, head, content, MiniNode }) => {
    const load = head.appendChild;
    const pending = [];
    head.appendChild = (node) => node.src ? pending.push(node) : load(node);
    const first = content.appendChild(new MiniNode('h1', { id: 'exports' }));
    const pre = content.appendChild(new MiniNode('pre', { lang: 'mermaid', id: 'module' }));
    pre.appendChild(new MiniNode('code')).textContent = 'graph TD; A-->B;';
    content.appendChild(new MiniNode('span', { 'data-math-style': 'inline' })).textContent = 'x';
    const initial = controller.renderRichContent();
    assert.equal(pending.length, 2);
    assert.equal(first.id, '');
    const second = content.appendChild(new MiniNode('h2', { id: 'module' }));
    controller.onRenderState({ has_doc: true, kind: 'markdown' });
    assert.equal(second.id, '');
    const third = content.appendChild(new MiniNode('h3', { id: 'define' }));
    controller.onLiveUpdate();
    assert.equal(third.id, '');
    load(pending[0]);
    await new Promise(setImmediate);
    const chart = content.querySelector('.mdview-mermaid');
    assert.equal(chart.id, '');
    assert.equal(second.id, '');
    load(pending[1]);
    await initial;
    await new Promise(setImmediate);
    assert.deepEqual([first.id, second.id, third.id], ['exports', 'module', 'define']);
    assert.equal(chart.id, 'module');
  });
});

test('image tab shows return-to-document back tooltip and disables when opener closes', () => {
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  const posted = [];
  const btnBack = {
    disabled: true,
    dataset: { tipMode: 'pill', tip: '이전 문서', key: 'Alt+←' },
    title: '',
    removeAttribute(attr) { if (attr === 'title') this.title = ''; },
    addEventListener() {},
    removeEventListener() {},
  };
  const btnForward = {
    disabled: true,
    dataset: { tipMode: 'pill', tip: '다음 문서', key: 'Alt+→' },
    title: '',
    removeAttribute(attr) { if (attr === 'title') this.title = ''; },
    addEventListener() {},
    removeEventListener() {},
  };
  globalThis.document = {
    documentElement: { removeAttribute() {}, setAttribute() {}, style: { setProperty() {} } },
    body: { classList: { contains: () => false, toggle() {}, add() {}, remove() {} } },
    activeElement: null,
    getElementById: () => null,
    addEventListener() {},
    removeEventListener() {},
  };
  globalThis.window = {
    scrollY: 0,
    innerWidth: 1200,
    innerHeight: 800,
    scrollTo() {},
    addEventListener() {},
    removeEventListener() {},
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
  };

  try {
    let isImg = false;
    let tabId = 1;
    const controller = ux.createMdviewUx({
      elements: { btnBack, btnForward },
      post: (cmd, payload) => posted.push({ cmd, payload }),
      getIsImageTab: () => isImg,
      getActiveTabId: () => tabId,
    });
    controller.init({ has_doc: true, kind: 'markdown', active_tab_id: 1 });

    // Transition into an image tab opened from guide.md (even before host toggles isImg)
    tabId = 2;
    controller.onRenderState({
      has_doc: true,
      kind: 'image',
      active_tab_id: 2,
      can_back: true,
      back_title: 'guide.md',
      can_forward: false,
      forward_title: '',
      image: { src_url: 'https://example.com/a.png', image_gallery: [], image_gallery_index: 0 },
    });
    isImg = true;

    assert.equal(btnBack.disabled, false);
    assert.equal(btnBack.dataset.tip, '문서로 돌아가기: guide.md');
    assert.equal(controller.canGoBack(), true);
    assert.equal(controller.goBackOrPost(), false);
    assert.equal(posted.at(-1).cmd, 'back');

    // Background opener tab closes -> nav state updates immediately without rerendering image
    controller.setHostNavState(false, '', false, '');
    assert.equal(btnBack.disabled, true);
    assert.equal(btnBack.dataset.tip, '이전 문서');
    assert.equal(controller.canGoBack(), false);

    controller.destroy();
  } finally {
    globalThis.document = prevDoc;
    globalThis.window = prevWin;
  }
});

test('inline viewer script tags back/forward IPC with source_tab_id, guards side-button auxclick, and exposes __mdviewSetNavState', () => {
  assert.match(viewerScript, /cmd === 'back' \|\| cmd === 'forward'/);
  assert.match(viewerScript, /addEventListener\('auxclick'[\s\S]*?e\.button === 3 \|\| e\.button === 4[\s\S]*?e\.preventDefault\(\)/);
  assert.match(viewerScript, /window\.__mdviewSetNavState = \(nav\) =>/);
  assert.match(viewerScript, /문서로 돌아가기: \$\{backTitle\}/);
});
