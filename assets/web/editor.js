// The panel editor's page. Every change goes to the editor (editor.py), which checks it and draws the live preview.
// All text is added with textContent, never as HTML, because labels can contain anything.

const $ = (id) => document.getElementById(id);
const SIDES = { L: "Left side", T: "Top row", R: "Right side", B: "Bottom row" };
const FIXED = {
  18: ["MENU", "MENU is always here, so you can always leave a panel. It lists all your panels. On the MFD, press one to open it, or hold it to put it on the switch position you're on. "
    + "During a missile warning this button is MISL CLR instead: it clears the warning, and then it's MENU again."],
};

// The key is in the address only until the page has read it.
if (location.hash.length > 1) {
  sessionStorage.setItem("key", location.hash.slice(1));
  history.replaceState(null, "", location.pathname);
}
const KEY = sessionStorage.getItem("key") || "";

let info = {};            // things that don't change
let id = null;            // the panel you're editing
let panel = null;         // what's in it, as it is on this page
const revs = new Map();   // panel -> the editor's version of it
let now = {};             // the rest of the editor's last reply: notes, labels, your library, the switch and so on
let status = {};          // what the preview is doing
let tab = "button";
let selected = "11";
let mode = "edit";
let problem = null;       // {error, where}: why the last change wasn't used
let chooserOpen = {};     // key fields whose list is open
let stopRecording = null;

// ---- talking to the editor ----------------------------------------------------------
class Refused extends Error {
  constructor(code, reply) {
    super(reply.error || "Something went wrong.");
    this.code = code;
    this.reply = reply;
  }
}

async function ask(path, data) {
  const options = { headers: { "X-Editor-Key": KEY } };
  if (data !== undefined) {
    options.method = "POST";
    options.headers["Content-Type"] = "application/json";
    options.body = JSON.stringify(data);
  }
  const reply = await fetch(path, options);
  if (!reply.ok) throw new Refused(reply.status, await reply.json().catch(() => ({})));
  return reply;
}

const get = async (path) => (await ask(path)).json();
const post = async (path, data = {}) => (await ask(path, data)).json();

function report(e) {
  if (e instanceof Refused) toast(e.message);      // anything else means the editor has closed, which watch() notices
  else if (!(e instanceof TypeError)) console.error(e);
}

// Changes go one at a time. If you're faster than the editor, only your newest change to each panel is sent.
// The MFD's switch can change which panel you're editing at any moment, so every change says which panel it's for.
let sending = null;
let queue = [];           // changes that haven't been sent yet: {id, panel, merge}
let onItsWay = null;      // the one being sent

function change(edit, merge = null) {
  const next = structuredClone(panel);
  edit(next);
  panel = next;
  queue = [...queue.filter((c) => c.id !== id), { id, panel, merge }];
  sending ??= sendChanges().finally(() => { sending = null; follow(); });
  return sending;
}

async function sendChanges() {
  while (queue.length) {
    const sent = queue.shift();
    onItsWay = sent;
    try {
      const reply = await post("/api/panel", { id: sent.id, rev: revs.get(sent.id), panel: sent.panel, merge: sent.merge });
      onItsWay = null;
      revs.set(sent.id, reply.sent_rev);
      if (sent.id === id) problem = null;
      use(reply);
    } catch (e) {
      onItsWay = null;
      if (e instanceof Refused && e.code === 422) {
        if (sent.id === id) problem = e.reply;
        else toast(`Not used: ${e.message}.`);
        showProblem();
      } else if (e instanceof Refused && e.code === 409) {
        queue = queue.filter((c) => c.id !== sent.id);
        toast(e.message);
        await loadChanges().catch(report);
      } else {
        report(e);
      }
    }
  }
}

async function loadChanges() {
  const reply = await get("/api/changes");
  problem = null;
  use(reply);
  draw();
}

/** Use the editor's newest version of everything. Changes here that it hasn't seen yet are always kept.
 *  keepMine: also keep a change it refused, so you can fix it. */
function use(reply, keepMine = false) {
  if (reply.stamp < now.stamp) return;          // a newer reply has already arrived
  const moved = reply.id !== id;
  id = reply.id;
  revs.set(id, reply.rev);
  if (moved) leavePanel();
  const newer = queue.find((c) => c.id === id) || (onItsWay?.id === id ? onItsWay : null);
  if (newer) panel = newer.panel;
  else if (moved || !keepMine) panel = reply.panel;
  now = reply;
  showAround();
  if (moved) draw();
}

/** You're about to see a different panel, so forget what only belonged to the last one. */
function leavePanel() {
  stopRecording?.();
  stopDrag?.();
  problem = chosenWidget = usedSet = setForm = null;
  chooserOpen = {};
}

let busy = 0;             // requests whose replies will also bring this page up to date
let following = false;
/** Catch up with changes made somewhere else, such as with the MFD's switch or in another tab. */
async function follow() {
  if (following || busy || sending || !(status.stamp > now.stamp)) return;
  following = true;
  let more = false;
  try {
    const reply = await get("/api/changes");
    if (!busy && !sending && reply.stamp > now.stamp) {
      const same = reply.id === id && reply.rev === revs.get(id);
      const moved = reply.id !== id;
      if (!same) problem = null;
      use(reply, same);
      if (!moved && (!same || tab === "panels")) draw();
      more = true;
    }
  } catch (e) {
    report(e);
  } finally {
    following = false;
  }
  if (more) follow();
}

async function command(path, data = {}) {
  busy += 1;
  try {
    return await runCommand(path, data);
  } finally {
    busy -= 1;
    follow();
  }
}

/** Returns the editor's reply, or false if it was refused. */
async function runCommand(path, data) {
  stopRecording?.();
  if (sending) await sending;
  if (path.startsWith("/api/save") && problem) {
    toast(`Fix this first: ${problem.error}`);
    return false;
  }
  if (path === "/api/undo" && problem) {       // the last change was never used, so just drop it
    await loadChanges().catch(report);
    return true;
  }
  try {
    const reply = await post(path, { id, rev: revs.get(id), ...data });
    const dropped = problem && reply.id !== id ? problem.error : null;
    problem = null;
    use(reply);
    draw();
    if (dropped) toast(`Your last change wasn't used: ${dropped}.`);
    return reply;
  } catch (e) {
    if (e instanceof Refused && e.code === 409) {
      toast(e.message);
      await loadChanges().catch(report);
    } else {
      report(e);
    }
    return false;
  }
}

// ---- live preview --------------------------------------------------------------------
const canvas = $("screen");
const brush = canvas.getContext("2d");
const visible = () => new Promise((done) => {
  const check = () => {
    if (document.hidden) return;
    document.removeEventListener("visibilitychange", check);
    done();
  };
  document.addEventListener("visibilitychange", check);
  check();
});
const pause = (ms) => new Promise((done) => { setTimeout(done, ms); });

async function watch() {
  let after = -1;
  let have = -1;
  let failed = 0;
  for (;;) {
    await visible();
    try {
      const reply = await ask(`/api/frame?after=${after}&have=${have}`);
      failed = 0;
      $("stopped").hidden = true;
      if (reply.status === 204) continue;
      const pixels = await reply.arrayBuffer();
      after = Number(reply.headers.get("X-No"));
      if (pixels.byteLength) {
        const size = Math.round(Math.sqrt(pixels.byteLength / 4));
        if (canvas.width !== size) canvas.width = canvas.height = size;
        brush.putImageData(new ImageData(new Uint8ClampedArray(pixels), size, size), 0, 0);
        have = Number(reply.headers.get("X-Frame"));
      }
      status = JSON.parse(reply.headers.get("X-Status"));
      showStatus();
      follow();
    } catch (e) {
      if (e instanceof Refused && e.code === 403) {
        stopped("Open the editor from the MFD app's tray menu", "This page is from an earlier time, or wasn't opened by the editor.");
        return;
      }
      failed += 1;
      if (failed >= 3) $("stopped").hidden = false;
      await pause(700);
    }
  }
}

function stopped(title, text) {
  $("stopped-title").textContent = title;
  $("stopped-text").textContent = text;
  $("stopped").hidden = false;
}

// ---- building the page ------------------------------------------------------------------
/** Make an element. Text is always added as text. */
function el(tag, props = {}, ...children) {
  const { data, on, role, ariaLabel, ...rest } = props;
  const node = Object.assign(document.createElement(tag), rest);
  if (role) node.setAttribute("role", role);
  if (ariaLabel) node.setAttribute("aria-label", ariaLabel);
  for (const [k, v] of Object.entries(data || {})) node.dataset[k] = v;
  for (const [k, v] of Object.entries(on || {})) node.addEventListener(k, v);
  node.append(...children.filter((c) => c !== null && c !== undefined && c !== false));
  return node;
}

const button = (text, click, className = "") => el("button", { type: "button", className, on: { click } }, text);

let lastId = 0;
function field(name, control, hint = null) {
  control.id ||= `field-${lastId += 1}`;
  return el("div", { className: "field" }, el("label", { htmlFor: control.id }, name), control,
    hint && el("p", { className: "hint" }, hint));
}

function select(options, value, pick, name) {
  const node = el("select", { data: { name } });
  for (const [key, text, group] of options) {
    let parent = node;
    if (group) {
      parent = [...node.querySelectorAll("optgroup")].find((g) => g.label === group);
      if (!parent) {
        parent = el("optgroup", { label: group });
        node.append(parent);
      }
    }
    parent.append(el("option", { value: key }, text));
  }
  node.value = value;
  node.addEventListener("change", () => pick(node.value));
  return node;
}

const hex = (c) => `#${c.map((v) => v.toString(16).padStart(2, "0")).join("")}`;
const rgb = (text) => [1, 3, 5].map((i) => parseInt(text.slice(i, i + 2), 16));
const words = (b) => b.label.split(/\s+/).filter(Boolean).join(" ");
const isArrow = (b) => b.label === "+" || b.label === "-";
const titleOf = (key) => {
  const b = panel.buttons[key];
  if (FIXED[key]) return FIXED[key][0];
  if (!b) return "empty";
  return (isArrow(b) ? b.name : words(b)) || b.name || "no words";
};
/** The black buttons have no numbers, so they're named after the green ones beside them. */
const shortName = (key) => {
  if (!key.startsWith("i")) return key;
  const n = Number(key.slice(1)) - 1;
  const before = Math.floor(n / 4) * 5 + (n % 4) + 1;
  return `${before}/${before + 1}`;
};
const keyTitle = (key) => `${key.startsWith("i") ? "Black button" : "Button"} ${shortName(key)}`;
const prettyCombo = (combo) => {
  const names = new Map([...info.modifiers, ...info.keys]);
  return combo.split("+").map((k) => names.get(k) || k);
};
const presetOf = (id) => info.presets.find((p) => p.id === id);

let toastTimer = 0;
function toast(text, action = null) {
  clearTimeout(toastTimer);
  const box = $("toast");
  box.replaceChildren(el("span", {}, text));
  if (action) box.append(button(action[0], () => { box.hidden = true; action[1](); }, "plain"));
  box.hidden = false;
  toastTimer = setTimeout(() => { box.hidden = true; }, action ? 8000 : 5000);
}

// ---- the MFD ---------------------------------------------------------------------------
const EDGE = 10.5;      // the same as --edge in editor.css
const holding = new Map();      // pointer or keyboard key -> the button it's holding down

function buildMfd() {
  for (const [key, [x, y, side]] of Object.entries(info.places)) {
    const at = (v) => EDGE + v * (100 - 2 * EDGE);
    const black = key.startsWith("i");
    const node = el("button", { type: "button", className: `key ${black ? "black" : "green"}`, data: { key } }, black ? "" : key);
    const depth = EDGE / 2;
    node.style.left = `${side === "L" ? depth : side === "R" ? 100 - depth : at(x)}%`;
    node.style.top = `${side === "T" ? depth : side === "B" ? 100 - depth : at(y)}%`;
    node.addEventListener("click", () => { if (mode === "edit") choose(key); });
    node.addEventListener("pointerdown", (e) => {
      if (mode !== "try" || e.button !== 0) return;
      node.setPointerCapture(e.pointerId);
      hold(`pointer ${e.pointerId}`, key);
    });
    for (const done of ["pointerup", "pointercancel", "lostpointercapture"]) {
      node.addEventListener(done, (e) => letGo(`pointer ${e.pointerId}`));
    }
    node.addEventListener("keydown", (e) => {
      if (mode !== "try" || (e.key !== "Enter" && e.key !== " ")) return;
      e.preventDefault();
      if (!e.repeat) hold(`key ${e.key}`, key);
    });
    node.addEventListener("keyup", (e) => letGo(`key ${e.key}`));
    $("mfd").append(node);
  }
  buildBezel();
  $("glass").addEventListener("pointerdown", startDrag);
  $("glass").addEventListener("click", (e) => {
    if (mode !== "edit" || tab === "widgets") return;
    const box = $("glass").getBoundingClientRect();
    const px = (e.clientX - box.left) / box.width;
    const py = (e.clientY - box.top) / box.height;
    let best = null;
    for (const [key, [x, y, w, h]] of Object.entries(now.labels)) {
      const dx = Math.max(x - px, 0, px - x - w);
      const dy = Math.max(y - py, 0, py - y - h);
      const far = Math.hypot(dx, dy);
      if (far < 0.025 && (!best || far < best[0])) best = [far, key];
    }
    if (best) choose(best[1]);
  });
  window.addEventListener("blur", () => { for (const id of [...holding.keys()]) letGo(id); });
}

// Presses are sent in order, so a quick tap can never arrive as "released, pressed".
let pressing = Promise.resolve();
function sendPress(key, down) {
  pressing = pressing.then(() => post("/api/press", { button: key, down })).catch(report);
}

function hold(id, key) {
  if (holding.has(id)) return;
  holding.set(id, key);
  sendPress(key, true);
  showKeys();
}

function letGo(id) {
  const key = holding.get(id);
  if (key === undefined) return;
  holding.delete(id);
  sendPress(key, false);
  showKeys();
}

function choose(key) {
  stopRecording?.();
  selected = key;
  tab = "button";
  draw();
}

function setMode(next) {
  stopRecording?.();
  for (const id of [...holding.keys()]) letGo(id);
  mode = next;
  post("/api/mode", { mode }).catch(report);
  if (mode === "try" && status.playing) post("/api/show", { situation: "flying" }).catch(report);
  draw();
}

function showKeys() {
  const down = new Set([...holding.values(), ...(status.down || [])]);
  const noted = new Set((now.notes || []).map((n) => n.where));
  for (const node of $("mfd").querySelectorAll(".key")) {
    const { key } = node.dataset;
    const fixed = key in FIXED;
    const picked = mode === "edit" && tab === "button" && key === selected;
    node.setAttribute("aria-pressed", mode === "edit" ? String(picked) : String(down.has(key)));
    node.classList.toggle("empty", !fixed && !panel.buttons[key]);
    node.classList.toggle("fixed", fixed);
    node.classList.toggle("down", down.has(key));
    node.classList.toggle("noted", mode === "edit" && noted.has(`button ${key}`));
    const name = `${keyTitle(key)}: ${titleOf(key)}`;
    node.title = name;
    node.setAttribute("aria-label", mode === "try" ? `Press ${name}` : name);
  }
  const box = mode === "edit" && tab === "button" ? now.labels?.[selected] : null;
  const outline = $("outline");
  outline.hidden = !box;
  if (box) {
    const [x, y, w, h] = box.map((v) => v * 100);
    outline.style.left = `${x - 0.7}%`;
    outline.style.top = `${y - 0.7}%`;
    outline.style.width = `${w + 1.4}%`;
    outline.style.height = `${h + 1.4}%`;
  }
  showBoxes();
}

// ---- situations and messages ---------------------------------------------------------------
// The situations, in the groups they're listed in. One that isn't here yet goes at the end, under "More".
const SITUATION_GROUPS = [
  ["Flying", ["flying", "landed", "gear", "vtol", "nav", "quantum"]],
  ["Your buttons", ["second_press", "turrets", "eject"]],
  ["Alerts", ["hit", "missile", "warnings", "hangar"]],
  ["Ship and pilot", ["powered_down", "ship_power", "on_foot", "seat", "death"]],
  ["The MFD app", ["inactive", "startup", "closing"]],
];

function buildSituations() {
  const show = (situation) => post("/api/show", { situation }).catch(report);
  const known = info.situations;
  const groups = SITUATION_GROUPS.map(([title, ids]) => [title, ids.filter((id) => id in known)]);
  const listed = new Set(groups.flatMap(([, ids]) => ids));
  groups.push(["More", Object.keys(known).filter((id) => !listed.has(id))]);
  for (const [title, ids] of groups) {
    if (!ids.length) continue;
    const heading = el("h3", { id: `situations-${title.toLowerCase().replaceAll(" ", "-")}` }, title);
    const group = el("div", { className: "situation-group", role: "group" }, heading);
    group.setAttribute("aria-labelledby", heading.id);
    const options = el("optgroup", { label: title });       // the same choices, for narrow windows
    for (const id of ids) {
      group.append(el("button", { type: "button", data: { id }, on: { click: () => show(id) } }, known[id]));
      options.append(el("option", { value: id }, known[id]));
    }
    $("situations").append(group);
    $("situation-list").append(options);
  }
  $("situation-list").addEventListener("change", (e) => show(e.target.value));
}

// what the MFD app says about showing the preview
const ON_MFD = {
  closed: "This is a preview. To use Show on MFD, start the MFD app first.",
  starting: "This is a preview. The MFD app is starting.",
  ready: "This is a preview. Show on MFD puts it on your MFD too, and nothing is sent to the game.",
  game: "This is a preview. Show on MFD is off while Star Citizen is running.",
  screen: "This is a preview. The MFD's screen isn't connected.",
  setup: "This is a preview. Show on MFD is off while you're mapping or calibrating the MFD.",
};
let lastPicked = null;

function showOnMfd() {
  const state = status.mfd || "closed";
  const on = state === "showing";
  const node = $("on-mfd");
  node.disabled = !on && state !== "ready";
  node.setAttribute("aria-pressed", String(on));
  const does = mode === "try" ? "Press its buttons to try them" : "Press its buttons to choose them here";
  const text = on ? `This is on your MFD too. ${does}. Its switch and SYM change panels. Nothing is sent to the game.`
    : ON_MFD[state] || ON_MFD.setup;
  if ($("safe").textContent !== text) $("safe").textContent = text;
  const [count, key] = status.picked || [0, ""];
  if (lastPicked !== null && count !== lastPicked && mode === "edit" && key) choose(key);
  lastPicked = count;
  for (const name of ["glow", "brightness"]) {      // the MFD's knob and CONT can change these
    const slider = $("pane").querySelector(`input[data-name="${name}"]`);
    if (slider && document.activeElement !== slider) slider.refresh(status[name]);
  }
}

let shownText = null;
let shownSent = -1;
function showStatus() {
  const name = status.demo ? `${keyTitle(status.demo)}: ${titleOf(status.demo)}` : info.situations[status.situation];
  const text = status.text ? `${name}. ${status.text}` : name;
  if (text !== shownText) {
    shownText = text;
    $("playing").textContent = text;
  }
  for (const node of $("situations").querySelectorAll("button")) {
    node.setAttribute("aria-pressed", String(!status.demo && node.dataset.id === status.situation));
  }
  if (document.activeElement !== $("situation-list")) $("situation-list").value = status.situation;
  const demo = $("pane").querySelector('[data-name="demo"]');
  if (demo) demo.textContent = status.demo === selected ? "Stop" : "Show it";
  if (mode === "try" && status.sent_count !== shownSent) showSent();
  showOnMfd();
  showKeys();
}

function showAround() {
  const { unsaved, can_undo: canUndo, can_redo: canRedo, notes } = now;
  const others = now.library.filter((p) => p.unsaved && p.id !== id).length;
  const some = (n) => `${n} ${unsaved ? "" : "other "}panel${n === 1 ? "" : "s"} not saved yet`;
  $("saved").textContent = others ? some(others + (unsaved ? 1 : 0)) : unsaved ? "Not saved yet" : "Saved";
  $("saved").classList.toggle("unsaved", unsaved || others > 0);
  $("save-all").hidden = !others;
  showPanels();
  $("save").disabled = $("discard").disabled = !unsaved && !problem;
  $("undo").disabled = !canUndo && !problem;
  $("redo").disabled = !canRedo;
  for (const node of $("situations").querySelectorAll("button")) {
    const missing = !now.can_show.includes(node.dataset.id);
    node.disabled = missing;
    node.title = missing ? "This needs a matching button with a key" : "";
  }
  for (const option of $("situation-list").options) option.disabled = !now.can_show.includes(option.value);
  showControls();
  $("notes").hidden = !notes.length;
  $("notes-title").textContent = `${notes.length} thing${notes.length === 1 ? "" : "s"} to check`;
  $("notes-list").replaceChildren(...notes.map((n) => el("li", {}, button(n.text, () => goTo(n.where)))));
  showKeys();
  showProblem();
  showButtonNotes();
}

function goTo(where) {
  const [kind, name] = where.split(" ");
  if (mode === "try") setMode("edit");
  if (kind === "button") return choose(name);
  tab = { color: "colors", colors: "colors", groups: "groups", style: "style", widgets: "widgets", panels: "panels" }[kind] || tab;
  return draw();
}

function showProblem() {
  const line = $("pane").querySelector('[data-name="problem"]');
  if (line) {
    line.hidden = !problem;
    line.textContent = problem ? `Not used yet: ${problem.error}.` : "";
  }
  $("save").disabled = $("discard").disabled = !now.unsaved && !problem;
  $("undo").disabled = !now.can_undo && !problem;
}

function showButtonNotes() {
  const box = $("pane").querySelector('[data-name="button-notes"]');
  if (!box) return;
  const mine = now.notes.filter((n) => n.where === `button ${selected}`);
  box.hidden = !mine.length;
  box.replaceChildren(...mine.map((n) => el("p", {}, n.text)));
}

// ---- the side panel ------------------------------------------------------------------------
function draw() {
  const pane = $("pane");
  const active = pane.contains(document.activeElement) ? document.activeElement : null;
  const focused = active?.dataset.name;
  const typing = active?.matches('textarea, input[type="text"]') ? [active.selectionStart, active.selectionEnd] : null;
  const samePanel = pane.dataset.panel === id;
  const scrolled = pane.dataset.shows === `${mode} ${tab} ${selected} ${id}` ? pane.scrollTop : 0;
  document.body.classList.toggle("editing", mode === "edit");
  document.body.classList.toggle("arranging", mode === "edit" && tab === "widgets");
  $("mode-edit").setAttribute("aria-pressed", String(mode === "edit"));
  $("mode-try").setAttribute("aria-pressed", String(mode === "try"));
  $("tabs").hidden = mode === "try";
  for (const node of $("tabs").children) {
    const open = node.dataset.tab === tab;
    node.setAttribute("aria-selected", String(open));
    node.tabIndex = open ? 0 : -1;
    if (open) pane.setAttribute("aria-labelledby", node.id);
  }
  if (tab === "controls") pane.removeAttribute("aria-labelledby");       // (it has no tab: it opens from the controls on the MFD)
  pane.ariaLabel = tab === "controls" ? "Other controls" : null;
  const parts = mode === "try" ? tryPane() : { panels: panelsPane, button: buttonPane, keys: keysPane, controls: controlsPane, widgets: widgetsPane, style: stylePane, colors: colorsPane, groups: groupsPane, desk: deskPane, settings: settingsPane }[tab]();
  pane.replaceChildren(...parts.filter(Boolean));
  pane.dataset.shows = `${mode} ${tab} ${selected} ${id}`;
  pane.dataset.panel = id;
  pane.scrollTop = scrolled;
  // if the MFD's switch changes panels while you're typing, the rest mustn't go into the new panel
  if (focused && (samePanel || !active.matches('textarea, input:not([type="checkbox"], [type="radio"]), select'))) {
    const again = pane.querySelector(`[data-name="${CSS.escape(focused)}"]`);
    again?.focus({ preventScroll: true });
    if (typing && again?.setSelectionRange) again.setSelectionRange(...typing);
  }
  shownSent = -1;
  if (mode === "try") showSent();
  showAround();
  showDeskFaces();
}

const problemLine = () => el("p", { className: "error", role: "alert", hidden: true, data: { name: "problem" } });

// ---- your panels and the switch
// Adding, deleting and swapping panels happens straight away. Changes inside a panel still have to be saved.
const panelOf = (pid) => now.library.find((p) => p.id === pid);
const nameOf = (pid) => panelOf(pid)?.name ?? "That panel";
const positionsOf = (pid) => Object.keys(now.switch).filter((p) => now.switch[p].includes(pid));

/** A small button that opens a list. options: [value, text, group]. */
function picker(text, title, name, options, pick) {
  const list = select([["", title], ...options], "", (value) => {
    list.value = "";
    if (value) pick(value);
  }, name);
  list.firstChild.hidden = list.firstChild.disabled = true;
  list.setAttribute("aria-label", title);
  list.disabled = !options.length;
  return el("label", { className: "picker", title }, el("span", {}, text), list);
}

/** Put these panels on a switch position. */
async function setPosition(position, ids, open, text) {
  const was = now.switch[position];
  const before = id;
  if (await command("/api/switch", { position, was, ids, open })) {
    toast(`${text} This is already saved.`, ["Undo", () => command("/api/switch", { position, was: ids, ids: was, open: before })]);
  }
}

async function addPanel(kind, position = null, instead = null) {
  const before = id;
  const was = position && now.switch[position];
  const reply = await command("/api/library/add", { kind, position, instead });
  if (!reply) return;
  const { added } = reply;
  if (mode === "try") setMode("edit");
  tab = "panels";
  draw();
  $("pane").querySelector('[data-name="panel name"]')?.select();
  toast(`${nameOf(added)} was added${position ? ` to ${position}` : ""}. Type a name for it.`, ["Undo", async () => {
    if (position && !await command("/api/switch", { position, was: reply.switch[position], ids: was, open: before })) return;
    if (await command("/api/library/delete", { panel: added }) && panelOf(before)) await command("/api/select", { open: before });
  }]);
}

let deletedAt = -Infinity;
async function deletePanel(pid) {
  if (performance.now() - deletedAt < 1500) return;      // the second click of a double-click, now on another panel's button
  deletedAt = performance.now();
  const name = nameOf(pid);
  const reply = await command("/api/library/delete", { panel: pid });
  if (!reply) return;
  toast(`${name} was deleted. You can also put it back from Recently deleted.`,
    ["Undo", () => command("/api/library/restore", { file: reply.file })]);
}

/** Put a panel's name on its button, with a dot if it has unsaved changes. */
function fillName(node, { name, unsaved }) {
  node.replaceChildren(name, ...(unsaved ? [el("i", { className: "dot", role: "img", ariaLabel: "not saved yet" })] : []));
}

const choosePanel = (pid, position = null) => command("/api/select", { open: pid, position });

const newPanels = () => (now.library.length >= info.limits.panels ? []
  : [["new blank", "New blank panel", "New panel"], ["new copy", `A copy of ${nameOf(id)}`, "New panel"],
    ...(info.ready_made || []).map(([k, name]) => [`new ready:${k}`, name, "Ready-made panel"])]);

function panelChip(pid, position) {
  const item = panelOf(pid);
  const { name } = item;
  const ids = now.switch[position] || [];
  // if you opened a panel that isn't on this position, mark it wherever it is
  const here = pid === id && (position === now.position || !(now.switch[now.position] || []).includes(id));
  const pick = button("", () => choosePanel(pid, position), "pick");
  fillName(pick, item);
  pick.dataset.name = `panel ${position} ${pid}`;
  pick.title = `Edit ${name}${item.unsaved ? " (not saved yet)" : ""}`;
  pick.setAttribute("aria-pressed", String(here));
  if (!position) return el("span", { className: "chip" }, pick);
  const at = ids.indexOf(pid);
  const options = [...now.library.filter((p) => p.id !== pid)
    .map((p) => [`put ${p.id}`, ids.includes(p.id) ? `${p.name} (swap their order)` : p.name, "Put here instead"]),
  ...newPanels(), ...(ids.length > 1 ? [["remove", `Take ${name} off ${position}`, "Other"]] : [])];
  return el("span", { className: "chip" }, pick, picker("Swap", `Swap ${name} on ${position}`, `swap ${position} ${pid}`, options, (value) => {
    const [what, next] = value.split(" ");
    if (what === "new") return addPanel(next, position, pid);
    if (what === "remove") {
      return setPosition(position, ids.filter((p) => p !== pid), null, `${name} is off ${position}, but still in your library.`);
    }
    const other = ids.indexOf(next);
    const changed = ids.with(at, next);
    if (other >= 0) changed[other] = pid;
    return setPosition(position, changed, next, other >= 0 ? `${name} and ${nameOf(next)} swapped places on ${position}.`
      : `${nameOf(next)} is now on ${position}, instead of ${name}.`);
  }));
}

let shownPanels = "";
function showPanels() {
  const looks_ = JSON.stringify([now.library, now.switch, now.position, id]);
  if (looks_ === shownPanels) return;          // don't close a list that's open
  shownPanels = looks_;
  const bar = $("panels");
  const focused = bar.contains(document.activeElement) ? document.activeElement.dataset.name : null;
  const groups = Object.entries(now.switch).map(([position, ids]) => {
    const add = picker("Add", `Add a panel to ${position}`, `add ${position}`, ids.length >= info.limits.on_position ? []
      : [...now.library.filter((p) => !ids.includes(p.id)).map((p) => [`put ${p.id}`, p.name, "Add from your library"]), ...newPanels()],
    (value) => {
      const [what, next] = value.split(" ");
      if (what === "new") return addPanel(next, position);
      return setPosition(position, [...ids, next], next, `${nameOf(next)} is on ${position} too. SYM moves between its panels.`);
    });
    return el("div", {
      className: `position${position === now.position ? " here" : ""}`, role: "group", ariaLabel: `Switch position ${position}`,
    }, el("strong", {}, position), ...ids.map((pid) => panelChip(pid, position)), add);
  });
  const rest = now.library.filter((p) => !positionsOf(p.id).length);
  if (rest.length) {
    groups.push(el("div", { className: "position", role: "group", ariaLabel: "Not on the switch" },
      rest.some((p) => p.id === id) && panelChip(id, null),
      picker(`Others (${rest.length})`, "Panels that aren't on the switch", "others", rest.map((p) => [p.id, p.name]), (pid) => choosePanel(pid))));
  }
  for (const p of now.library) {           // and in the Panels tab, as you type
    const node = $("pane").querySelector(`[data-name="library ${p.id}"]`);
    if (node) fillName(node, p);
  }
  bar.replaceChildren(...groups);
  if (focused) bar.querySelector(`[data-name="${CSS.escape(focused)}"]`)?.focus({ preventScroll: true });
}

// ---- a backup: your whole setup in one file, to keep somewhere safe or take to another PC
let restoring = null;        // {backup, about, name}: a backup file you've chosen, until you say whether to use it

async function saveBackup() {
  try {
    const backup = await get("/api/backup");
    const link = el("a", {
      href: URL.createObjectURL(new Blob([JSON.stringify(backup, null, 1)], { type: "application/json" })),
      download: `SC MFD backup ${backup.made.slice(0, 10)}.json`,
    });
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(link.href), 10000);
    const unsaved = now.library.some((p) => p.unsaved);
    toast(`Your browser has saved the backup file, usually in Downloads.${unsaved ? " Changes you haven't saved yet aren't in it." : ""}`);
  } catch (e) {
    report(e);
  }
}

async function chooseBackup(file) {
  if (!file) return;
  let backup = null;
  try {
    if (file.size <= 2000000) backup = JSON.parse(await file.text());
  } catch {
    // it isn't JSON, so it isn't a backup
  }
  if (backup === null || typeof backup !== "object") {
    toast("That isn't an SC MFD backup file.");
    return;
  }
  try {
    const reply = await post("/api/restore", { backup, check: true });
    restoring = { backup, about: reply.restore, name: file.name };
    draw();
  } catch (e) {
    report(e);
  }
}

async function useBackup() {
  const { backup } = restoring;
  restoring = null;
  const reply = await command("/api/restore", { backup });
  if (!reply) return;
  info.settings = reply.settings;
  showSetup();
  const settings = reply.settings_sent ? " Its settings were given to the MFD app."
    : reply.settings_in_backup ? " Its settings weren't used, because the MFD app isn't running. Start it and restore again to use them." : "";
  toast(`Restored ${reply.restored.panels} panel${reply.restored.panels === 1 ? "" : "s"}.${settings} What you had before is in my-setup\\older, as ${reply.restored.kept}.`);
}

function backupSection() {
  const pick = el("input", {
    type: "file", accept: ".json,application/json", hidden: true, data: { name: "backup file" },
    on: { change: (e) => { chooseBackup(e.target.files[0]); e.target.value = ""; } },
  });
  const rows = [el("span", { className: "name" }, "Back up and restore"),
    el("p", { className: "hint" }, "A backup is one file with all your panels, what's on the switch, the panels that change by themselves, "
      + "the other controls, your color sets and the Settings tab's settings. Keep one somewhere safe, or take it to another PC."),
    el("div", { className: "row wrap" }, button("Save a backup file", saveBackup),
      button("Restore from a backup file", () => pick.click()), pick)];
  if (restoring) {
    const { about, name } = restoring;
    const count = about.panels.length;
    rows.push(el("div", { className: "tip caution", role: "alert", data: { name: "restore ask" } },
      el("strong", {}, `Replace your setup with ${name}?`),
      el("p", {}, `It has ${count} panel${count === 1 ? "" : "s"}: ${about.panels.join(", ")}.${about.made ? ` It was made on ${about.made}.` : ""}`),
      el("p", {}, "Everything a backup holds is replaced, and changes you haven't saved are lost. What you have now is kept first, "
        + "as a backup of its own in my-setup\\older."),
      el("div", { className: "row wrap" }, button("Replace my setup", useBackup, "main"), button("Keep what I have", () => { restoring = null; draw(); }))));
  }
  return el("div", { className: "field" }, ...rows);
}

async function useEverywhere(what) {
  const reply = await command("/api/everywhere", { what });
  if (!reply) return;
  if (!reply.count) toast(`Every panel already has this ${what === "colors" ? "panel's colors" : "style"}.`);
  else {
    toast(`Changed ${reply.count} other panel${reply.count === 1 ? "" : "s"}. Press Save all to use ${reply.count === 1 ? "it" : "them"} on the MFD.`,
      ["Undo", () => command("/api/everywhere/undo")]);
  }
}

// ---- panels that change by themselves: for each switch position, one panel for each situation (situation.py)
const SITUATIONS_ = [["foot", "On foot", "or in EVA"], ["seat", "In a ship", "any seat"],
  ["seat:PILOT", "Pilot seat", ""], ["seat:GUNNER", "Gunner seat", "such as the MOLE's mining turrets"]];
const SEATS = [["", "Any seat"], ["PILOT", "Pilot seat"], ["GUNNER", "Gunner seat"]];
const shipTyped = {};        // position -> [the ship's name you're typing, its seat], so a redraw doesn't lose them

function situationTitle(key) {
  const base = SITUATIONS_.find(([k]) => k === key);
  if (base) return base[1];
  const [, ships, role] = key.split(":");
  const names = ships.split(", ");
  const which = names.length > 1 ? `${names.slice(0, -1).join(", ")} or ${names.at(-1)}` : names[0];
  return `In a ${which}${role ? `: ${role.toLowerCase()} seat` : ""}`;
}

/** Where this panel shows by itself: ["on foot (1)", ...]. */
function autoUses(pid) {
  return Object.entries(now.auto || {}).flatMap(([position, rules]) => Object.entries(rules)
    .filter(([, p]) => p === pid).map(([key]) => {
      const title = situationTitle(key);            // ships' names stay in capitals
      return `${title[0].toLowerCase()}${title.slice(1)} (${position})`;
    }));
}

async function setAuto(position, situation, pid) {
  const was = (now.auto[position] || {})[situation] ?? null;
  return command("/api/auto", { position, situation, panel: pid || null, was });
}

/** One situation's panel. Any panel in your library: one that isn't on the position yet goes on it too. */
function autoPicker(position, situation, value, none, pick = (v) => setAuto(position, situation, v)) {
  const on = now.switch[position] || [];
  const others = `Others (also puts it on position ${position})`;
  const options = [["", none], ...on.map((pid) => [pid, nameOf(pid)]),
    ...now.library.filter((p) => !on.includes(p.id)).map((p) => [p.id, p.name, others])];
  const node = select(options, value || "", pick, `auto ${position} ${situation}`);
  node.setAttribute("aria-label", `${situationTitle(situation)}, on position ${position}`);
  if (value && !on.includes(value)) {       // taken off the position since: it doesn't count until it's back
    node.classList.add("problem");
    node.title = `${nameOf(value)} isn't on position ${position} any more, so this doesn't count`;
  }
  return node;
}

const autoOpen = new Set();   // positions with nothing chosen yet that you've opened to set up

function autoRow(title, about, ...controls) {
  return el("div", { className: "auto" }, el("span", { className: "situation" }, title, about && el("span", { className: "hint" }, ` \u00b7 ${about}`)),
    el("div", { className: "row" }, ...controls));
}

function autoPosition(position) {
  const rules = now.auto[position] || {};
  const any = Object.keys(rules).length;
  const head = el("span", { className: "name" }, `Position ${position}${any ? "" : ": by hand only"}`);
  const section = (...children) => el("section", { className: "field", role: "group", ariaLabel: `Position ${position}` }, head, ...children);
  if (!any && !autoOpen.has(position)) {
    return section(el("div", {}, button("Choose panels for situations", () => { autoOpen.add(position); draw(); })));
  }
  const rows = SITUATIONS_.map(([key, title, about]) => autoRow(title, about,
    autoPicker(position, key, rules[key], key.startsWith("seat:") ? "Same as in a ship" : "Nothing: keep what's showing")));
  const ships = Object.entries(rules).filter(([key]) => key.startsWith("ship:"));
  for (const [key, pid] of ships) {
    rows.push(autoRow(situationTitle(key), "", autoPicker(position, key, pid, "Nothing (take this ship off)"),
      Object.assign(button("\u2715", () => setAuto(position, key, null), "plain remove"),
        { title: "Take this ship off", ariaLabel: `Take this off: ${situationTitle(key)}` })));
  }
  if (ships.length < info.limits.ship_rules) {
    const typed = shipTyped[position] ||= ["", ""];
    const name = el("input", {
      type: "text", className: "caps", value: typed[0], maxLength: (info.limits.ship_name + 2) * info.limits.ships_in_rule,
      placeholder: "MOLE, PROSPECTOR",
      spellcheck: false, data: { name: `auto ${position} ship` }, on: { input: (e) => { typed[0] = e.target.value; } },
    });
    name.setAttribute("list", "ships-seen");
    name.setAttribute("aria-label", "Ships' names, or parts of them, with commas between");
    const seat = select(SEATS, typed[1], (v) => { typed[1] = v; }, `auto ${position} seat`);
    seat.setAttribute("aria-label", "Which seat");
    const panelFor = autoPicker(position, "ship:NEW", "", "Its panel\u2026", async (pid) => {
      const ship = typed[0].trim().toUpperCase().split(/\s+/).join(" ");
      if (!ship) {
        toast("Type a ship's name first, or part of it: MOLE is any ship with MOLE in its name, and MOLE, PROSPECTOR is either.");
        draw();
        return;
      }
      if (await setAuto(position, `ship:${ship}${typed[1] ? `:${typed[1]}` : ""}`, pid)) shipTyped[position] = ["", ""];
      draw();
    });
    panelFor.setAttribute("aria-label", "Its panel");
    rows.push(el("div", { className: "auto" }, el("span", { className: "situation" }, "In a particular ship",
      el("span", { className: "hint" }, " \u00b7 names or parts of them, with commas between")), el("div", { className: "row" }, name, seat),
    el("div", { className: "row" }, panelFor)));
  }
  return section(...rows);
}

function autoSection() {
  // the ships you've sat in first, then every ship in the ship list
  const seen = el("datalist", { id: "ships-seen" },
    ...[...new Set([...(now.ships || []), ...(info.all_ships || [])])].map((s) => el("option", { value: s })));
  return [el("hr"), el("div", { className: "field" }, el("span", { className: "name" }, "Changes by itself"),
    el("p", { className: "hint" }, "Each switch position can show a panel by itself for what you're doing in the game, one "
      + "panel for each situation. The most particular one wins: a ship and seat, then a ship, then a kind of seat, then any "
      + "seat. If nothing fits, the panel that's showing stays. SYM and MENU still choose by hand, until what you're doing "
      + "changes. It needs the game's telemetry, and it can be switched off in Settings."),
    seen), ...Object.keys(now.switch).map(autoPosition)];
}

function panelsPane() {
  const full = now.library.length >= info.limits.panels;
  const on = positionsOf(id);
  const uses = now.auto ? autoUses(id) : [];
  const name = el("input", {
    type: "text", value: panel.name, className: "caps", spellcheck: false, maxLength: info.limits.panel_name, data: { name: "panel name" },
    on: {
      input: (e) => change((p) => { p.name = e.target.value; }, "panel name"),
      change: () => draw(),
    },
  });
  const add = (kind, title, about) => el("button", {
    type: "button", disabled: full, data: { name: `new ${kind}` }, on: { click: () => addPanel(kind) },
  }, el("strong", {}, title), el("span", {}, about));
  const list = (text) => (text.length > 1 ? `${text.slice(0, -1).join(", ")} and ${text.at(-1)}` : text[0]);
  const parts = [el("div", { className: "head" }, el("h2", {}, "Panels"), el("span", {}, `${now.library.length} of ${info.limits.panels}`)),
    problemLine(),
    field("This panel's name", name, `Up to ${info.limits.panel_name} letters. ${on.length ? `It's on switch position${on.length > 1 ? "s" : ""} ${list(on)}.` : "It isn't on the switch."}`
      + (uses.length ? ` It shows by itself ${list(uses)}.` : "")),
    el("div", { className: "row wrap" }, Object.assign(button("Make a copy", () => addPanel("copy")), { disabled: full }),
      now.library.length > 1 && button(`Delete ${panel.name}`, () => deletePanel(id), "plain remove"))];
  if (now.library.length > 1) {
    parts.push(el("div", { className: "field" }, el("span", { className: "name" }, "Use on every panel"),
      el("div", { className: "row wrap" }, button("These colors", () => useEverywhere("colors")), button("This style", () => useEverywhere("style")))));
  }
  if (now.auto) parts.push(...autoSection());
  parts.push(el("hr"), el("div", { className: "field" }, el("span", { className: "name" }, "All your panels"),
    el("p", { className: "hint" }, "To change what's on the switch, use Swap and Add above the preview. It's saved straight away."),
    el("ul", { className: "library" }, ...now.library.map((p) => {
      const at = positionsOf(p.id);
      const pick = button("", () => choosePanel(p.id), "pick");
      fillName(pick, p);
      pick.dataset.name = `library ${p.id}`;
      pick.setAttribute("aria-pressed", String(p.id === id));
      const by = now.auto ? autoUses(p.id) : [];
      return el("li", {}, pick, el("span", {}, (at.length ? `On ${list(at)}` : "Not on the switch") + (by.length ? `, ${list(by)}` : "")));
    }))),
  el("div", { className: "field" }, el("span", { className: "name" }, "Add a panel"),
    el("div", { className: "gallery" }, add("blank", "Blank", "Nothing on it, in these colors"),
      add("copy", `Copy of ${panel.name}`, "The same buttons and keys"),
      info.started_with_example ? add("original", "The example panel", "Keys and all, as it comes with this version of the app")
        : add("original", "The panel you started with", "Keys and all"),
      add("usual", "The usual layout", "The same buttons, for you to set the keys")),
    full && el("p", { className: "hint" }, "That's as many as you can have. Delete one first.")),
  el("div", { className: "field" }, el("span", { className: "name" }, "Add a ready-made panel"),
    el("p", { className: "hint" }, "Each has the buttons and pages for one job. With several MFDs, give each one a job: "
      + "FLY on the left, SHIP in the middle, FIGHT on the right. Buttons for keys that have changed between "
      + "versions of the game come without keys: record yours."),
    el("div", { className: "gallery" }, ...(info.ready_made || []).map(([k, name, about]) => add(`ready:${k}`, name, about)))));
  if (now.deleted.length) {
    parts.push(el("hr"), el("div", { className: "field" }, el("span", { className: "name" }, "Recently deleted"),
      el("ul", { className: "library" }, ...now.deleted.map((d) => {
        const back = button("Put back", async () => {
          const reply = await command("/api/library/restore", { file: d.file });
          if (reply) toast(`${nameOf(reply.added)} is back in your library.`);
        });
        back.disabled = full;
        back.dataset.name = `restore ${d.file}`;
        back.setAttribute("aria-label", `Put ${d.name} back`);
        const when = new Date(d.when.replace(" ", "T"));
        return el("li", {}, el("strong", {}, d.name), el("span", {}, when.toLocaleString([], { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" })), back);
      }))));
  }
  parts.push(el("hr"), backupSection());
  parts.push(el("hr"), el("div", { className: "tip" }, el("strong", {}, "On the MFD"),
    el("ul", {}, el("li", {}, "The 1/2/3 switch shows that position's panel."),
      el("li", {}, "SYM moves between panels on the same position."),
      el("li", {}, "A position can also change panels by itself, for what you're doing in the game."),
      el("li", {}, "In MENU, press a panel to open it. Hold it to put it on the position you're on."))));
  return parts;
}

// ---- one button
const TYPES = [["press", "Press"], ["hold", "Tap or hold"], ["twice", "Press twice"], ["menu", "Menu"],
  ["label", "Label only (the game reads this button)"], ["open", "Open a panel"], ["stopwatch", "Stopwatch (on the MFD only)"]];
const ON_MFD_ONLY = ["open", "stopwatch"];        // these never send anything

function typeOf(b) {
  if (b.open !== undefined) return "open";
  if (b.action) return "stopwatch";
  if (b.in_game) return "label";
  if (b.choices) return "menu";
  if (b.hold) return "hold";
  return b.confirm ? "twice" : "press";
}

function setType(b, type) {
  const combo = b.choices ? b.choices[0] : b.keys || "";
  for (const k of ["in_game", "choices", "hold", "hold_alone", "confirm", "keys", "action", "open"]) delete b[k];
  if (type === "menu") b.choices = [combo, ""];
  else b.keys = type === "label" || ON_MFD_ONLY.includes(type) ? "" : combo;
  if (ON_MFD_ONLY.includes(type)) delete b.state;
  if (type === "stopwatch") b.action = "stopwatch";
  if (type === "open") b.open = "";
  if (type === "label") b.in_game = true;
  if (type === "hold") b.hold = `HOLDING ${b.name || words(b)}`.slice(0, info.limits.name).trim();
  if (type === "twice") b.confirm = true;
}

/** Change the selected button. If again is true, its settings are redrawn too. */
function edit(fn, { merge = null, again = false } = {}) {
  const key = selected;
  change((p) => { if (p.buttons[key]) fn(p.buttons[key]); }, merge && `${key} ${merge}`);
  if (again) draw();
}

function applyPreset(key, id) {
  const preset = presetOf(id);
  const before = panel.buttons[key];
  const same = before?.preset === id;
  const hadKeys = before && (before.choices || [before.keys]).some(Boolean);
  change((p) => {
    const b = { ...structuredClone(preset.button), preset: id };
    if (!b.choices) b.keys = "";
    if (same) {                          // putting a preset back the way it was keeps its keys
      if (b.choices && before.choices) b.choices = before.choices;
      else if (b.open !== undefined && before.open) b.open = before.open;
      else if (!b.in_game && !b.action && before.keys) b.keys = before.keys;
    }
    if (before?.color) b.color = before.color;
    p.buttons[key] = b;
  });
  draw();
  if (hadKeys && !same) toast(`The old keys were removed, so ${words(panel.buttons[key])} can't send them by mistake.`, ["Undo", () => command("/api/undo")]);
}

function buttonPane() {
  const [, , side] = info.places[selected];
  const head = el("div", { className: "head" }, el("h2", {}, keyTitle(selected)),
    el("span", {}, SIDES[side]));
  if (FIXED[selected]) return [head, el("p", { className: "tip" }, FIXED[selected][1])];
  const b = panel.buttons[selected];
  if (!b) return emptyPane(head);

  const preset = b.preset ? presetOf(b.preset) : null;
  const type = typeOf(b);
  const locked = b.preset === "eject";
  const label = el("textarea", {
    rows: 2, value: b.label, className: "caps", spellcheck: false, data: { name: "label" },
    on: {
      input: (e) => {
        const was = isArrow(panel.buttons[selected]);
        const text = e.target.value.toUpperCase();
        edit((x) => {
          x.label = text;
          if (!isArrow({ label: text.trim() })) delete x.symbol;
        }, { merge: "label" });
        if (was !== isArrow({ label: text.trim() })) draw();
      },
      change: (e) => { e.target.value = panel.buttons[selected]?.label ?? ""; },
    },
  });
  const name = el("input", {
    type: "text", value: b.name || "", className: "caps", spellcheck: false, maxLength: info.limits.name, data: { name: "name" },
    on: { input: (e) => edit((x) => { x.name = e.target.value; }, { merge: "name" }) },
  });

  const parts = [head, problemLine(),
    el("div", { className: "tip caution", hidden: true, data: { name: "button-notes" } }),
    doesBox(b),
    field("Words on the MFD", label, "Up to 3 lines of 12. Use just + or - for an arrow."),
    type !== "open" && field("Message when it's pressed", name),
    field("Preset", select([["", "None (custom button)"], ...info.presets.map((p) => [p.id, p.title, p.group])], b.preset || "", (id) => {
      if (id) applyPreset(selected, id);
      else edit((x) => { delete x.preset; }, { again: true });
    }, "preset")),
    preset?.tip && el("p", { className: "tip" }, preset.tip),
    field("Type", Object.assign(select(TYPES, type, (t) => edit((x) => setType(x, t), { again: true }), "type"), { disabled: locked }))];

  if (type === "open") parts.push(openField(b));
  if (type === "hold") {
    parts.push(field("Message while it's held", el("input", {
      type: "text", value: b.hold, className: "caps", spellcheck: false, maxLength: info.limits.name, data: { name: "hold" },
      on: { input: (e) => { if (e.target.value.trim()) edit((x) => { x.hold = e.target.value; }, { merge: "hold" }); },
        change: (e) => { e.target.value = panel.buttons[selected]?.hold ?? ""; } },
    })));
    parts.push(checkbox("hold_alone", "Holding it is a different command in the game, so don't tap first", Boolean(b.hold_alone),
      (on) => edit((x) => { if (on) x.hold_alone = true; else delete x.hold_alone; }, { again: true })));
    parts.push(el("p", { className: "hint" }, b.hold_alone
      ? "Nothing is sent until you let go (a tap) or have kept it down for half a second (the keys are held). For keys like landing gear, where holding is auto land."
      : "A tap is sent as you press, and keeping it down then holds the keys too. For keys like power, where a tap is one pip and holding is all of them."));
  }
  if (type === "twice") {
    parts.push(field("When it needs a second press", Object.assign(select(
      [["always", "Every time"], ["off", "Only to turn something off"]], b.confirm === "off" ? "off" : "always",
      (v) => edit((x) => { x.confirm = v === "off" ? "off" : true; }, { again: true }), "confirm"), { disabled: locked }),
    b.confirm === "off" && !b.state ? "Without a status light, the MFD can't tell when it's on, so it always asks." : null));
  }
  if (type === "menu") {
    parts.push(el("fieldset", { className: "field" }, el("legend", {}, "Choices, in order"),
      ...b.choices.map((combo, i) => el("div", { className: "field" },
        el("div", { className: "row" }, el("span", {}, `${i + 1}`),
          el("div", { className: "grow" }, keysField(`choice ${i}`, combo, `Keys for choice ${i + 1}`,
            (v) => edit((x) => { x.choices[i] = v; }, { again: true }))),
          b.choices.length > 2 && el("button", {
            type: "button", className: "plain remove", ariaLabel: `Remove choice ${i + 1}`,
            on: { click: () => edit((x) => { x.choices.splice(i, 1); }, { again: true }) },
          }, "Remove")))),
      b.choices.length < info.limits.choices
        && el("div", {}, button("Add a choice", () => edit((x) => { x.choices.push(""); }, { again: true })))));
  } else if (type !== "label" && !ON_MFD_ONLY.includes(type)) {
    parts.push(el("div", { className: "field" }, el("span", { className: "name" }, "Keys"),
      keysField("keys", b.keys, "Keys", (v) => edit((x) => { x.keys = v; }, { again: true }))));
  }

  if (!ON_MFD_ONLY.includes(type)) parts.push(field("Status light", select([["", "None"], ...Object.entries(info.states).map(([k, s]) => [k, s.title])], b.state || "",
    (v) => edit((x) => { if (v) x.state = v; else delete x.state; }, { again: true }), "state")));
  if (isArrow(b)) {
    parts.push(field("Arrow style", select([["", `Same as the panel (${info.styles.plus_minus[panel.style.plus_minus]})`],
      ...Object.entries(info.styles.plus_minus)], b.symbol || "",
    (v) => edit((x) => { if (v) x.symbol = v; else delete x.symbol; }), "symbol")));
  }
  const color = el("input", {
    type: "color", value: hex(b.color || panel.colors.fg), ariaLabel: "This button's color", data: { name: "color" },
    on: {
      input: (e) => {
        edit((x) => { x.color = rgb(e.target.value); }, { merge: "color" });
        $("pane").querySelector('[data-name="own-color"]').hidden = false;
      },
    },
  });
  parts.push(el("div", { className: "field" }, el("span", { className: "name" }, "Color"),
    el("div", { className: "row" }, color, el("span", { className: "grow hint" }, "Cautions and prompts keep their own colors."),
      el("button", {
        type: "button", className: "plain", hidden: !b.color, data: { name: "own-color" },
        on: { click: () => edit((x) => { delete x.color; }, { again: true }) },
      }, "Use main color"))));
  if (!ON_MFD_ONLY.includes(type)) parts.push(el("label", { className: "check" }, el("input", {
    type: "checkbox", checked: Boolean(b.on_foot), data: { name: "on_foot" },
    on: { change: (e) => edit((x) => { if (e.target.checked) x.on_foot = true; else delete x.on_foot; }, { again: true }) },
  }), "Stays bright on foot"));
  parts.push(el("hr"), el("div", {}, button("Remove this button", () => {
    const key = selected;
    const gone = titleOf(key);
    change((p) => { delete p.buttons[key]; });
    draw();
    toast(`${gone} was removed.`, ["Undo", () => command("/api/undo")]);
  }, "plain remove")));
  return parts;
}

/** A panel's name as a button's words, on two lines if it's long. */
const asWords = (name) => (name.length > 8 ? name.replace(" ", "\n") : name);

function openField(b) {
  const target = panelOf(b.open);
  return field("Panel to open", select([["", "Choose a panel"], ...(b.open && !target ? [[b.open, "A deleted panel"]] : []),
    ...now.library.map((p) => [p.id, p.id === id ? `${p.name} (this one)` : p.name])], b.open, (next) => edit((x) => {
    // name the button after its panel, unless it has words of its own
    const usual = ["", "NEW", presetOf("open_panel").button.label, target && asWords(target.name)];
    if (next && usual.includes(x.label)) x.label = asWords(panelOf(next).name);
    x.open = next;
  }, { again: true }), "open"));
}

function doesBox(b) {
  const list = [];
  const type = typeOf(b);
  const combos = b.choices || [b.keys];
  if (type === "stopwatch") {
    list.push("Press to start or stop the stopwatch. Keep it down for a second to reset it.",
      "Lit while the stopwatch runs", "Nothing is sent, so it works on foot and while the game isn't active");
    if (panel.view) list.push("Its time shows on the button");
    else if (!Object.values(panel.widgets).flat().some((w) => w.type === "stopwatch")) list.push("To see its time, add the Stopwatch widget");
  }
  if (type === "open") {
    const target = panelOf(b.open);
    list.push(target ? `Opens ${target.name}. To go back, move the 1/2/3 switch or use SYM.`
      : b.open ? "Its panel has been deleted, so choose another one" : "Choose which panel it opens",
    "Lit while that panel is showing", "Nothing is sent, so it works on foot and while the game isn't active");
  }
  const shown = (c) => prettyCombo(c).join(" + ");
  if (ON_MFD_ONLY.includes(type)) ;      // explained above
  else if (type === "label") list.push("The MFD sends nothing. Star Citizen reads this button itself, whichever panel is showing.");
  else if (!combos.every(Boolean)) list.push(type === "menu" ? "Sends nothing until every choice has keys" : "Sends nothing until it has a key");
  else if (type === "press") list.push(`One press sends ${shown(b.keys)}`);
  else if (type === "hold" && b.hold_alone) list.push(`A tap sends ${shown(b.keys)}, when you let go`, "Kept down, it holds those keys instead, with no tap first");
  else if (type === "hold") list.push(`A tap sends ${shown(b.keys)}. Keeping it pressed holds those keys down.`);
  else if (type === "menu") {
    list.push(`Opens a menu. Each press moves to the next of ${combos.length} choices.`,
      "Only the one you stop on is sent");
  } else if (b.confirm === "off") list.push(`Turning it off takes two presses, with a white prompt. Turning it on takes one. Sends ${shown(b.keys)}.`);
  else list.push(`Two presses send ${shown(b.keys)}. After the first, a big warning waits for the second.`);
  if (b.state) list.push(...info.states[b.state].does);
  if (!b.on_foot && !ON_MFD_ONLY.includes(type)) list.push("Dimmed on foot, but still works");
  return el("div", { className: "does" },
    el("div", { className: "row" }, el("strong", {}, "What it does"), el("button", {
      type: "button", data: { name: "demo" },
      on: { click: () => post("/api/show", status.demo === selected ? { situation: "flying" } : { button: selected }).catch(report) },
    }, status.demo === selected ? "Stop" : "Show it")),
    el("ul", {}, ...list.map((text) => el("li", {}, text))));
}

function emptyPane(head) {
  const key = selected;
  const groups = new Map();
  for (const p of info.presets) groups.set(p.group, [...(groups.get(p.group) || []), p]);
  const used = new Set(Object.values(panel.buttons).map((b) => b.preset));
  return [head, problemLine(), el("p", {}, "This button is empty. Add a preset, or make your own."),
    el("div", {}, button("Make a custom button", () => {
      change((p) => { p.buttons[key] = { label: "NEW", keys: "" }; });
      draw();
      $("pane").querySelector('[data-name="label"]')?.select();
    }, "main")),
    el("div", { className: "presets" }, ...[...groups].map(([name, list]) => el("section", {}, el("h3", {}, name),
      el("div", {}, ...list.map((p) => {
        const node = button(p.title, () => applyPreset(key, p.id));
        if (used.has(p.id)) node.title = "Already on this panel, but you can add another";
        return node;
      })))))];
}

// ---- keys
const CODES = {
  ControlLeft: "lctrl", ControlRight: "rctrl", ShiftLeft: "lshift", ShiftRight: "rshift", AltLeft: "lalt", AltRight: "ralt",
  BracketLeft: "lbracket", BracketRight: "rbracket", Semicolon: "semicolon", Quote: "apostrophe", Comma: "comma",
  Period: "period", Slash: "slash", Backslash: "backslash", Minus: "minus", Equal: "equals", Backquote: "grave",
  Escape: "esc", Tab: "tab", Enter: "enter", Space: "space", Backspace: "backspace", CapsLock: "capslock",
  Insert: "insert", Delete: "delete", Home: "home", End: "end", PageUp: "pageup", PageDown: "pagedown",
  ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right", NumpadAdd: "np_plus",
  NumpadSubtract: "np_minus", NumpadMultiply: "np_multiply", NumpadDivide: "np_divide", NumpadDecimal: "np_period",
  NumpadEnter: "np_enter",
};

function keyFor(code) {
  if (CODES[code]) return CODES[code];
  const found = /^(?:Key([A-Z])|Digit(\d)|Numpad(\d)|(F(?:[1-9]|1[0-2])))$/.exec(code);
  if (!found) return null;
  return found[1]?.toLowerCase() ?? found[2] ?? (found[3] !== undefined ? `np${found[3]}` : found[4].toLowerCase());
}

/** Record a key combo until a key is let go. done(combo), or done(null) if it was cancelled. */
function record(done) {
  stopRecording?.();
  const pressed = [];
  const stillDown = new Set();
  let finished = false;
  let ctrlAt = -1;
  let unknown = false;
  const stopListening = () => {
    window.removeEventListener("keydown", down, true);
    window.removeEventListener("keyup", up, true);
    window.removeEventListener("blur", cancel);
  };
  const finish = (combo) => {
    if (finished) return;
    finished = true;
    stopRecording = null;
    if (!stillDown.size) stopListening();
    else setTimeout(stopListening, 1500);
    done(combo, unknown);
  };
  const cancel = () => {
    stillDown.clear();
    finish(null);
    stopListening();
  };
  const down = (e) => {
    e.preventDefault();
    e.stopImmediatePropagation();
    if (e.repeat || finished) return;
    stillDown.add(e.code);
    const key = keyFor(e.code);
    if (!key) {
      unknown = true;
      return;
    }
    // On some keyboards, Windows adds a Left Ctrl to Right Alt (AltGr). You didn't press it.
    if (key === "lctrl") ctrlAt = e.timeStamp;
    if (key === "ralt" && e.key === "AltGraph" && Math.abs(e.timeStamp - ctrlAt) < 10 && pressed.at(-1) === "lctrl") pressed.pop();
    if (!pressed.includes(key)) pressed.push(key);
  };
  const up = (e) => {
    e.preventDefault();
    e.stopImmediatePropagation();
    stillDown.delete(e.code);
    if (finished) {
      if (!stillDown.size) stopListening();
      return;
    }
    if (!pressed.length) {
      if (unknown) finish(null);
      return;                                 // letting go of the key that started recording
    }
    const mods = info.modifiers.map(([k]) => k);
    finish([...pressed.filter((k) => mods.includes(k)), ...pressed.filter((k) => !mods.includes(k))].join("+"));
  };
  window.addEventListener("keydown", down, true);
  window.addEventListener("keyup", up, true);
  window.addEventListener("blur", cancel);
  stopRecording = cancel;
}

/** A key combo, with Record and a list to choose from. owner: the button it belongs to. */
function keysField(name, combo, label, set, owner = selected) {
  const id = `${owner} ${name}`;
  const box = el("div", { className: "combo", role: "group", ariaLabel: label });
  const showCombo = () => {
    box.classList.remove("recording");
    if (!combo) {
      box.replaceChildren(el("span", { className: "none" }, "No key yet"));
      return;
    }
    box.replaceChildren(...prettyCombo(combo).map((k) => el("kbd", {}, k)));
  };
  showCombo();
  const start = button("Record", () => {
    if (box.classList.contains("recording")) {
      stopRecording?.();
      return;
    }
    record((recorded, unknown) => {
      start.textContent = "Record";
      showCombo();
      start.focus({ preventScroll: true });
      if (recorded) set(recorded);
      else if (unknown) toast("That key can't be used. Try another, or choose one from the list.");
    });
    box.classList.add("recording");
    box.replaceChildren(el("span", {}, "Press the keys, then let go"));
    start.textContent = "Cancel";
    start.blur();
  });
  start.dataset.name = `${name} record`;
  const open = button("List", () => {
    chooserOpen = { [id]: !chooserOpen[id] };
    draw();
  });
  open.dataset.name = `${name} list`;
  open.setAttribute("aria-expanded", String(Boolean(chooserOpen[id])));
  return el("div", { className: "field" }, el("div", { className: "row" }, box, start, open),
    chooserOpen[id] && chooser(name, combo, set));
}

function chooser(name, combo, set) {
  const parts = combo ? combo.split("+") : [];
  const mods = info.modifiers.map(([k]) => k);
  const use = (next) => set([...mods.filter((m) => next.includes(m)), ...next.filter((k) => !mods.includes(k))].join("+"));
  const main = parts.filter((k) => !mods.includes(k));
  return el("div", { className: "chooser" },
    el("div", { className: "mods" }, ...info.modifiers.map(([k, title]) => el("label", { className: "check" }, el("input", {
      type: "checkbox", checked: parts.includes(k), data: { name: `${name} ${k}` },
      on: { change: (e) => use(e.target.checked ? [...parts, k] : parts.filter((x) => x !== k)) },
    }), title))),
    field("Key", select([["", "None"], ...info.keys], main[0] || "",
      (k) => use([...parts.filter((x) => mods.includes(x)), ...(k ? [k] : [])]), `${name} main`),
    "Use this for combos the browser keeps for itself, such as Ctrl+W or Alt+F4."));
}

// ---- the MFD's other controls: DAY/NGT, SYM, CONT and GAIN. Each has a usual job, and can be given another.
// They're the same on every panel, and saved straight away (controls.json).
const ROCKERS = [["DAY and NGT", ["mode_day", "mode_ngt"]], ["SYM", ["sym_up", "sym_down"]], ["CONT", ["cont_up", "cont_down"]],
  ["GAIN", ["gain_up", "gain_down"]]];
// Where they are on the real MFD: DAY/NGT and SYM on the slanted top corners, GAIN and CONT in the bottom corners.
// x, y: the middle of each, as a percentage of the MFD's width, from the top-left corner of its square (the raised top is
// above 0). turn: how far it's turned, in degrees. halves: the control each end is, and the mark on it.
const BEZEL = [
  { x: 15.1, y: 2.7, turn: -38, halves: [["mode_ngt", "\u2039"], ["mode_day", "\u203a"]], labels: [["DAY", 24.4, -2.6], ["NGT", 8.6, 9]] },
  { x: 84.9, y: 2.7, turn: 38, halves: [["sym_up", "\u2039"], ["sym_down", "\u203a"]], labels: [["SYM", 75.4, -2.6]] },
  { x: 5.25, y: 92, halves: [["gain_up", "\u2303"], ["gain_down", "\u2304"]], labels: [["GAIN", 13.8, 93.2]] },
  { x: 94.75, y: 92, halves: [["cont_up", "\u2303"], ["cont_down", "\u2304"]], labels: [["CONT", 86.2, 93.2]] },
];

function buildBezel() {
  const mfd = $("mfd");
  const place = (node, x, y) => Object.assign(node.style, { left: `${x}%`, top: `${y}%` });
  const knob = el("div", { className: "knob", title: "The knob: turn it for brightness, push it to turn the MFD on and off. It can't be changed." });
  mfd.append(knob);
  for (const { x, y, turn, halves, labels } of BEZEL) {
    const rocker = el("div", { className: `rocker-key${turn === undefined ? "" : " wide"}`, role: "group" },
      ...halves.map(([control, mark]) => el("button", {
        type: "button", className: "half", data: { control, name: `bezel ${control}` },
        on: { click: () => (mode === "try" ? toast(`${controlDoes(control)}.`) : openControls(control)) },
      }, mark)));
    place(rocker, x, y);
    if (turn !== undefined) rocker.style.setProperty("--turn", `${turn}deg`);
    mfd.append(rocker, ...labels.map(([text, lx, ly]) => {
      const label = el("span", { className: "bezel-label" }, text);
      place(label, lx, ly);
      return label;
    }));
  }
}

function controlDoes(control) {
  const job = now.controls[control];
  const { title, usual } = info.control_info.controls[control];
  if (!job) return `${title}: its usual job, ${usual}`;
  if (job.does === "keys") return `${title}: ${job.keys ? `sends ${prettyCombo(job.keys).join(" + ")}` : "needs keys"}`;
  if (job.does === "open") return `${title}: ${panelOf(job.panel) ? `opens ${panelOf(job.panel).name}` : "needs a panel to open"}`;
  return `${title}: ${info.control_info.jobs[job.does].toLowerCase()}`;
}

let shownControls = "";
function showControls() {
  const looks_ = JSON.stringify([now.controls, now.library.map((p) => p.name), mode]);
  if (looks_ === shownControls) return;
  shownControls = looks_;
  for (const node of $("mfd").querySelectorAll(".half")) {
    const { control } = node.dataset;
    const does = controlDoes(control);
    node.classList.toggle("own", Boolean(now.controls[control]));
    node.title = mode === "try" ? does : `${does}. Click to change.`;
    node.setAttribute("aria-label", does);
  }
}

/** Open the other controls' settings, at this control. */
function openControls(control) {
  stopRecording?.();
  tab = "controls";
  draw();
  $("pane").querySelector(`[data-name="control ${control}"]`)?.closest(".rocker")?.scrollIntoView({ block: "start" });
}

const setControl = (control, job) => command("/api/controls", { control, job, was: now.controls[control] ?? null });

function controlField(control) {
  const { title, usual } = info.control_info.controls[control];
  const job = now.controls[control];
  const rows = [field(title, select([["", `Its usual job: ${usual}`], ...Object.entries(info.control_info.jobs)],
    job?.does ?? "", (does) => setControl(control, does ? { does } : null), `control ${control}`))];
  if (job?.does === "keys") {
    rows.push(keysField(`control ${control} keys`, job.keys, `Keys for ${title}`, (v) => setControl(control, { ...job, keys: v }), control));
    rows.push(field("Message when it's used", el("input", {
      type: "text", value: job.name || "", className: "caps", spellcheck: false, maxLength: info.limits.name,
      placeholder: title.toUpperCase(), data: { name: `control ${control} name` },
      on: { change: (e) => setControl(control, { ...job, name: e.target.value }) },
    })));
  }
  if (job?.does === "open") {
    rows.push(field("Panel to open", select([["", "Choose a panel"], ...(job.panel && !panelOf(job.panel) ? [[job.panel, "A deleted panel"]] : []),
      ...now.library.map((p) => [p.id, p.name])], job.panel, (next) => setControl(control, { ...job, panel: next }), `control ${control} panel`)));
  }
  return el("div", { className: "control" }, ...rows);
}

function controlsPane() {
  return [el("div", { className: "head" }, el("h2", {}, "Other controls"), el("span", {}, "Saved straight away")),
    el("p", { className: "hint" }, "DAY/NGT, SYM, CONT and GAIN each have a usual job. Give any of them another one, such as sending keys. "
      + "They're the same on every panel. Click one on the MFD's picture to come here."),
    ...ROCKERS.map(([title, pair]) => el("section", { className: "field rocker", data: { name: `rocker ${pair[0]}` } },
      el("span", { className: "name" }, title), ...pair.map(controlField))),
    el("p", { className: "tip" }, "A job of your own applies while one of your panels is showing. On MENU and the other pages, and during "
      + "Show on MFD, each control does its usual job. Keys are only ever sent to Star Citizen, like a button's. "
      + "The knob and the 1/2/3 switch can't be changed: they always turn the MFD on and off, and choose the panel.")];
}

// ---- every button's keys in one list, to check against your own keybinds
const SENDS_NOTHING = {
  label: "Star Citizen reads this button itself, so the MFD sends nothing.",
  stopwatch: "Starts and stops the stopwatch. Nothing is sent.",
};

function keysPane() {
  const entries = Object.entries(panel.buttons);
  const sends = entries.filter(([, b]) => !(typeOf(b) in SENDS_NOTHING) && typeOf(b) !== "open");
  const missing = sends.filter(([, b]) => !(b.choices || [b.keys]).every(Boolean)).length;
  const parts = [el("div", { className: "head" }, el("h2", {}, "Keys"), el("span", {}, `${sends.length} button${sends.length === 1 ? "" : "s"} send keys`)),
    problemLine(),
    el("p", { className: "hint" }, "What every button on this panel sends. Check each one against your keybinds in Star Citizen: "
      + "presets never come with keys, and the example panel's keys are one player's."),
    missing ? el("p", { className: "state wait" }, `${missing} button${missing === 1 ? " still needs" : "s still need"} a key.`) : null];
  if (!entries.length) parts.push(el("p", {}, "This panel has no buttons yet. Click a button around the screen to add one."));
  const list = el("ol", { className: "keys-list" });
  for (const [key, b] of entries) {
    const type = typeOf(b);
    const name = titleOf(key);
    const set = (fn) => { change((p) => { if (p.buttons[key]) fn(p.buttons[key]); }); draw(); };
    let what;
    if (type in SENDS_NOTHING) what = el("p", { className: "hint" }, SENDS_NOTHING[type]);
    else if (type === "open") what = el("p", { className: "hint" }, `Opens ${panelOf(b.open)?.name ?? "a panel"}. Nothing is sent.`);
    else if (type === "menu") {
      what = el("div", { className: "field" }, ...b.choices.map((combo, i) => el("div", { className: "row" }, el("span", {}, `${i + 1}`),
        el("div", { className: "grow" }, keysField(`${key} choice ${i}`, combo, `Keys for choice ${i + 1} of ${name}`,
          (v) => set((x) => { x.choices[i] = v; }), key)))));
    } else what = keysField(`${key} keys`, b.keys, `Keys for ${name}`, (v) => set((x) => { x.keys = v; }), key);
    list.append(el("li", {},
      el("div", { className: "row" },
        el("button", { type: "button", className: "place", title: `Open ${keyTitle(key)}'s settings`, data: { name: `keys open ${key}` },
          on: { click: () => choose(key) } }, shortName(key)),
        el("strong", { className: "grow" }, name),
        el("span", { className: "hint" }, TYPES.find(([t]) => t === type)[1].split(" (")[0])),
      what,
      ...now.notes.filter((n) => n.where === `button ${key}`).map((n) => el("p", { className: "caution-line" }, n.text))));
  }
  if (entries.length) parts.push(list);
  const checked = info.settings.keys_checked;
  parts.push(el("hr"), el("section", { className: "field" },
    el("span", { className: "name" }, "Do they match your keybinds?"),
    checked ? el("p", { className: "state good" }, "You've said these match your keybinds.")
      : el("p", { className: "hint" }, "When every key here is the one you use in Star Citizen, say so, and setup won't ask again."),
    el("div", {}, button(checked ? "I need to check them again" : "They all match my keybinds", () => setKeysChecked(!checked), checked ? "plain" : "main"))));
  return parts;
}

async function setKeysChecked(on) {
  info.settings.keys_checked = on;
  draw();
  showSetup();
  await post("/api/settings", { keys_checked: on }).catch(report);
}

// ---- style
let pictures = {};         // what they depend on -> the pictures
const newest = {};         // style -> its newest pictures, shown until the right ones arrive
function looks(kind, title, hint, off = false) {
  const key = JSON.stringify([kind, { ...panel.style, [kind]: "" }, panel.colors]);
  const grid = el("div", { className: `looks ${kind}${off ? " off" : ""}`, role: "radiogroup", ariaLabel: title });
  for (const [id, name] of Object.entries(info.styles[kind])) {
    const picture = (pictures[key] || newest[kind])?.[id];
    grid.append(el("label", { className: "look" }, el("input", {
      type: "radio", name: kind, value: id, checked: panel.style[kind] === id, disabled: off, data: { name: `${kind} ${id}` },
      on: { change: () => { change((p) => { p.style[kind] = id; }); draw(); } },
    }), picture ? el("img", { src: `data:image/png;base64,${picture}`, alt: "" }) : el("div", { className: "wait" }), el("span", {}, name)));
  }
  if (!pictures[key]) loadPictures(kind, key);
  return el("section", { className: "field" }, el("span", { className: "name" }, title),
    hint && el("p", { className: "hint" }, hint), grid);
}

const loadingPictures = new Set();
async function loadPictures(kind, key) {
  if (loadingPictures.has(key)) return;
  loadingPictures.add(key);
  try {
    if (sending) await sending;
    const reply = await get(`/api/pictures?kind=${kind}`);
    if (Object.keys(pictures).length > 40) pictures = {};
    pictures[key] = newest[kind] = reply;
    if (mode === "edit" && tab === (kind === "widgets" ? "widgets" : "style")) draw();
  } catch (e) {
    report(e);
  } finally {
    loadingPictures.delete(key);
  }
}

function stylePane() {
  const own = Object.values(panel.buttons).filter((b) => b.symbol).length;
  return [el("div", { className: "head" }, el("h2", {}, "Style"), el("span", {}, "For the whole panel")), problemLine(),
    panel.view && el("p", { className: "hint" }, "FLY, SHIP and FIGHT have their own icons and tiles, so these only change panels made of widgets."),
    looks("plus_minus", "+ and - buttons", own ? `${own} button${own === 1 ? " has its" : "s have their"} own style.` : null),
    looks("marks", "Button marks"),
    looks("black_marks", "Black-button marks", panel.style.marks === "upright" ? "Close-ups: green above, black below." : "Only for upright marks.",
      panel.style.marks !== "upright"),
    looks("groups", "Groups", "A slider needs + or - at both ends. Other groups get a line at the edge.")];
}

// ---- colors
let usedSet = null;        // the set these colors came from, even if you've changed them since
let setForm = null;        // "new" or "rename" while you're typing a name
const sameColors = (a, b) => Object.keys(info.colors).every((k) => String(a[k]) === String(b[k]));

/** Every set you can choose: {name, colors, own}. Your starting colors are listed only if no other set matches them. */
function allSets() {
  const sets = [...Object.entries(info.themes).map(([name, colors]) => ({ name, colors, own: false })),
    ...now.sets.map((s) => ({ ...s, own: true }))];
  if (!sets.some((s) => sameColors(s.colors, info.original_colors))) sets.push({ name: "Starting colors", colors: info.original_colors, own: false });
  return sets;
}

/** The set that's in use, and whether its colors have been changed since. */
function currentSet() {
  const sets = allSets();
  const used = sets.find((s) => s.name === usedSet);
  if (used && sameColors(used.colors, panel.colors)) return [used, false];
  const exact = sets.find((s) => sameColors(s.colors, panel.colors));
  if (exact) {
    usedSet = exact.name;
    return [exact, false];
  }
  return [used || null, true];
}

/** Save, rename or delete a set. These happen straight away, and Undo doesn't affect them. */
async function changeSets(path, data) {
  busy += 1;
  try {
    const reply = await post(path, data);
    now.sets = reply.sets;           // follow() gets anything else that's changed
    return true;
  } catch (e) {
    report(e);
    return false;
  } finally {
    busy -= 1;
    follow();
  }
}

async function nameSet(text) {
  const name = text.trim().replace(/\s+/g, " ");
  const [current] = currentSet();
  const done = setForm === "rename"
    ? await changeSets("/api/sets/rename", { name: current.name, to: name })
    : await changeSets("/api/sets/save", { name, colors: panel.colors });
  if (!done) return;                  // leave the name there so you can fix it
  toast(setForm === "rename" ? `Renamed to ${name}.` : `${name} was saved. You can use it on any panel.`);
  usedSet = name;
  setForm = null;
  draw();
}

function colorSets() {
  const [current, changed] = currentSet();
  const grid = el("div", { className: "sets", role: "group", ariaLabel: "Color sets" });
  for (const set of allSets()) {
    const swatch = el("span", { className: "swatch" });
    for (const id of ["fg", "info", "dim", "accent", "warn", "missile", "alert", "prompt"]) {
      const dot = el("i");
      dot.style.background = hex(set.colors[id]);
      swatch.append(dot);
    }
    const node = el("button", {
      type: "button", data: { name: `set ${set.name}` },
      on: {
        click: () => {
          usedSet = set.name;
          setForm = null;
          change((p) => { p.colors = structuredClone(set.colors); });
          draw();
        },
      },
    }, swatch, el("span", { className: "set-name" }, set.name));
    node.setAttribute("aria-pressed", String(!changed && current?.name === set.name));
    grid.append(node);
  }
  const parts = [grid];
  if (setForm) {
    const input = el("input", {
      type: "text", value: setForm === "rename" ? current.name : "", maxLength: info.limits.set_name, spellcheck: false,
      placeholder: "Night red", data: { name: "set name" },
      on: {
        keydown: (e) => {
          if (e.key === "Enter") nameSet(input.value);
          if (e.key === "Escape") { setForm = null; draw(); }
        },
      },
    });
    parts.push(field(setForm === "rename" ? `New name for ${current.name}` : "Name for these colors", input),
      el("div", { className: "row" }, button("Save set", () => nameSet(input.value), "main"),
        button("Cancel", () => { setForm = null; draw(); })));
    return el("section", { className: "field" }, ...parts);
  }
  const openForm = (kind) => () => {
    setForm = kind;
    draw();
    $("pane").querySelector('[data-name="set name"]')?.select();
  };
  if (changed) {
    parts.push(el("p", { className: "hint" }, current ? `Changed from ${current.name}.` : "These colors aren't in a set yet."));
  }
  parts.push(el("div", { className: "row wrap" },
    button("Save as a new set", openForm("new"), changed && !current?.own ? "main" : ""),
    changed && current?.own && button(`Update ${current.name}`, async () => {
      const old = structuredClone(current.colors);
      const { name } = current;
      if (!await changeSets("/api/sets/save", { name, colors: panel.colors, replace: true })) return;
      draw();
      toast(`${name} was updated.`, ["Undo", async () => {
        await changeSets("/api/sets/save", { name, colors: old, replace: true });
        draw();
      }]);
    }, "main"),
    current?.own && button("Rename", openForm("rename")),
    current?.own && button("Delete", async () => {
      const { name, colors } = current;
      if (!await changeSets("/api/sets/delete", { name })) return;
      usedSet = null;
      draw();
      toast(`${name} was deleted. Panels that use its colors keep them.`, ["Undo", async () => {
        if (await changeSets("/api/sets/save", { name, colors })) usedSet = name;
        draw();
      }]);
    }, "plain remove")));
  return el("section", { className: "field" }, ...parts);
}

/** Softer and Dim as darker versions of a main color, about as much darker as in the built-in sets. */
const shades = (main) => ({ info: main.map((v) => Math.round(v * 0.86)), dim: main.map((v) => Math.round(v * 0.57)) });

function colorsPane() {
  const slider = (name, title, value, max, shown) => {
    const out = el("span", { className: "hint" }, shown(value));
    const input = el("input", {
      type: "range", min: 0, max, step: 0.05, value, data: { name },
      on: {
        input: (e) => {
          out.textContent = shown(Number(e.target.value));
          post("/api/view", { [name]: Number(e.target.value) }).catch(report);
        },
      },
    });
    input.refresh = (v) => {
      if (v === undefined || Number(input.value) === Math.round(v * 20) / 20) return;
      input.value = v;
      out.textContent = shown(v);
    };
    const box = field(title, input);
    box.querySelector("label").append(" ", out);
    return box;
  };
  const percent = (v) => `${Math.round(v * 100)}%`;
  return [el("div", { className: "head" }, el("h2", {}, "Colors"), el("span", {}, "For the whole panel")), problemLine(),
    colorSets(), el("hr"),
    ...Object.entries(info.colors).map(([id, { title, use: where }]) => {
      const reset = el("button", {
        type: "button", className: "plain", ariaLabel: `Reset ${title}`,
        hidden: String(panel.colors[id]) === String(info.original_colors[id]),
        on: { click: () => { change((p) => { p.colors[id] = [...info.original_colors[id]]; }); draw(); } },
      }, "Reset");
      return el("div", { className: "color" }, el("input", {
        type: "color", value: hex(panel.colors[id]), ariaLabel: title, data: { name: `color ${id}` },
        on: {
          input: (e) => {
            change((p) => { p.colors[id] = rgb(e.target.value); }, `color ${id}`);
            reset.hidden = false;
          },
          change: () => draw(),            // once you've finished choosing, update the sets above
        },
      }), el("div", {}, el("strong", {}, title), el("span", {}, where)), reset);
    }),
    el("div", {}, el("button", {
      type: "button", data: { name: "shades" }, title: "Makes Softer and Dim darker versions of Main",
      on: { click: () => { change((p) => { Object.assign(p.colors, shades(p.colors.fg)); }); draw(); } },
    }, "Match Softer and Dim to Main")),
    el("hr"),
    el("div", { className: "field" }, el("span", { className: "name" }, "Preview only"),
      el("p", { className: "hint" }, "Check your colors at other settings. These aren't saved: on the MFD, CONT sets the glow and the knob sets the brightness.")),
    slider("glow", "Glow", status.glow ?? info.view.glow, 1.6, (v) => percent(v / 1.6)),
    slider("brightness", "Brightness", status.brightness ?? info.view.brightness, 1, percent)];
}

// ---- widgets
let chosenWidget = null;       // [area, index]
const kindOf = (item) => info.widgets.kinds[item.type];
const widgetAt = (at) => (at ? panel.widgets[at[0]][at[1]] : undefined);
const samePlace = (a, b) => Boolean(a && b) && a[0] === b[0] && a[1] === b[1];

/** Move, add or remove a widget. If it's refused, such as when it doesn't fit, everything stays as it was. */
async function arrange(edit_, merge = null, explain = (text) => toast(text)) {
  change((p) => edit_(p.widgets), merge);
  await sending;
  if (!problem) return true;
  const { error } = problem;
  await loadChanges().catch(report);
  explain(`${error}.`);
  return false;
}

/** Move a widget. to is its place once it's out of its old one. */
async function moveWidget(from, to, merge = null, explain = undefined) {
  const on = id;
  const done = await arrange((w) => {
    const [item] = w[from[0]].splice(from[1], 1);
    w[to[0]].splice(to[1], 0, item);
  }, merge, explain);
  if (id !== on) return false;          // the MFD's switch has changed panels since
  if (done) chosenWidget = to;
  draw();
  return done;
}

/** One step up or down, into the next area if it's already at the end of this one. null if it can't move. */
function stepFrom([area, i], step) {
  const list = panel.widgets[area];
  if (list[i + step]) return [area, i + step];
  const areas = Object.keys(info.widgets.areas);
  for (let a = areas.indexOf(area) + step; areas[a]; a += step) {
    if (kindOf(list[i]).areas.includes(areas[a])) return [areas[a], step > 0 ? 0 : panel.widgets[areas[a]].length];
  }
  return null;
}

function showBoxes() {
  const on = mode === "edit" && tab === "widgets";
  const box = $("boxes");
  box.hidden = !on;
  if (on && now.layout) {
    box.replaceChildren(...now.layout.places.map(({ area, index, box: [x, y, w, h] }) => {
      const node = el("i", { className: samePlace(chosenWidget, [area, index]) ? "chosen" : "" });
      node.style.left = `${x * 100}%`;
      node.style.top = `${y * 100}%`;
      node.style.width = `${w * 100}%`;
      node.style.height = `${h * 100}%`;
      return node;
    }));
  }
  const { joystick } = info.settings;
  $("shade").hidden = joystick === null || mode !== "edit";
  if (joystick !== null) $("shade").style.top = `${joystick * 100}%`;
}

// Dragging on the preview. Each move is sent as you drag, so the preview (and the MFD) shows where everything will go.
let drag = null;
let dragCount = 0;
let stopDrag = null;
function startDrag(e) {
  if (mode !== "edit" || tab !== "widgets" || e.button !== 0 || drag) return;
  const glass = $("glass").getBoundingClientRect();
  const at = (event) => [(event.clientX - glass.left) / glass.width, (event.clientY - glass.top) / glass.height];
  const [px, py] = at(e);
  const hit = now.layout.places.find(({ box: [x, y, w, h] }) => px >= x && px <= x + w && py >= y && py <= y + h);
  chosenWidget = hit ? [hit.area, hit.index] : null;
  draw();
  if (!hit) return;
  e.preventDefault();
  dragCount += 1;
  drag = { place: chosenWidget, merge: `drag ${dragCount}`, startY: e.clientY, moved: false, busy: false, refused: "", why: "" };
  const move = (event) => {
    if (event.pointerId !== e.pointerId) return;
    if (Math.abs(event.clientY - drag.startY) > 6) {
      drag.moved = true;
      document.body.classList.add("dragging");
    }
    if (drag.moved) dragTo(at(event)[1]);
  };
  const stop = () => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", end);
    window.removeEventListener("pointercancel", end);
    window.removeEventListener("blur", end);
    document.body.classList.remove("dragging");
    stopDrag = null;
  };
  const end = (event) => {
    if (event.pointerId !== undefined && event.pointerId !== e.pointerId) return;
    stop();
    // only explain it if that's where you dropped it, not for places you passed over
    if (drag.refused && event.clientY !== undefined && dropPlace(at(event)[1], drag.place).join(" ") === drag.refused) toast(drag.why);
    drag = null;
  };
  stopDrag = () => { stop(); drag = null; };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", end);
  window.addEventListener("pointercancel", end);
  window.addEventListener("blur", end);
}

/** Where a widget dropped at this height would go. */
function dropPlace(y, from) {
  const areas = Object.entries(info.widgets.areas);
  const far = ([, a]) => Math.max(a.start - y, 0, y - a.end);
  const [area] = areas.reduce((best, a) => (far(a) < far(best) ? a : best));
  const others = now.layout.places.filter((w) => w.area === area && !samePlace([w.area, w.index], from));
  return [area, others.filter(({ box: [, top, , h] }) => y > top + h / 2).length];
}

async function dragTo(y) {
  const mine = drag;
  const to = dropPlace(y, mine.place);
  const name = to.join(" ");
  if (mine.busy || samePlace(to, mine.place) || name === mine.refused) return;
  if (!kindOf(widgetAt(mine.place)).areas.includes(to[0])) {
    mine.refused = name;
    mine.why = `${kindOf(widgetAt(mine.place)).title} can only go in the middle.`;
    return;
  }
  mine.busy = true;
  if (await moveWidget(mine.place, to, mine.merge, (text) => { mine.why = text; })) {
    mine.place = to;
    mine.refused = "";
  } else {
    mine.refused = name;
  }
  mine.busy = false;
}

/** Change the chosen widget's settings. */
function editWidget(fn, { merge = null, again = false } = {}) {
  const at = chosenWidget;
  change((p) => { if (p.widgets[at[0]][at[1]]) fn(p.widgets[at[0]][at[1]]); }, merge && `widget ${at.join(" ")} ${merge}`);
  if (again) draw();
}

function checkbox(name, text, checked, pick) {
  return el("label", { className: "check" }, el("input", {
    type: "checkbox", checked, data: { name }, on: { change: (e) => pick(e.target.checked) },
  }), text);
}

function widgetSettings(item) {
  const { widgets } = info;
  const parts = [];
  if (item.type === "note") {
    parts.push(field("Words", el("textarea", {
      rows: 2, value: item.text, className: "caps", spellcheck: false, data: { name: "note text" },
      on: {
        input: (e) => editWidget((w) => { w.text = e.target.value; }, { merge: "text" }),
        change: (e) => { e.target.value = widgetAt(chosenWidget)?.text ?? ""; },
      },
    }), `Up to 2 lines of ${widgets.note_letters}.`),
    field("Color", select(Object.entries(widgets.note_colors), item.color || "info",
      (v) => editWidget((w) => { w.color = v; }), "note color")));
  }
  const choices = widgets.parts[item.type];
  if (choices) {
    const shown = item.show || Object.keys(choices);
    parts.push(el("fieldset", { className: "field" }, el("legend", {}, "Show"), ...Object.entries(choices).map(([id, text]) => {
      const box = checkbox(`part ${id}`, text, shown.includes(id), (on) => editWidget((w) => {
        w.show = Object.keys(choices).filter((k) => (k === id ? on : shown.includes(k)));
      }, { again: true }));
      box.firstChild.disabled = shown.length === 1 && shown[0] === id;      // it has to show something
      return box;
    })));
  }
  if (item.type === "server") {
    parts.push(field("Show", select(Object.entries(widgets.server), item.show || "both",
      (v) => editWidget((w) => { w.show = v; }), "server show")));
  }
  if (item.type === "hangar") {
    parts.push(field("Clock times", select(Object.entries(widgets.hangar_times), item.times || "window",
      (v) => editWidget((w) => { w.times = v; }, { again: true }), "hangar times"),
    "On this PC's clock, 12 or 24 hours as the corner clock is."),
    checkbox("hangar lights", "Show its five lights", item.lights !== false,
      (on) => editWidget((w) => { w.lights = on; }, { again: true })),
    field("Amber for the last", el("input", {
      type: "number", min: 0, max: widgets.max_minutes, step: 1, value: item.minutes ?? widgets.usual.minutes,
      data: { name: "hangar minutes" },
      on: {
        input: (e) => {
          const minutes = Number(e.target.value);
          if (e.target.value !== "" && Number.isInteger(minutes)) editWidget((w) => { w.minutes = minutes; }, { merge: "minutes" });
        },
        change: (e) => { e.target.value = widgetAt(chosenWidget)?.minutes ?? widgets.usual.minutes; },
      },
    }), "Minutes before it closes. 0 turns this off."));
  }
  if (item.type === "warnings") {
    const usual = { ...widgets.usual.assists, ...item.assists };
    parts.push(el("fieldset", { className: "field" }, el("legend", {}, "Usually on"),
      el("p", { className: "hint" }, "A flight assist only shows as a warning when it's different from this."),
      ...Object.entries(widgets.assists).map(([id, text]) => checkbox(`assist ${id}`, text, Boolean(usual[id]),
        (on) => editWidget((w) => { w.assists = { ...usual, [id]: on }; }, { again: true })))));
    parts.push(checkbox("door warnings", "Warn when a door is open, or the doors are unlocked", item.doors !== false,
      (on) => editWidget((w) => { if (on) delete w.doors; else w.doors = false; }, { again: true })));
  }
  if (!kindOf(item).fills) {
    parts.push(field("Size", select([["small", "Small"], ["normal", "Normal"], ["large", "Large"]], item.size || "normal", (v) => {
      const [area, i] = chosenWidget;
      arrange((w) => { w[area][i].size = v; }).then(() => draw());
    }, "widget size")));
  }
  return parts;
}

function widgetRow(area, i) {
  const item = panel.widgets[area][i];
  const at = [area, i];
  const title = item.type === "note" && item.text ? `Note: ${item.text.replace(/\s+/g, " ")}` : kindOf(item).title;
  const open = samePlace(chosenWidget, at);
  const pick = button(title, () => { chosenWidget = open ? null : at; draw(); }, "pick");
  pick.dataset.name = `widget ${area} ${i}`;
  pick.setAttribute("aria-expanded", String(open));
  const icon = (text, label, name, click, off) => el("button", {
    type: "button", className: "icon", ariaLabel: `${label} ${title}`, title: label, disabled: off, data: { name }, on: { click },
  }, text);
  const step = (by) => async () => {
    const to = stepFrom(at, by);
    // keep the focus on the widget, so you can press the same arrow again
    if (await moveWidget(at, to)) $("pane").querySelector(`[data-name="${by < 0 ? "up" : "down"} ${to.join(" ")}"]`)?.focus();
  };
  return el("li", { className: `widget${open ? " chosen" : ""}` }, el("div", { className: "row" }, pick,
    icon("\u25B2", "Move up", `up ${area} ${i}`, step(-1), !stepFrom(at, -1)),
    icon("\u25BC", "Move down", `down ${area} ${i}`, step(1), !stepFrom(at, 1)),
    icon("\u2715", "Remove", `remove ${area} ${i}`, async () => {
      if (!await arrange((w) => { w[area].splice(i, 1); })) return;
      chosenWidget = null;
      draw();
      toast(`${kindOf(item).title} was removed.`, ["Undo", () => command("/api/undo")]);
    })), open && el("div", { className: "settings" }, ...widgetSettings(item)));
}

/** Whether the middle of the panel is made of widgets, or is one of the views that change with the flight. */
function middleField() {
  const names = [["", "Widgets, which you arrange"], ...info.views];
  return field("The middle shows", select(names, panel.view || "", (v) => {
    chosenWidget = null;
    const bare = !Object.values(panel.widgets).flat().length;
    change((p) => {
      if (v) p.view = v;
      else delete p.view;
      if (!v && bare) p.widgets = structuredClone(info.widgets.default);
    });
    draw();
  }, "view"));
}

function widgetsPane() {
  const { widgets } = info;
  if (panel.view) {
    chosenWidget = null;
    return [el("div", { className: "head" }, el("h2", {}, "Widgets")), problemLine(), middleField(),
      el("p", { className: "hint" }, "Its page changes by itself: parked, taking off, flying, jumping, under attack, landing and "
        + "on foot. The line at the bottom says what happened, and why. With only this panel on a switch position, SYM goes "
        + "through its pages. You can change every button and its key, and the colors.")];
  }
  if (!widgetAt(chosenWidget)) chosenWidget = null;
  const key = JSON.stringify(["widgets", panel.colors]);
  if (!pictures[key]) loadPictures("widgets", key);
  const parts = [el("div", { className: "head" }, el("h2", {}, "Widgets")), problemLine(), middleField(),
    el("p", { className: "hint" }, "Drag widgets on the preview, or use the arrows. They can't overlap, and the space for prompts is always kept free.")];
  for (const [area, { title }] of Object.entries(widgets.areas)) {
    const used = now.layout.room[area];
    const meter = el("meter", { min: 0, max: 1, value: used, ariaLabel: `${title} area: ${Math.round(used * 100)}% used` });
    parts.push(el("section", { className: "area" },
      el("div", { className: "area-head" }, el("strong", {}, title), meter, el("span", {}, `${Math.round(used * 100)}% used`)),
      panel.widgets[area].length
        ? el("ul", { className: "widget-list" }, ...panel.widgets[area].map((_, i) => widgetRow(area, i)))
        : el("p", { className: "hint" }, "Empty")));
  }
  if (JSON.stringify(panel.widgets) !== JSON.stringify(widgets.default)) {
    parts.push(el("div", {}, button("Use the usual widgets", async () => {
      chosenWidget = null;
      if (await arrange((w) => Object.assign(w, structuredClone(widgets.default)))) {
        toast("The usual widgets are back.", ["Undo", () => command("/api/undo")]);
      }
      draw();
    })));
  }
  parts.push(el("hr"), el("div", { className: "field" }, el("span", { className: "name" }, "Add a widget"),
    el("div", { className: "gallery" }, ...Object.entries(widgets.kinds).map(([type, kind]) => {
      const areas = now.layout.fits[type];
      const count = Object.values(panel.widgets).flat().filter((w) => w.type === type).length;
      const picture = (pictures[key] || newest.widgets)?.[type];
      const why = count >= kind.most ? (kind.most === 1 ? "Already on this panel" : `You can have ${kind.most}`)
        : areas.length ? kind.about : "There's no room for it";
      return el("button", {
        type: "button", disabled: !areas.length, data: { name: `add ${type}` },
        on: {
          click: async () => {
            const area = areas[0];
            if (!await arrange((w) => { w[area].push(structuredClone(widgets.new[type])); })) return;
            chosenWidget = [area, panel.widgets[area].length - 1];
            draw();
            toast(`${kind.title} was added to the ${widgets.areas[area].title.toLowerCase()}.`);
          },
        },
      }, picture ? el("img", { src: `data:image/png;base64,${picture}`, alt: "" }) : el("div", { className: "wait" }),
      el("strong", {}, kind.title), el("span", {}, why));
    }))), el("hr"));
  const { joystick } = info.settings;
  const saveShade = async (value) => {
    info.settings.joystick = value;
    showBoxes();
    await post("/api/settings", { joystick: value }).catch(report);
  };
  parts.push(checkbox("joystick", "Shade the part my joystick hides", joystick !== null,
    async (on) => { await saveShade(on ? 0.66 : null); draw(); }));
  if (joystick !== null) {
    parts.push(field("Hidden below here", el("input", {
      type: "range", min: 0.3, max: 1, step: 0.01, value: joystick, data: { name: "joystick height" },
      on: { input: (e) => saveShade(Number(e.target.value)) },
    }), "This only shows in the editor."));
  }
  return parts;
}

// ---- groups
function groupsPane() {
  const across = (side) => (side === "L" || side === "R" ? 1 : 0);      // along a side: y, or x on the top and bottom rows
  const order = (side) => Object.entries(info.places).filter(([, p]) => p[2] === side)
    .sort((a, b) => a[1][across(side)] - b[1][across(side)]).map(([k]) => k);
  const sides = { L: order("L"), R: order("R"), T: order("T"), B: order("B") };
  const sideOf = (key) => info.places[key][2];
  const span = ([a, b]) => {
    const list = sides[sideOf(a)];
    return list.slice(Math.min(list.indexOf(a), list.indexOf(b)), Math.max(list.indexOf(a), list.indexOf(b)) + 1);
  };
  // MENU is never in a group
  const taken = (except = -1) => new Set([...Object.keys(FIXED), ...panel.groups.flatMap((g, i) => (i === except ? [] : span(g)))]);
  const rows = (side) => panel.groups.map((g, i) => [g, i]).filter(([g]) => sideOf(g[0]) === side)
    .sort((a, b) => sides[side].indexOf(a[0][0]) - sides[side].indexOf(b[0][0]))
    .map(([g, i]) => {
      const others = taken(i);
      const at = (k) => sides[side].indexOf(k);
      const fits = (a, b) => at(a) < at(b) && span([a, b]).every((k) => !others.has(k));
      const pick = (end) => select(sides[side].filter((k) => (end ? fits(g[0], k) : fits(k, g[1])))
        .map((k) => [k, `${shortName(k)}: ${titleOf(k)}`]), g[end], (v) => {
        change((p) => { p.groups[i][end] = v; });
        draw();
      }, `group ${i} ${end}`);
      const first = pick(0);
      const last = pick(1);
      first.setAttribute("aria-label", "First button");
      last.setAttribute("aria-label", "Last button");
      return el("div", { className: "group" }, first, el("span", { className: "hint" }, "to"), last, el("button", {
        type: "button", className: "plain remove", ariaLabel: "Remove this group", title: "Remove this group",
        on: { click: () => { change((p) => { p.groups.splice(i, 1); }); draw(); } },
      }, "✕"));
    });
  const add = (side) => {
    const used = taken();
    const list = sides[side];
    const spots = list.slice(0, -1).map((k, n) => [k, list[n + 1]]).filter((pair) => !pair.some((k) => used.has(k)));
    const both = spots.find((pair) => pair.every((k) => panel.buttons[k])) || spots[0];
    const node = button("Add a group", () => { change((p) => { p.groups.push(both); }); draw(); });
    node.disabled = !both || panel.groups.length >= 10;
    return el("div", {}, node);
  };
  return [el("div", { className: "head" }, el("h2", {}, "Groups")), problemLine(),
    el("p", { className: "hint" }, "Groups show which buttons belong together, on any side. You can choose how they look in Style."),
    ...["L", "R", "T", "B"].map((side) => el("section", { className: "field" }, el("span", { className: "name" }, SIDES[side]), ...rows(side), add(side)))];
}

// ---- the MFD app's settings
// They belong to the MFD app, not to a panel, so they're used and saved straight away. The app checks each one.
let app = null;              // {mfd, settings} from the MFD app, through the editor
let appShown = "";
let appFollowing = false;
let gamelogTyped = null;     // what you've typed for Game.log, so it isn't lost when the page is redrawn
let gamelogAsked = null;     // Game.log as the MFD app had it when you chose one, until it answers
// where a newer version is. It's written here, so no address from anywhere else is ever opened
const RELEASES_PAGE = "https://github.com/Septimus4/sc-mfd-rs/releases/latest";

const TELEMETRY = {
  LIVE: ["good", "Ship data is arriving."],
  "WAITING FOR GAME": ["", "Waiting for Star Citizen."],
  "NO DATA - RECONNECTING": ["wait", "Connected, but there's no ship data yet. That's normal in the game's menus."],
  "TELEMETRY OFF IN GAME": ["bad", "The game is running, but its telemetry is off."],
  "NO PASSPHRASE FOUND": ["bad", "The game's telemetry passphrase wasn't found. It's in your game settings once Game Telemetry is on. If it's still not found, copy it to my-setup\\config.json (under telemetry, passphrase)."],
  "PASSPHRASE REFUSED": ["bad", "The game didn't accept its telemetry passphrase. If you've just regenerated it, apply the game's settings. If you put one in my-setup\\config.json, check it: capitals matter."],
  "STREAM ENDED": ["wait", "The game stopped sending it."],
  OFF: ["bad", "Switched off in my-setup\\config.json (under telemetry, enabled is false)."],
};

/** Keep asking the MFD app how things are: often while its settings are showing, now and then for the setup list. */
async function followApp() {
  if (appFollowing) return;
  appFollowing = true;
  for (;;) {
    await visible();
    try {
      app = await get("/api/app");
      const text = JSON.stringify(app);
      if (text !== appShown) {
        appShown = text;
        showSetup();
        showDeskFaces();
        if (mode === "edit" && tab === "settings") draw();
        // not while you're choosing something on the Cockpit tab: it's drawn again once you're done
        // only when its own part has changed: the rest of what the app says changes every second
        const desk = app?.settings ? JSON.stringify(app.settings.desk ?? null) : String(Boolean(app));
        if (mode === "edit" && tab === "desk" && desk !== deskShown) {
          if (choosing()) appShown = null;
          else {
            deskShown = desk;
            draw();
          }
        }
      }
    } catch (e) {
      // (if the editor has closed, watch() notices and says so)
      if (e instanceof Refused && e.code === 403) return;      // this page is from an earlier time: there's nothing more to ask
    }
    await pause(mode === "edit" && (tab === "settings" || tab === "desk") ? 1000 : 4000);
  }
}

/** What's still to set up, or null until the MFD app has been asked. */
function setupLeft() {
  if (!app) return null;
  const s = app.settings;
  const left = [];
  if (!s) left.push("Start the MFD app");
  else {
    if (!s.mfd.controls) left.push("Connect the MFD's buttons");
    if (!s.mfd.screen) left.push("Connect the MFD's screen");
    if (!s.mfd.mapped) left.push("Map the MFD's buttons");
    if (!s.mfd.calibrated) left.push("Calibrate the MFD's screen");
    if (s.telemetry.needs_you) left.push("Switch on the game's telemetry");
    if (!s.gamelog.reading) left.push("Find Game.log");
  }
  if (!info.settings.keys_checked) left.push("Check the keys");
  return left;
}

/** The button at the top that says how much setup is left. It goes away when there's none. */
function showSetup() {
  const left = setupLeft();
  const node = $("setup");
  node.hidden = !left?.length;
  if (!left?.length) return;
  node.textContent = `Setup: ${left.length} to do`;
  node.title = `${left.join(". ")}.`;
}

/** Show an alert in the preview here and on the MFD, in a style. chosen: you've just picked it, so the MFD app keeps
it too (and shows it by itself). */
function demoAlert(kind, style, chosen = false) {
  post("/api/show", { situation: kind, alerts: style ? { [kind]: style } : {} }).catch(report);
  setApp(chosen ? `alert-${kind}:${style}` : `alert-test:${kind}`);
}

/** Show sitting down in the preview here and on the MFD, in a style. chosen: you've just picked it, so the MFD app
keeps it too (and shows it by itself). */
function demoLink(style, chosen = false) {
  post("/api/show", { situation: "seat", link: style }).catch(report);
  setApp(chosen ? `link-style:${style}` : "link-demo");
}

async function setApp(command) {
  try {
    await post("/api/app", { command });
  } catch (e) {
    report(e);
  }
}

function settingsPane() {
  const head = el("div", { className: "head" }, el("h2", {}, "Settings"));
  const s = app?.settings;
  const left = setupLeft();
  const step = (ok, title, ...children) => el("li", {},
    el("p", { className: `state ${ok === true ? "good" : ok === false ? "bad" : "wait"}` }, el("strong", {}, title)), ...children);
  const checked = info.settings.keys_checked;
  const keysStep = step(checked, checked ? "Your keys are checked" : "Check the keys",
    !checked && el("p", { className: "hint" }, "The example panel's keys are one player's. The Keys tab lists every button's keys, to check against your keybinds."),
    !checked && el("div", { className: "buttons" }, button("Open the Keys tab", () => { tab = "keys"; draw(); })));
  const setupHead = el("div", { className: "head" }, el("h2", {}, "Setup"),
    el("span", {}, left === null ? "" : left.length ? `${left.length} to do` : "All done"));
  if (!s) {
    return [head, setupHead, el("ol", { className: "setup-list" },
      step(app ? false : null, app ? "Start the MFD app" : "Asking the MFD app…",
        app && el("p", { className: "hint" }, "Run SC-MFD.exe: its icon appears by the clock. The rest of this list, and the MFD app's own settings, appear here once it's running.")),
      keysStep)];
  }
  const choose = (name, options, value, command, disabled = false) => {
    const node = select(options.map(([k, t]) => [String(k), t]), String(value), (v) => setApp(`${command}:${v}`), name);
    node.disabled = disabled;
    return node;
  };
  const onOff = (name, text, checked, command) => checkbox(name, text, checked, (on) => setApp(`${command}:${on ? "on" : "off"}`));
  const minutes = (n) => `${n} minute${n === 1 ? "" : "s"}`;
  const section = (title, ...children) => el("section", { className: "field" }, el("span", { className: "name" }, title), ...children);
  const state = (kind, text) => el("p", { className: `state ${kind}` }, text);
  const off = s.sound === "off";
  const powerDown = s.power_down !== undefined && checkbox("power_down",
    "Power down as soon as Star Citizen closes: the picture collapses like an old CRT, then the MFD turns off",
    s.power_down, (on) => {
      setApp(`power-down:${on ? "on" : "off"}`);
      post("/api/show", { situation: "closing", power_down: on }).catch(report);      // so you can see it
    });
  if (powerDown) powerDown.querySelector("input").disabled = !s.auto;

  if (gamelogAsked !== null && JSON.stringify(s.gamelog) !== gamelogAsked) {
    if (!s.gamelog.problem) gamelogTyped = null;           // it's using it now; if not, what you typed stays to fix
    gamelogAsked = null;
  }
  const typed = gamelogTyped ?? s.gamelog.chosen;
  const path = el("input", { type: "text", value: typed, placeholder: "C:\\Program Files\\Roberts Space Industries\\StarCitizen\\LIVE\\Game.log",
    spellcheck: false, data: { name: "gamelog" }, on: { input: (e) => { gamelogTyped = e.target.value; } } });
  path.setAttribute("aria-label", "Game.log, or the folder it's in");
  const telemetry = TELEMETRY[s.telemetry.status] || ["bad", `Problem: ${s.telemetry.status}`];
  const yes = (ok, good, bad) => state(ok ? "good" : "bad", ok ? good : bad);

  const mfdOk = s.mfd.controls && s.mfd.screen && s.mfd.mapped && s.mfd.calibrated;
  const setup = el("ol", { className: "setup-list" },
    step(true, "The MFD app is running"),
    step(mfdOk, mfdOk ? "The MFD is connected" : "Connect the MFD",
      yes(s.mfd.controls, "Its buttons are connected.", "Its buttons aren't connected. Plug in the MFD's own USB cable."),
      yes(s.mfd.screen, "Its screen is connected.", "Its screen isn't connected. It needs its second USB cable, and DisplayLink's driver."),
      yes(s.mfd.mapped, "Its buttons are mapped.", "Its buttons need mapping: MENU, then MAP on the MFD."),
      yes(s.mfd.calibrated, "Its screen is calibrated.", "Its screen needs calibrating: MENU, then CAL on the MFD.")),
    step(s.telemetry.live ? true : s.telemetry.needs_you ? false : null,
      s.telemetry.needs_you ? "Switch on the game's telemetry" : "The game's telemetry",
      state(telemetry[0], telemetry[1]),
      !s.telemetry.live && el("p", { className: "hint" }, "Ship data (power, shields, fuel, gear and the rest) needs it, and it's off until you switch it on. "
        + "In Star Citizen, open Options, then \"Comms, FOIP, VR & Head Tracking\", set Game Telemetry to Yes and apply. The passphrase is found by itself.")),
    step(Boolean(s.gamelog.reading), s.gamelog.reading ? "Game.log is found" : "Find Game.log",
      s.gamelog.reading ? el("p", { className: "state good path" }, s.gamelog.reading)
        : state("bad", "Not found yet. It's found by itself while Star Citizen runs, or choose it below."),
      el("p", { className: "hint" }, `${s.gamelog.chosen ? "You chose this one. " : s.gamelog.reading ? "Found by itself. " : ""}The exec hangar, monitored space and REFUEL COMPLETE come from it, and your location while there's no telemetry.`),
      path,
      el("div", { className: "buttons" },
        button("Use this file", () => { gamelogTyped = path.value; gamelogAsked = JSON.stringify(s.gamelog); setApp(`gamelog:${path.value}`); }),
        s.gamelog.chosen ? button("Find it by itself", () => { gamelogTyped = null; setApp("gamelog:"); }) : null),
      s.gamelog.problem && el("p", { className: "error", role: "alert" }, s.gamelog.problem)),
    keysStep);

  return [head, setupHead, setup,
    el("div", { className: "head" }, el("h2", {}, "The MFD app's settings")),
    el("p", { className: "hint" }, "These belong to the MFD app, not to a panel, so they're used and saved straight away."),
    section("Screen and button lights",
      field("Screen backlight", choose("backlight", s.backlight_levels, s.backlight ?? "", "backlight", !s.backlight_levels.length),
        s.backlight_levels.length ? "The screen's own brightness, in the steps it has. The BRT knob only darkens the picture."
          : "The screen hasn't said what it can do yet."),
      field("Button lights", choose("lights", s.lights_choices.map((v) => [v, v ? `${v}%` : "Off"]), s.lights, "lights"), "DAY and NGT change this too."),
      s.clocks && field("Clock", choose("clock", s.clocks, s.clock, "clock"), "The time in the corner of the MFD. It's this PC's own clock.")),
    section("HIT and missile alerts",
      el("p", { className: "hint" }, "Both are only ever the border of the screen, made to be told apart out of the corner of your eye: "
        + "HIT is red and sudden, and a missile warning is orange and keeps going. A missile warning always wins: while one is up, hits don't show."),
      ...(s.alert_hit_choices ? [
        field("HIT border", select(s.alert_hit_choices, s.alert_hit, (v) => demoAlert("hit", v, true), "alert-hit")),
        field("Missile border", select(s.alert_missile_choices, s.alert_missile, (v) => demoAlert("missile", v, true), "alert-missile")),
      ] : []),
      field("Button lights during an alert", choose("flash", s.flash_choices.map((v) => [v, v ? `Follow the alert, at ${v}%` : "Stay as they are"]), s.flash, "flash"),
        "They flash as HIT's border does, and fade in and out during a missile warning. They're one backlight, so nothing can move around them."),
      el("div", { className: "buttons" }, button("Demo HIT", () => demoAlert("hit", s.alert_hit)), button("Demo missile", () => demoAlert("missile", s.alert_missile))),
      el("p", { className: "hint" }, "Choosing a style, or a demo, shows it in the preview here and on the MFD, which turns on first. "
        + "MISL CLR stops the missile demo.")),
    section("Turning on and off",
      onOff("auto", "Follow Star Citizen: on at its menu, off after it closes", s.auto, "auto"),
      ...(powerDown ? [
        powerDown,
        el("div", { className: "buttons" }, button("Demo Star Citizen closing", () => post("/api/show", { situation: "closing", power_down: s.power_down }).catch(report))),
      ] : []),
      field("If that's off, turn off after Star Citizen closes in", choose("off_after", s.off_after_choices.map((v) => [v, minutes(v)]), s.off_after, "off_after", !s.auto || s.power_down === true),
        "There's no animation then."),
      field("After a button press, stay on for", choose("wake", s.wake_choices.map((v) => [v, minutes(v)]), s.wake, "wake", !s.auto)),
      onOff("startup", "Start with Windows", s.startup, "startup")),
    section("Startup animation",
      onOff("animation", "Play it at turn-on and when Star Citizen starts", s.animation, "animation"),
      el("div", { className: "buttons" }, button("Play it now", () => setApp("play-animation")))),
    section("Effects",
      onOff("signal_lost", "After EJECT: SIGNAL LOST for a moment, as if the ship's feed had cut out", s.signal_lost, "signal-lost"),
      el("p", { className: "hint" }, "Only once the game's telemetry says you've left the ship, because not every ship can eject."),
      ...(s.effects ? [
        onOff("effect_dim", "Dim the button labels and lights while the game isn't the window in front", s.effects.dim, "effect:dim"),
        onOff("effect_link", "DATA LINK and the ship's name when you sit down, and a flicker when you get up", s.effects.link, "effect:link"),
        ...(s.link_styles ? [
          field("How sitting down looks", Object.assign(select(s.link_styles, s.link_style, (v) => demoLink(v, true), "link-style"), { disabled: !s.effects.link }),
            "Choosing one shows it in the preview here, and on the MFD if your panel is showing."),
          el("div", { className: "buttons" }, Object.assign(button("Demo sitting down", () => demoLink(s.link_style)), { disabled: !s.effects.link })),
        ] : []),
        onOff("effect_ship_power", "The picture collapses like an old CRT when the ship's power goes off, and warms up when it comes on",
          s.effects.ship_power, "effect:ship_power"),
        onOff("effect_death", "Static when you die, then dim until you respawn", s.effects.death, "effect:death"),
      ] : []),
      el("p", { className: "hint" }, "Any button ends an effect and still does its job. HIT and missile alerts still show over "
        + "them, except once you've ejected or died, when they aren't yours. Each one is in the preview's situations.")),
    s.auto_panels !== undefined && section("Panels",
      onOff("auto_panels", "Change panels by themselves, as each switch position says in the Panels tab", s.auto_panels, "auto-panels"),
      el("p", { className: "hint" }, "Off, the switch, SYM and MENU are the only ways to change panels."),
      s.ship_colors !== undefined && onOff("ship_colors", "Use an accent color for whoever made the ship you're in", s.ship_colors, "ship-colors"),
      s.ship_colors !== undefined && el("p", { className: "hint" }, "Gauges and lit buttons change color. Words, numbers, cautions and alerts keep theirs.")),
    s.ships && section("Ship list",
      onOff("ships", "Use the Star Citizen Wiki's ship list: each ship's usual name, and a dimmed EJECT in ships with no ejection seat",
        s.ships.use, "ships"),
      onOff("ships_update", "Check for a newer list when the MFD app starts, and once a day", s.ships.update, "ships-update"),
      el("p", { className: "hint" }, `${s.ships.count ? `The list on this PC has ${s.ships.count} ships${s.ships.made ? `, from ${s.ships.made}` : ""}${s.ships.game ? ` (${s.ships.game})` : ""}. ` : ""}`
        + "Everything works without it: a ship that isn't in it is named as the game names it. Checking for a newer one fetches "
        + "one small file from this project's files on GitHub, the same for everyone, so nothing about you or your ship is sent.")),
    s.hangar && section("Exec hangar",
      onOff("hangar_update", "Download the hangar's timings from exec.xyxyll.com every few hours", s.hangar.update, "hangar-update"),
      s.hangar.update && s.hangar.problem && state("bad", "The last download didn't work, so the widget is using the timings it already had."),
      el("p", { className: "hint" }, `${s.hangar.patch && s.hangar.patch !== "?" ? `The timings on this PC are for ${s.hangar.patch}${s.hangar.updated && s.hangar.updated !== "?" ? `, from ${s.hangar.updated}` : ""}. ` : ""}`
        + "The exec hangar widget works out the cycle the same way as Xyxyll's exec.xyxyll.com, whose timings change when a patch shifts it. "
        + "Off, nothing is downloaded and the widget keeps using the last timings it has, which can drift after a patch. "
        + "It's the same request for everyone, so nothing about you is sent.")),
    s.version && section("App updates",
      onOff("update_check", "Check for updates when the app starts, and once a day", s.version.check, "update-check"),
      s.version.newer
        ? el("p", { className: "state wait" }, `Version ${s.version.newer} is available. You have ${s.version.have}. `,
          el("a", { href: RELEASES_PAGE, target: "_blank", rel: "noopener noreferrer" }, "Open the download page"))
        : state(s.version.checking ? "wait" : s.version.problem ? "bad" : s.version.checked ? "good" : "",
          s.version.checking ? "Checking for updates\u2026" : s.version.problem ? `Couldn't check for updates. You have version ${s.version.have}.`
            : s.version.checked ? `You're up to date: version ${s.version.have}.` : `You have version ${s.version.have}.`),
      el("div", { className: "buttons" }, Object.assign(button("Check now", () => setApp("check-update")), { disabled: s.version.checking })),
      el("p", { className: "hint" }, "Checking asks GitHub for this project's latest release: one small request, the same for everyone. "
        + "It only says that an update is available, here, on MENU and in the tray menu. Nothing is downloaded or installed, "
        + "and your my-setup folder stays as it is when you replace SC-MFD.exe.")),
    section("Button sounds",
      field("Sound", choose("sound", s.sounds, s.sound, "sound"), "Only buttons make sounds, never alerts."),
      field("Volume", choose("sound-volume", s.volumes.map((v) => [v, `${v}%`]), s.volume, "sound-volume", off)),
      el("span", { className: "name" }, "Hear what each one means"),
      el("div", { className: "buttons" }, ...[["press", "A press"], ["armed", "Press again"], ["confirm", "Accepted"], ["refused", "Not sent"]]
        .map(([kind, text]) => Object.assign(button(text, () => setApp(`sound-test:${kind}`)), { disabled: off }))),
      el("p", { className: "hint" }, "Press again: the first of two presses, such as EJECT. Accepted: the second one. "
        + "Not sent: the game isn't the active window, or the button has no key."),
      s.sound_problem && el("p", { className: "error" }, "No sound: check the PC's sound device."))];
}

// ---- the MCDU and the UFC + HUD panel: the MFD app runs them, so their settings are the app's, used and saved straight away
const deskNew = { mcdu: "", ufc: "", ecam: "", fcu: "" };          // the key or button a new keybind is for
let deskShown = null;                            // what the Cockpit tab was last drawn from
let deskSignalsOpen = false;                     // is the list of signals open?

/** JSON with only ASCII in it: settings reach the app in a header. */
const asciiJson = (o) => JSON.stringify(o).replace(/[\u007f-\uffff]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);

/** Is a list open, a key being recorded, or a field being typed in on this tab? Then it isn't drawn again yet. */
function choosing() {
  const a = document.activeElement;
  return Boolean(stopRecording) || Boolean(a && $("pane").contains(a) && (a.tagName === "SELECT" || a.tagName === "INPUT"));
}

/** Send a choice made on this tab, and let go of the list or box it was made in, so the tab is drawn again with it. */
function deskSet(command) {
  const a = document.activeElement;
  if (a && $("pane").contains(a) && (a.tagName === "SELECT" || a.tagName === "INPUT")) a.blur();
  return setApp(command);
}

function deskPane() {
  const head = el("div", { className: "head" }, el("h2", {}, "MCDU, UFC, ECAM & FCU"));
  const s = app?.settings;
  if (!s) {
    return [head, el("p", { className: "hint" }, app ? "Start the MFD app: these panels are its own, so their settings appear here once it's running."
      : "Asking the MFD app\u2026")];
  }
  const d = s.desk;
  if (!d) return [head, el("p", { className: "hint" }, "MFD 1 runs these panels, and it hasn't said anything about them yet.")];
  const section = (title, ...children) => el("section", { className: "field" }, el("span", { className: "name" }, title), ...children);
  const state = (kind, text) => el("p", { className: `state ${kind}` }, text);
  // a level set by hand (a knob, BRT/DIM) needn't be a multiple of 10: it's in the list too
  const pct = (name, value, command) => select([...new Set([...d.levels, value])].sort((a, b) => a - b).map((v) => [String(v), v ? `${v}%` : "Off"]),
    String(value), (v) => deskSet(`${command}=${v}`), name);
  const pick = (name, options, value, command) => select(options.map(([k, t]) => [k, t]), value, (v) => deskSet(`${command}=${v}`), name);
  const onOff = (name, text, checked, command) => checkbox(name, text, checked, (on) => deskSet(`${command}=${on ? "on" : "off"}`));

  // a keybind list: one row per key, with Record/List to change it and Remove; then a row to add one
  const binds = (panel, rows, keyChoices, keyTitle, last) => {
    const list = rows.map(([key, combo]) => el("div", { className: "bind", data: { bind: `${panel}-${key}` } },
      el("strong", {}, keyTitle(key)),
      keysField(`${panel} ${key}`, combo, `${keyTitle(key)} keys`, (c) => deskSet(`${panel}:bind=${key}=${c}`), `desk-${panel}-${key}`),
      el("div", { className: "buttons" }, button("Remove", () => deskSet(`${panel}:bind=${key}=`)))));
    const chosen = deskNew[panel] || (last !== null && last !== undefined ? String(last) : "");
    // keyChoices: [value, title] pairs. A key pressed that isn't in the list (a UFC button with no name) is added to it.
    const choices = chosen && !keyChoices.some(([k]) => k === chosen) ? [...keyChoices, [chosen, keyTitle(chosen)]] : keyChoices;
    const choice = select([["", "Choose one"], ...choices], chosen, (v) => { deskNew[panel] = v; draw(); }, `${panel} new key`);
    const adding = chosen && !rows.some(([k]) => String(k) === String(chosen));
    const lastText = last !== null && last !== undefined ? `Last pressed on the panel: ${keyTitle(last)}. Press one to choose it.`
      : "Press a key on the panel to see its name here.";
    return [
      list.length ? el("div", { className: "binds" }, ...list) : el("p", { className: "hint" }, "No keybinds yet."),
      field("Add a keybind for", choice, lastText),
      adding && keysField(`${panel} new`, "", `${keyTitle(chosen)} keys`, (c) => { deskNew[panel] = ""; chooserOpen = {}; deskSet(`${panel}:bind=${chosen}=${c}`); }, `desk-${panel}-new`),
    ];
  };

  const m = d.mcdu;
  const mcdu = section("MCDU",
    onOff("mcdu_enabled", "Use the MCDU: Star Citizen pages on its screen, its lamps, and its keys", m.enabled, "mcdu:enabled"),
    m.enabled && (m.connected ? state("good", `Connected: ${/^MOZA/.test(m.connected) ? "" : "MCDU "}${m.connected}. It's showing the ${m.showing} page.`)
      : m.problem ? state("bad", `Can't be used: ${m.problem}.`)
      : state("bad", "Not found. Plug in the MCDU: it's found by itself, under any of its names. A MOZA MA3F or MB7F works too (not yet tried on a real one).")),
    ...(m.enabled ? [
      field("Screen brightness", pct("mcdu_brightness", m.brightness, "mcdu:brightness"), "BRT and DIM on the MCDU change it too, and it's kept."),
      field("Key lights", pct("mcdu_key_lights", m.key_lights, "mcdu:key_lights")),
      field("Indicator lamps", pct("mcdu_indicators", m.indicators, "mcdu:indicators"),
        "RDY: telemetry is live. FAIL: a warning light is on. FM: a waypoint is set. IND: quantum travel. STATUS: the game is running. MENU: on the menu."),
      field("Page when the app starts", pick("mcdu_page", d.mcdu_pages, m.page, "mcdu:page"),
        "On the MCDU: MCDU MENU for the menu, INIT ship, PROG flight, FPLN nav, DATA systems, ATC COMM game, UP and DOWN for the next page."),
      el("span", { className: "name" }, "Keys that send a keybind"),
      el("p", { className: "hint" }, "A key with a keybind sends it to Star Citizen instead of doing its usual job, and only while the game is the window in front."),
      ...binds("mcdu", m.keys, d.mcdu_key_names.map((k) => [k, k]), (k) => k, m.last_key),
    ] : []));

  const u = d.ufc;
  // a UFC window: one of the game's choices, or your own binding, with what it shows now
  const windowRow = (w) => {
    const kind = w.key.startsWith("option") ? "options" : w.key.startsWith("comm") ? "comm" : "scratchpad";
    const list = [...d.ufc_choices[kind]];
    if (w.choice !== "custom" && !list.some(([k]) => k === w.choice)) list.push([w.choice, w.choice]);
    list.push(["custom", "Your own\u2026"]);
    const letterKey = kind === "scratchpad" ? "label" : "text";
    const mine = () => ({ [letterKey]: w.text, value: w.value, lit: w.lit });
    const send = (b) => deskSet(`ufc:${w.key}=${asciiJson(b)}`);
    // "your own" starts from what the window shows now, so there's something to change rather than a blank
    const chooser = select(list, w.choice, (v) => (v === "custom" ? send(mine()) : deskSet(`ufc:${w.key}=${v}`)), `ufc_${w.key}`);
    const rows = [field(w.title, chooser), el("p", { className: "hint" }, "Shows now: ", el("code", { className: "glass" }, w.shows || " "))];
    if (w.choice === "custom") {
      const box = (label, key, value, max, hint, placeholder) => field(label, el("input", {
        type: "text", value, maxLength: max, placeholder, spellcheck: false, autocomplete: "off", data: { name: `ufc_${w.key}_${key}` },
        on: { change: (e) => send({ ...mine(), [key]: e.target.value }) },
      }), hint);
      if (w.letters) rows.push(box("Letters", letterKey, w.text, w.letters, `Up to ${w.letters}, shown as they are.`, kind === "scratchpad" ? "SP" : "GEAR"));
      if (kind === "options") {
        rows.push(box("Lit when", "lit", w.lit, 200, "The \u201c:\u201d lights while this is on. A signal that's on/off, or a test: "
          + "ship.gear == \"DEPLOYED\", power.SHLD and not power.WPN, ship.speed > 200.", "ship.lights"));
        rows.push(box("Letters from (if you like)", "value", w.value, 200, "Leave empty to show the letters above. "
          + "Or show a signal instead: left(ship.gear, 4) shows DEPL, RETR\u2026", ""));
      } else {
        rows.push(box("Shows", "value", w.value, 200, kind === "scratchpad"
          ? "A number or a text, seven digits at most: round(ship.speed), round(ship.g * 10), mmss(nav.time_to_go), time.hhmm. "
            + "It shows \u201c-\u201d while a signal it reads is missing (the game isn't sending it)."
          : "A count from 0 to 20 (rounded, and kept in that range): cautions + warnings, ship.hydrogen / 5.", "round(ship.speed)"));
      }
      if (w.error) rows.push(el("p", { className: "error" }, `Can't be read: ${w.error}.`));
      if (w.unknown.length) rows.push(el("p", { className: "error" }, `${w.unknown.join(", ")}: not in ${d.game.name}'s signals (a typo?). They're listed below.`));
    }
    return el("div", { className: "ufc-window", data: { window: w.key } }, ...rows);
  };
  // every signal the game gives, by group, with its value now: names to use in your own bindings
  const shown = (v) => (v === null || v === undefined ? "\u2014" : v === true ? "on" : v === false ? "off"
    : typeof v === "number" ? String(Math.round(v * 100) / 100) : String(v));
  const signalTable = () => {
    const rows = [];
    let group = null;
    for (const [name, title, unit, g, kind, value] of d.signals) {
      if (g !== group) {
        group = g;
        rows.push(el("tr", {}, el("th", { colSpan: 3 }, g || "Other")));
      }
      const copy = el("code", { className: "signal", title: "Copy", on: { click: () => navigator.clipboard?.writeText(name).then(() => { copy.dataset.copied = "1"; }) } }, name);
      rows.push(el("tr", {}, el("td", {}, copy),
        el("td", {}, [title, unit].filter(Boolean).join(", ") + (kind && kind !== "number" ? ` (${kind})` : "")),
        el("td", {}, name.endsWith("*") ? "" : shown(value))));
    }
    const details = el("details", { open: deskSignalsOpen, on: { toggle: () => { deskSignalsOpen = details.open; } } },
      el("summary", {}, `${d.game.name}'s signals, for your own bindings`),
      el("p", { className: "hint" }, "Click a name to copy it. A dash: the game isn't sending it now. Telemetry signals are there only while it's live. "
        + "Combine them with + - * / %, compare with == != < > <= >= (text without case), join tests with and, or, not, "
        + "and use x ?? y for y when x is missing. Text goes in quotes."),
      el("table", { className: "signals" }, el("tbody", {}, ...rows)),
      el("p", { className: "hint" }, "Functions: ", ...d.functions.flatMap((f, i) => [i ? " \u00b7 " : "", el("code", {}, f)])));
    return details;
  };
  const ufc = section("UFC and HUD panel",
    onOff("ufc_enabled", "Use the UFC: Star Citizen numbers and states on its glass, its backlights, and its buttons", u.enabled, "ufc:enabled"),
    u.enabled && (u.connected ? state("good", `Connected: CarrierAce ${u.connected}.`) : state("bad", "Not found. Plug in the UFC: it's found by itself.")),
    ...(u.enabled ? [
      field("Glass brightness", pct("ufc_brightness", u.brightness, "ufc:brightness"), "At Off, nothing on the glass can be seen."),
      field("UFC key lights", pct("ufc_key_lights", u.key_lights, "ufc:key_lights")),
      field("HUD panel lights", pct("ufc_hud_lights", u.hud_lights, "ufc:hud_lights")),
      el("span", { className: "name" }, "Knobs"),
      el("p", { className: "hint" }, "A knob sets its level as you turn it, and the level is kept. Set here, a level stays until the knob is next turned. "
        + "All the way down is off. On each MFD, as in the F/A-18: the BRT knob sets the screen, DAY/NGT the day or night range, and GAIN (an extra) the button lights."),
      ...u.knobs.map(([id, title, job]) => field(title, pick(`ufc_knob_${id}`, d.ufc_knob_jobs, job, `ufc:knob_${id}`))),
      el("span", { className: "name" }, "What the glass shows"),
      el("p", { className: "hint" }, `Pick from ${d.game.name}'s list, or choose \u201cYour own\u2026\u201d to write it from the game's signals. `
        + "The scratchpad is the long number at the top, with two letters saying what it is (SP speed, AL altitude\u2026). "
        + "Each option window shows four letters, and its \u201c:\u201d lights while its state is on. The two COMM windows show a number from 0 to 20."),
      d.game.problems.length > 0 && el("p", { className: "error" }, `${d.game.name}'s game pack has mistakes: ${d.game.problems.join("; ")}.`),
      ...u.windows.map(windowRow),
      signalTable(),
      el("span", { className: "name" }, "Buttons that send a keybind"),
      el("p", { className: "hint" }, "The UFC's buttons are also an ordinary game controller, so you can bind them in Star Citizen instead: the game names "
        + "them by the button number shown here (A/P is button 20). Don't do both for one button. Switches count as a button "
        + "for each position, pressed as you move into it. A keybind here is sent only while the game is the window in front."),
      ...binds("ufc", u.keys, d.ufc_buttons, (k) => d.ufc_buttons.find(([n]) => n === String(k))?.[1] ?? `Button ${k}`, u.last_button),
    ] : []));

  const e = d.ecam || { enabled: false };
  // an ECAM key lamp: one of the game's choices, or your own test
  const lampRow = (l) => {
    const list = [...d.ecam_choices];
    if (l.choice !== "custom" && !list.some(([k]) => k === l.choice)) list.push([l.choice, l.choice]);
    list.push(["custom", "Your own\u2026"]);
    const send = (b) => deskSet(`ecam:lamp_${l.key}=${asciiJson(b)}`);
    const chooser = select(list, l.choice, (v) => (v === "custom" ? send({ lit: l.lit }) : deskSet(`ecam:lamp_${l.key}=${v}`)), `ecam_lamp_${l.key}`);
    const rows = [field(`${l.title}`, chooser, l.on ? "Lit now." : "Out now.")];
    if (l.choice === "custom") {
      rows.push(field("Lit when", el("input", {
        type: "text", value: l.lit, maxLength: 200, placeholder: "caution.THR != \"NOMINAL\"", spellcheck: false, autocomplete: "off",
        data: { name: `ecam_lamp_${l.key}_lit` }, on: { change: (ev) => send({ lit: ev.target.value }) },
      }), "A signal that's on/off, or a test: warnings > 0, ship.hydrogen < 20, ship.gear == \"DEPLOYED\"."));
      if (l.error) rows.push(el("p", { className: "error" }, `Can't be read: ${l.error}.`));
      if (l.unknown.length) rows.push(el("p", { className: "error" }, `${l.unknown.join(", ")}: not in ${d.game.name}'s signals (a typo?).`));
    }
    return el("div", { className: "ufc-window", data: { lamp: l.key } }, ...rows);
  };
  const ecamName = (k) => {
    const x = (d.ecam_keys || []).find(([n]) => n === String(k));
    return x ? `${x[2]} (${k})` : `Button ${k}`;
  };
  const ecam = section("ECAM",
    onOff("ecam_enabled", "Use the ECAM: Star Citizen's caution lights on its key lamps, and its keys", e.enabled, "ecam:enabled"),
    e.enabled && (e.connected ? state("good", "Connected: ECAM.") : state("bad", "Not found. Plug in the ECAM: it's found by itself.")),
    ...(e.enabled ? [
      field("Backlight", pct("ecam_backlight", e.backlight, "ecam:backlight"), "The lettering and EMER CANC."),
      field("Lit key lamps", pct("ecam_lamp_level", e.lamp_level, "ecam:lamp_level")),
      el("span", { className: "name" }, "When each key lamp is lit"),
      el("p", { className: "hint" }, "Each system key has a lamp. Out of the box they follow Star Citizen's caution lights: ENG thrusters, BLEED coolers, "
        + "PRESS shields, ELEC power, HYD weapons, APU quantum drive, COND radar, F/CTL proximity, STS missile; FUEL is hydrogen under 20%, "
        + "DOOR doors open, WHEEL gear down, the left CLR any warning and the right CLR any caution. The lamps go out when the app closes."),
      ...(e.lamps || []).map(lampRow),
      el("span", { className: "name" }, "Keys that send a keybind"),
      el("p", { className: "hint" }, "The ECAM's keys are also an ordinary game controller, so you can bind them in Star Citizen instead, by the button "
        + "number shown here. Don't do both for one key. A keybind here is sent only while the game is the window in front."),
      ...binds("ecam", e.keys || [], (d.ecam_keys || []).map(([n]) => [n, ecamName(n)]), ecamName, e.last_key),
    ] : []));

  return [head, el("p", { className: "hint" }, "The MFD app runs these panels (MFD 1 does), so these settings are used and saved straight away. "
    + "When the app closes, it clears the MCDU's screen and the UFC's glass, which would otherwise keep showing the last thing sent."), mcdu, ufc, ecam, fcuSection()];

  // the FCU and its EFIS panels: four windows and two, their button lamps, their keys
  function fcuSection() {
    const f = d.fcu || { enabled: false };
    const numberRow = (w) => {
      const list = [...d.fcu_numbers];
      if (w.choice !== "custom" && !list.some(([k]) => k === w.choice)) list.push([w.choice, w.choice]);
      list.push(["custom", "Your own\u2026"]);
      const send = (b) => deskSet(`fcu:${w.key}=${asciiJson(b)}`);
      const chooser = select(list, w.choice, (v) => (v === "custom" ? send({ value: w.value }) : deskSet(`fcu:${w.key}=${v}`)), `fcu_${w.key}`);
      const rows = [field(`${w.title} (${w.places} digits)`, chooser, `Shows now: ${w.shows || "\u2014"}`)];
      if (w.choice === "custom") {
        rows.push(field("Shows", el("input", {
          type: "text", value: w.value, maxLength: 200, placeholder: "round(ship.speed)", spellcheck: false, autocomplete: "off",
          data: { name: `fcu_${w.key}_value` }, on: { change: (ev) => send({ value: ev.target.value }) },
        }), "A number (rounded, sign left out) or a few letters and digits. \u201c-\u201d while a signal it reads is missing."));
        if (w.error) rows.push(el("p", { className: "error" }, `Can't be read: ${w.error}.`));
        if (w.unknown.length) rows.push(el("p", { className: "error" }, `${w.unknown.join(", ")}: not in ${d.game.name}'s signals (a typo?).`));
      }
      return el("div", { className: "ufc-window", data: { window: `fcu_${w.key}` } }, ...rows);
    };
    const lampRow = (l) => {
      const list = [...d.fcu_lamp_choices];
      if (l.choice !== "custom" && !list.some(([k]) => k === l.choice)) list.push([l.choice, l.choice]);
      list.push(["custom", "Your own\u2026"]);
      const send = (b) => deskSet(`fcu:lamp_${l.key}=${asciiJson(b)}`);
      const chooser = select(list, l.choice, (v) => (v === "custom" ? send({ lit: l.lit }) : deskSet(`fcu:lamp_${l.key}=${v}`)), `fcu_lamp_${l.key}`);
      const rows = [field(l.title, chooser, l.on ? "Lit now." : "Out now.")];
      if (l.choice === "custom") {
        rows.push(field("Lit when", el("input", {
          type: "text", value: l.lit, maxLength: 200, placeholder: "ifcs.CPLD", spellcheck: false, autocomplete: "off",
          data: { name: `fcu_lamp_${l.key}_lit` }, on: { change: (ev) => send({ lit: ev.target.value }) },
        }), "A signal that's on/off, or a test: power.SHLD, ship.speed > 200."));
        if (l.error) rows.push(el("p", { className: "error" }, `Can't be read: ${l.error}.`));
        if (l.unknown.length) rows.push(el("p", { className: "error" }, `${l.unknown.join(", ")}: not in ${d.game.name}'s signals (a typo?).`));
      }
      return el("div", { className: "ufc-window", data: { lamp: l.key } }, ...rows);
    };
    const fcuName = (k) => {
      const x = (d.fcu_keys || []).find(([n]) => n === String(k));
      return x ? `${x[1]} (${k})` : `Button ${k}`;
    };
    const efis = f.efis || [false, false];
    // with an FCU connected, only the EFIS panels it has
    const here = (key) => {
      if (!f.connected) return true;
      if (key === "baro_l" || key.startsWith("L_")) return efis[0];
      if (key === "baro_r" || key.startsWith("R_")) return efis[1];
      return true;
    };
    return section("FCU and EFIS",
      onOff("fcu_enabled", "Use the FCU: Star Citizen numbers on its glass and the EFIS's, states on their button lamps, and their keys", f.enabled, "fcu:enabled"),
      f.enabled && (f.connected ? state("good", `Connected: ${f.connected}.`) : state("bad", "Not found. Plug in the FCU: it's found by itself, with or without its EFIS panels.")),
      !f.enabled && el("p", { className: "hint" }, "New: its glass and lamps are from notes on the protocol, not yet checked on a real FCU."),
      ...(f.enabled ? [
        field("Backlight", pct("fcu_backlight", f.backlight, "fcu:backlight")),
        field("Glass brightness", pct("fcu_brightness", f.brightness, "fcu:brightness")),
        field("Lit button lamps", pct("fcu_lamp_level", f.lamp_level, "fcu:lamp_level")),
        el("span", { className: "name" }, "What the glass shows"),
        el("p", { className: "hint" }, "SPD has three digits: past 999 m/s it shows km/s (1.23) with MACH lit. ALT has five: past 99,999 m it shows km. "
          + "V/S shows its sign. Each EFIS has four digits."),
        ...(f.windows || []).filter((w) => here(w.key)).map(numberRow),
        el("span", { className: "name" }, "When each button lamp is lit"),
        ...(f.lamps || []).filter((l) => here(l.key)).map(lampRow),
        el("span", { className: "name" }, "Keys that send a keybind"),
        el("p", { className: "hint" }, "Each knob is four keys: turned left, turned right, pushed, pulled; a turn sends its keybind once per click. "
          + "The FCU's keys are also an ordinary game controller, so you can bind them in Star Citizen instead. A keybind here is sent only while "
          + "the game is the window in front."),
        ...binds("fcu", f.keys || [], (d.fcu_keys || []).map(([n]) => [n, fcuName(n)]), fcuName, f.last_key),
      ] : []));
  }
}

// ---- the MCDU and the UFC + HUD panel, drawn as they look, beside their settings ----------------------------
// Built once; showDeskFaces() then follows what the app says: the MCDU's screen and lamps, the UFC's glass, and which
// keys have a keybind. Clicking a key, a window or a knob goes to its setting on the tab.

/** What each MCDU key does when it has no keybind. */
const MCDU_USUAL = {
  MENU: "the menu", INIT: "the SHIP page", PROG: "the FLIGHT page", PERF: "the FLIGHT page", FPLN: "the NAV page",
  DIR: "the NAV page", RADNAV: "the NAV page", DATA: "the SYSTEMS page", FUELPRED: "the SYSTEMS page",
  ATCCOMM: "the GAME page", AIRPORT: "the GAME page", UP: "the previous page", DOWN: "the next page",
  LEFT: "more of the SYSTEMS page", RIGHT: "more of the SYSTEMS page", BRT: "screen brighter", DIM: "screen dimmer",
  LSK6L: "back to the menu", LSK1L: "a page, on the menu", LSK2L: "a page, on the menu", LSK3L: "a page, on the menu",
  LSK4L: "a page, on the menu", LSK5L: "a page, on the menu",
};
const MCDU_LABEL = {
  FPLN: "F-PLN", RADNAV: "RAD NAV", FUELPRED: "FUEL PRED", SECFPLN: "SEC F-PLN", ATCCOMM: "ATC COMM", MENU: "MCDU MENU",
  LEFT: "←", RIGHT: "→", UP: "↑", DOWN: "↓", BLANK1: "", BLANK2: "",
};
const MCDU_ROWS_FN = [["DIR", "PROG", "PERF", "INIT", "DATA", "BLANK1", "BRT"],
  ["FPLN", "RADNAV", "FUELPRED", "SECFPLN", "ATCCOMM", "MENU", "DIM"], ["AIRPORT", "BLANK2"]];
const MCDU_ARROWS = [["LEFT", "UP"], ["RIGHT", "DOWN"]];
const MCDU_DIGITS = [["1", "2", "3"], ["4", "5", "6"], ["7", "8", "9"], [".", "0", "+/-"]];
const MCDU_ALPHA = [["A", "B", "C", "D", "E"], ["F", "G", "H", "I", "J"], ["K", "L", "M", "N", "O"], ["P", "Q", "R", "S", "T"],
  ["U", "V", "W", "X", "Y"], ["Z", "/", "SP", "OVFY", "CLR"]];
const MCDU_COLORS = { k: "#000", a: "#ffb347", w: "#f2f2f2", c: "#5fd8ff", g: "#5cf08a", m: "#ff7ef5", r: "#ff5a52",
  y: "#ffe45c", b: "#c08a4a", e: "#a2a8ae", x: "#cfc68a" };

// The UFC: its buttons by number (ufc_pages::BUTTONS), laid out as on the F/A-18's up-front control.
const UFC_FUNCTIONS = [[20, "A/P"], [21, "IFF"], [22, "TCN"], [23, "ILS"], [24, "D/L"], [25, "BCN"], [26, "ON/OFF"]];
// The keypad: number, label, and the small letter above it.
const UFC_KEYPAD = [[2, "1"], [3, "2", "N"], [4, "3"], [5, "4", "W"], [6, "5"], [7, "6", "E"], [8, "7"], [9, "8", "S"],
  [10, "9"], [11, "CLR"], [12, "0", "-"], [13, "ENT"]];
// The HUD control panel: each switch with its positions (button numbers), and the knobs between them.
const HUD_PARTS = [
  { title: "REJ", positions: [[65, "NORM"], [66, "REJ 1"], [67, "REJ 2"]] },
  { knob: "hud_sym_brt", title: "SYM BRT" },
  { title: "", positions: [[68, "DAY"], [69, "NIGHT"]] },
  { knob: "hud_black_lvl", title: "BLK LVL" },
  { title: "VIDEO", positions: [[70, "W/B"], [71, "VID"], [72, "OFF"]] },
  { knob: "hud_balance", title: "BAL" },
  { knob: "hud_aoa", title: "AOA" },
  { title: "ALT", positions: [[73, "BARO"], [74, "RDR"]] },
  { title: "ATT", positions: [[75, "INS"], [76, "AUTO"], [77, "STBY"]] },
  { title: "HDG", positions: [[80, "‹"], [79, "•"], [78, "›"]] },
  { title: "CRS", positions: [[83, "‹"], [82, "•"], [81, "›"]] },
];

// The ECAM control panel: its rows as on the panel (button number, label; 0 is an empty place), and which have a lamp.
const ECAM_ROWS = [[[1, ""], [2, "T.O CONFIG"], [3, ""], [0, ""], [4, "EMER CANC"], [0, ""]],
  [[5, "ENG"], [6, "BLEED"], [7, "PRESS"], [8, "ELEC"], [9, "HYD"], [10, "FUEL"]],
  [[11, "APU"], [12, "COND"], [13, "DOOR"], [14, "WHEEL"], [15, "F/CTL"], [16, "ALL"]],
  [[17, "CLR"], [18, ""], [19, "STS"], [20, "RCL"], [21, ""], [22, "CLR"]]];
const ECAM_LAMPS = { 5: "ENG", 6: "BLEED", 7: "PRESS", 8: "ELEC", 9: "HYD", 10: "FUEL", 11: "APU", 12: "COND", 13: "DOOR",
  14: "WHEEL", 15: "F_CTL", 17: "CLR_L", 19: "STS", 22: "CLR_R" };

// The FCU: its keys by number, and the lamp on each button that has one.
const FCU_LAMP_OF = { 2: "LOC", 4: "AP1", 5: "AP2", 6: "ATHR", 7: "EXPED", 9: "APPR",
  33: "L_FD", 34: "L_LS", 35: "L_CSTR", 36: "L_WPT", 37: "L_VORD", 38: "L_NDB", 39: "L_ARPT",
  65: "R_FD", 66: "R_LS", 67: "R_CSTR", 68: "R_WPT", 69: "R_VORD", 70: "R_NDB", 71: "R_ARPT" };

let facesBuilt = false;

/** Briefly mark a setting the faces sent you to. */
function flash(node) {
  if (!node) return;
  node.scrollIntoView({ block: "center", behavior: "smooth" });
  node.classList.add("flash");
  setTimeout(() => node.classList.remove("flash"), 1200);
}

/** Go to a key's keybind on the tab: its row if it has one, else choose it in "Add a keybind for". */
function deskGoTo(panel, key) {
  tab = "desk";
  const bound = (app?.settings?.desk?.[panel]?.keys || []).some(([k]) => String(k) === String(key));
  if (!bound) deskNew[panel] = String(key);
  draw();
  const pane = $("pane");
  flash(bound ? pane.querySelector(`[data-bind="${CSS.escape(`${panel}-${key}`)}"]`)
    : pane.querySelector(`[data-name="${CSS.escape(`${panel} new key`)}"]`)?.closest(".field"));
}

/** Go to one of the tab's settings by its data-name: a UFC window or a knob. */
function deskGoToField(name) {
  tab = "desk";
  draw();
  const target = $("pane").querySelector(`[data-name="${CSS.escape(name)}"]`);
  flash(target?.closest(".ufc-window") || target?.closest(".field") || target);
}

/** Go to an ECAM lamp's setting. */
function deskGoToLamp(id) {
  tab = "desk";
  draw();
  flash($("pane").querySelector(`[data-lamp="${CSS.escape(id)}"]`));
}

function buildDeskFaces() {
  const key = (panel, k, label, className = "") => el("button", {
    type: "button", className: `fkey ${className}`.trim(), data: { panel, key: String(k) },
    on: { click: () => deskGoTo(panel, k) },
  }, ...[label].flat());
  const knob = (id, title) => el("button", {
    type: "button", className: "fknob", data: { knob: id },
    on: { click: () => deskGoToField(`ufc_knob_${id}`) },
  }, el("span", { className: "dial" }), el("span", { className: "knob-name" }, title));
  const win = (k, cls) => el("button", {
    type: "button", className: `glass-window ${cls}`, data: { window: k },
    on: { click: () => deskGoToField(`ufc_${k}`) },
  }, el("span", { className: "glass-text" }, ""));

  // the MCDU: its screen between two columns of line select keys, its lamps, then the keys below
  const lsks = (side) => el("div", { className: "lsks" }, ...[1, 2, 3, 4, 5, 6].map((n) => key("mcdu", `LSK${n}${side}`, "", "lsk")));
  const lamps = (names, cls = "") => el("div", { className: `lamps ${cls}`.trim() }, ...names.map((n) => el("span", { className: "lamp", data: { lamp: n } }, n)));
  const grid = (rows, cls) => el("div", { className: cls }, ...rows.flat().map((k) => (k.startsWith("BLANK")
    ? key("mcdu", k, "", "blank") : key("mcdu", k, MCDU_LABEL[k] ?? k))));
  const mcdu = el("figure", { className: "face mcdu-face", id: "mcdu-face" },
    el("figcaption", {}, "MCDU"),
    el("div", { className: "mcdu-lamps" }, lamps(["FM1", "IND", "RDY", "STATUS", "FM2"])),
    el("div", { className: "mcdu-top" }, lsks("L"),
      el("div", { className: "mcdu-screen", id: "mcdu-screen", role: "img", ariaLabel: "What the MCDU's screen shows" }), lsks("R")),
    grid(MCDU_ROWS_FN, "mcdu-fn"),
    el("div", { className: "mcdu-lower" }, lamps(["FAIL", "FM"], "side"),
      el("div", { className: "mcdu-left" }, grid(MCDU_ARROWS, "mcdu-arrows"), grid(MCDU_DIGITS, "mcdu-digits")),
      grid(MCDU_ALPHA, "mcdu-alpha"), lamps(["MCDU", "MENU"], "side")));

  // the UFC, as on the F/A-18: I/P, ADF, volume and COMM 1 down the left; the scratchpad over the keypad, the option
  // buttons and windows beside them, and the function row under both; BRT, EMCON, volume and COMM 2 down the right
  const comm = (n, left, push, right) => el("div", { className: "comm" },
    el("span", { className: "knob-name" }, `COMM ${n}`), win(`comm${n}`, "comm-window"),
    el("div", { className: "comm-keys" }, key("ufc", push, "PUSH", "push"), key("ufc", left, "‹"), key("ufc", right, "›")));
  const pad = ([n, t, letter]) => key("ufc", n, letter ? [el("span", { className: "sub" }, letter), t] : t);
  const ufc = el("figure", { className: "face ufc-face", id: "ufc-face" },
    el("figcaption", {}, "UFC"),
    el("div", { className: "ufc-grid" },
      el("div", { className: "ufc-side" }, key("ufc", 1, "I/P", "ip"),
        el("div", { className: "adf" }, el("span", { className: "knob-name" }, "ADF"),
          el("div", { className: "positions" }, key("ufc", 39, "1"), key("ufc", 40, "OFF"), key("ufc", 41, "2"))),
        knob("comm1_vol", "VOL"), comm(1, 27, 29, 28)),
      el("div", { className: "ufc-centre" },
        win("scratchpad", "scratch"),
        el("div", { className: "ufc-keypad" }, ...UFC_KEYPAD.map(pad)),
        el("div", { className: "ufc-options" }, ...[1, 2, 3, 4, 5].map((i) => el("div", { className: "ufc-option" },
          key("ufc", 13 + i, "", "option"), win(`option${i}`, "option-window")))),
        el("div", { className: "ufc-functions" }, ...UFC_FUNCTIONS.map(([n, t]) => key("ufc", n, t)))),
      el("div", { className: "ufc-side" }, knob("ufc_brt", "BRT"), key("ufc", 19, "EM CON", "emcon"),
        knob("comm2_vol", "VOL"), comm(2, 30, 32, 31))));
  const hud = el("figure", { className: "face hud-face", id: "hud-face" },
    el("figcaption", {}, "HUD panel"),
    el("div", { className: "hud-parts" }, ...HUD_PARTS.map((p) => (p.knob ? knob(p.knob, p.title)
      : el("div", { className: "switch-group" }, el("span", { className: "knob-name" }, p.title || " "),
        el("div", { className: "positions" }, ...p.positions.map(([n, t]) => key("ufc", n, t))))))));
  // the ECAM: four rows of keys, the system keys with their lamp on top (click it to choose when it's lit)
  const ecamKey = ([n, label]) => {
    if (!n) return el("span", { className: "ecam-gap" });
    if (!label) return key("ecam", n, "", "blank");
    const lamp = ECAM_LAMPS[n];
    const k = key("ecam", n, lamp ? [el("span", {
      className: "ecam-lamp", data: { lamp }, title: "Click to choose when it's lit",
      on: { click: (ev) => { ev.stopPropagation(); deskGoToLamp(lamp); } },
    }), label] : label, n === 4 ? "emer" : "");
    return k;
  };
  // the FCU: its glass over four knobs (turn left, push, pull, turn right) and its buttons; each EFIS beside it
  const fkey = (n, label, cls = "") => {
    const lamp = FCU_LAMP_OF[n];
    return key("fcu", n, lamp ? [el("span", {
      className: "fcu-lamp", data: { lamp }, title: "Click to choose when it's lit",
      on: { click: (ev) => { ev.stopPropagation(); deskGoToLamp(lamp); } },
    }), label] : label, cls);
  };
  const fwin = (k, cls = "") => el("button", {
    type: "button", className: `glass-window fcu-window ${cls}`.trim(), data: { window: `fcu_${k}` },
    on: { click: () => deskGoToField(`fcu_${k}`) },
  }, el("span", { className: "glass-text" }, ""));
  const fknob = (title, [left, push, pull, right]) => el("div", { className: "fcu-knob" },
    el("span", { className: "knob-name" }, title),
    el("div", { className: "fcu-knob-keys" }, key("fcu", left, "\u2039"), key("fcu", push, "PUSH"), key("fcu", pull, "PULL"), key("fcu", right, "\u203a")));
  const fcuFace = el("figure", { className: "face fcu-face", id: "fcu-face" },
    el("figcaption", {}, "FCU"),
    el("div", { className: "fcu-glass" },
      el("label", {}, "SPD", fwin("spd")), el("label", {}, "HDG", fwin("hdg")),
      el("label", {}, "ALT", fwin("alt", "wide")), el("label", {}, "V/S", fwin("vs"))),
    el("div", { className: "fcu-controls" },
      el("div", { className: "fcu-col" }, fkey(1, "SPD MACH"), fknob("SPD", [10, 12, 13, 11]), fkey(2, "LOC")),
      el("div", { className: "fcu-col" }, fkey(3, "HDG V/S TRK FPA"), fknob("HDG", [14, 16, 17, 15]),
        el("div", { className: "fcu-row" }, fkey(4, "AP1"), fkey(5, "AP2")), fkey(6, "A/THR")),
      el("div", { className: "fcu-col" }, el("div", { className: "positions" }, key("fcu", 26, "100"), key("fcu", 27, "1000")),
        fknob("ALT", [18, 20, 21, 19]), fkey(7, "EXPED"), fkey(8, "METRIC ALT")),
      el("div", { className: "fcu-col" }, fknob("V/S", [22, 24, 25, 23]), fkey(9, "APPR"))));
  // an EFIS: base 32 (left) or 64 (right); the ADF/VOR switches run the other way on the right
  const efisFace = (side) => {
    const b = side ? 64 : 32;
    const sw = side ? [[b + 27, b + 26, b + 25], [b + 30, b + 29, b + 28]] : [[b + 25, b + 26, b + 27], [b + 28, b + 29, b + 30]];
    return el("figure", { className: "face efis-face", id: `efis-face-${side}` },
      el("figcaption", {}, side ? "EFIS (right)" : "EFIS (left)"),
      el("div", { className: "efis-top" }, fkey(b + 7, "ARPT"), fkey(b + 6, "NDB"), fkey(b + 5, "VOR.D"), fkey(b + 4, "WPT"), fkey(b + 3, "CSTR")),
      el("div", { className: "efis-mid" },
        el("div", { className: "switch-group" }, el("span", { className: "knob-name" }, "RANGE"),
          el("div", { className: "positions" }, ...[10, 20, 40, 80, 160, 320].map((r, i) => key("fcu", b + 19 + i, String(r))))),
        el("div", { className: "switch-group" }, el("span", { className: "knob-name" }, "MODE"),
          el("div", { className: "positions" }, ...["LS", "VOR", "NAV", "ARC", "PLAN"].map((m, i) => key("fcu", b + 14 + i, m))))),
      el("div", { className: "efis-mid" },
        ...[1, 2].map((n) => el("div", { className: "switch-group" }, el("span", { className: "knob-name" }, String(n)),
          el("div", { className: "positions" }, key("fcu", sw[n - 1][0], "ADF"), key("fcu", sw[n - 1][1], "OFF"), key("fcu", sw[n - 1][2], "VOR")))),
        el("div", { className: "efis-baro" }, fwin(side ? "baro_r" : "baro_l"),
          el("div", { className: "positions" }, key("fcu", b + 12, "inHg"), key("fcu", b + 13, "hPa")))),
      el("div", { className: "efis-mid" }, fknob("BARO", [b + 10, b + 8, b + 9, b + 11]),
        el("div", { className: "fcu-row" }, fkey(b + 2, "LS"), fkey(b + 1, "FD"))));
  };
  const ecamFace = el("figure", { className: "face ecam-face", id: "ecam-face" },
    el("figcaption", {}, "ECAM"),
    el("div", { className: "ecam-keys" }, ...ECAM_ROWS.flat().map(ecamKey)));
  $("desk-space").replaceChildren(
    el("p", { className: "hint" }, "Your MCDU, UFC, ECAM and FCU as they are now. Click a key to give it a keybind, a window or a lamp to choose what it shows, or a knob to give it a job."),
    el("div", { className: "faces" }, mcdu, el("div", { className: "faces-right" }, ufc, hud, ecamFace)),
    el("div", { className: "faces" }, efisFace(0), fcuFace, efisFace(1)));
  facesBuilt = true;
}

/** Bring the faces up to date with what the app says. */
function showDeskFaces() {
  const on = mode === "edit" && tab === "desk";
  document.body.classList.toggle("desk-view", on);
  $("desk-space").hidden = !on;
  if (!on) return;
  if (!facesBuilt) buildDeskFaces();
  const d = app?.settings?.desk;
  const m = d?.mcdu ?? {}, u = d?.ufc ?? {};
  const state = (face, used, connected) => {
    face.classList.toggle("off", !used || !connected);
    face.dataset.state = !d ? "" : !used ? "Not used" : connected ? "" : "Not connected";
  };
  state($("mcdu-face"), m.enabled, m.connected);
  state($("ufc-face"), u.enabled, u.connected);
  state($("hud-face"), u.enabled, u.connected);
  const ec = d?.ecam ?? {};
  state($("ecam-face"), ec.enabled, ec.connected);
  const fc = d?.fcu ?? {};
  const efisHere = fc.efis || [false, false];
  state($("fcu-face"), fc.enabled, fc.connected);
  for (const side of [0, 1]) state($(`efis-face-${side}`), fc.enabled, fc.connected && efisHere[side]);
  const fwins = new Map((fc.windows || []).map((w) => [`fcu_${w.key}`, w]));
  for (const node of $("desk-space").querySelectorAll(".fcu-window")) {
    const w = fwins.get(node.dataset.window);
    const text = w ? (w.dot ? `${w.shows.slice(0, 1)}.${w.shows.slice(1)}` : w.shows) : "";
    node.querySelector(".glass-text").textContent = text;
    node.title = w ? `${w.title}. Click to choose what it shows.` : "";
  }
  const flamps = new Map((fc.lamps || []).map((l) => [l.key, l]));
  for (const node of $("desk-space").querySelectorAll(".fcu-lamp")) {
    const l = flamps.get(node.dataset.lamp);
    node.classList.toggle("lit", Boolean(l?.on));
    node.title = l ? `Lamp: ${(d.fcu_lamp_choices || []).find(([k]) => k === l.choice)?.[1] ?? l.choice}. Click to change it.` : "";
  }
  const lampsOn = new Map((ec.lamps || []).map((l) => [l.key, l]));
  for (const node of $("ecam-face").querySelectorAll(".ecam-lamp")) {
    const l = lampsOn.get(node.dataset.lamp);
    node.classList.toggle("lit", Boolean(l?.on));
    node.title = l ? `Lamp: ${(d.ecam_choices || []).find(([k]) => k === l.choice)?.[1] ?? l.choice}. Click to change it.` : "";
  }
  // the screen: each row in runs of one color and size
  const rows = m.screen || [];
  $("mcdu-screen").replaceChildren(...Array.from({ length: 14 }, (_, r) => {
    const [text = "", colors = "", small = ""] = rows[r] || [];
    const line = el("div", { className: "row" });
    for (let i = 0; i < 24;) {
      let j = i + 1;
      while (j < 24 && colors[j] === colors[i] && small[j] === small[i]) j += 1;
      const run = el("span", { className: small[i] === "1" ? "small" : "" }, text.slice(i, j).padEnd(j - i, " "));
      run.style.color = MCDU_COLORS[colors[i]] || MCDU_COLORS.w;
      line.append(run);
      i = j;
    }
    return line;
  }));
  for (const lamp of $("mcdu-face").querySelectorAll(".lamp")) lamp.classList.toggle("lit", (m.lit || []).includes(lamp.dataset.lamp));
  // keys: which have a keybind, and the last one pressed
  const bound = { mcdu: new Map((m.keys || []).map(([k, , pretty]) => [String(k), pretty])),
    ufc: new Map((u.keys || []).map(([k, , pretty]) => [String(k), pretty])),
    ecam: new Map((ec.keys || []).map(([k, , pretty]) => [String(k), pretty])),
    fcu: new Map((fc.keys || []).map(([k, , pretty]) => [String(k), pretty])) };
  const last = { mcdu: m.last_key ?? null, ufc: u.last_button ?? null, ecam: ec.last_key ?? null, fcu: fc.last_key ?? null };
  const fcuNames = new Map((d?.fcu_keys || []).map(([n, label]) => [n, label]));
  const ecamNames = new Map((d?.ecam_keys || []).map(([n, , label]) => [n, label]));
  const ufcNames = new Map((d?.ufc_buttons || []).map(([n, t]) => [n, t]));
  for (const node of $("desk-space").querySelectorAll(".fkey")) {
    const { panel, key } = node.dataset;
    const keys = bound[panel].get(key);
    node.classList.toggle("own", Boolean(keys));
    node.classList.toggle("last", last[panel] !== null && String(last[panel]) === key);
    const name = panel === "mcdu" ? MCDU_LABEL[key] || key
      : panel === "ecam" ? `${ecamNames.get(key) ?? "Button"} (${key})`
      : panel === "fcu" ? `${fcuNames.get(key) ?? "Button"} (${key})` : ufcNames.get(key) ?? `Button ${key}`;
    const usual = panel === "mcdu" ? MCDU_USUAL[key] : null;
    const does = keys ? `sends ${keys}` : usual ? `${usual}, no keybind` : "no keybind";
    node.title = `${name}: ${does}. Click to ${keys ? "change it" : "give it one"}.`;
    node.setAttribute("aria-label", node.title);
  }
  // the UFC's glass, as its windows show it now
  const windows = new Map((u.windows || []).map((w) => [w.key, w]));
  for (const node of $("ufc-face").querySelectorAll(".glass-window")) {
    const w = windows.get(node.dataset.window);
    node.querySelector(".glass-text").textContent = w?.shows ?? "";
    node.classList.toggle("lit", Boolean(w?.on));
    node.title = w ? `${w.title}. Click to choose what it shows.` : "";
    node.setAttribute("aria-label", node.title || "UFC window");
  }
  const jobs = new Map(d?.ufc_knob_jobs || []);
  const knobs = new Map((u.knobs || []).map(([id, title, job]) => [id, [title, job]]));
  for (const node of $("desk-space").querySelectorAll(".fknob")) {
    const [title, job] = knobs.get(node.dataset.knob) || [node.dataset.knob, "none"];
    node.classList.toggle("own", job !== "none");
    node.title = `${title}: ${(jobs.get(job) || job).toLowerCase()}. Click to change.`;
    node.setAttribute("aria-label", node.title);
  }
}

// ---- trying the buttons
function tryPane() {
  return [el("div", { className: "head" }, el("h2", {}, "Try the buttons")),
    el("p", {}, "Press or hold the buttons around the screen. The made-up ship reacts, so try GEAR or WPN."),
    el("p", { className: "tip" }, "This shows what the MFD would send. Nothing is really sent."),
    el("ol", { className: "sent", data: { name: "sent" } })];
}

function showSent() {
  const list = $("pane").querySelector('[data-name="sent"]');
  if (!list) return;
  shownSent = status.sent_count ?? 0;
  const sent = status.sent || [];
  list.replaceChildren(...(sent.length ? sent.map((s) => el("li", {}, el("strong", {}, s.name || keyTitle(s.button)),
    el("span", {}, s.what), el("div", {}, s.keys))) : [el("p", { className: "hint" }, "Nothing yet.")]));
}

// ---- starting ------------------------------------------------------------------------------
function buildTop() {
  $("undo").addEventListener("click", () => command("/api/undo"));
  $("redo").addEventListener("click", () => command("/api/redo"));
  $("discard").addEventListener("click", async () => {
    if (await command("/api/discard")) toast("Your changes were discarded.", ["Undo", () => command("/api/undo")]);
  });
  $("save").addEventListener("click", async () => { if (await command("/api/save")) toast("Saved."); });
  $("save-all").addEventListener("click", async () => {
    const count = now.library.filter((p) => p.unsaved).length;
    if (await command("/api/save-all")) toast(`Saved ${count} panel${count === 1 ? "" : "s"}.`);
  });
  $("on-mfd").addEventListener("click", () => post("/api/mfd/show", { on: status.mfd !== "showing" }).catch(report));
  // closing the page puts the MFD back to normal straight away (the editor notices by itself if this doesn't arrive)
  window.addEventListener("pagehide", () => {
    if (status.mfd !== "showing") return;
    fetch("/api/mfd/show", {
      method: "POST", keepalive: true, body: JSON.stringify({ on: false }),
      headers: { "X-Editor-Key": KEY, "Content-Type": "application/json" },
    }).catch(() => {});
  });
  $("setup").addEventListener("click", () => {
    if (mode === "try") setMode("edit");
    tab = "settings";
    draw();
    $("pane").scrollTop = 0;
  });
  $("mode-edit").addEventListener("click", () => setMode("edit"));
  $("mode-try").addEventListener("click", () => setMode("try"));
  for (const node of $("tabs").children) {
    node.addEventListener("click", () => {
      stopRecording?.();
      tab = node.dataset.tab;
      draw();
    });
  }
  $("tabs").addEventListener("keydown", (e) => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    if (!step) return;
    const all = [...$("tabs").children];
    const next = all[(all.findIndex((n) => n.dataset.tab === tab) + step + all.length) % all.length];
    next.click();
    next.focus();
  });
  window.addEventListener("keydown", (e) => {
    if (!e.ctrlKey || e.altKey || e.metaKey) return;
    const key = e.key.toLowerCase();
    const typing = e.target.matches?.('textarea, input[type="text"]');
    if (key === "s") {
      e.preventDefault();
      if (!$("save").disabled) $("save").click();
    } else if (!typing && key === "z" && !e.shiftKey) {
      e.preventDefault();
      command("/api/undo");
    } else if (!typing && (key === "y" || (key === "z" && e.shiftKey))) {
      e.preventDefault();
      command("/api/redo");
    }
  });
}

async function start() {
  if (!KEY) {
    stopped("Open the editor from the MFD app's tray menu", "This page only works when the editor opens it.");
    return;
  }
  try {
    info = await get("/api/state");
  } catch (e) {
    if (e instanceof Refused && e.code === 403) stopped("Open the editor from the MFD app's tray menu", "This page is from an earlier time, or wasn't opened by the editor.");
    else $("stopped").hidden = false;
    return;
  }
  id = info.id;
  use(info);
  if (!panel.buttons[selected]) selected = Object.keys(panel.buttons)[0] || "1";
  buildMfd();
  buildSituations();
  buildTop();
  draw();
  if (info.message) toast(info.message);
  post("/api/mode", { mode }).catch(report);
  watch();
  followApp();
  setInterval(() => { if (document.hidden) get("/api/ping").catch(() => {}); }, 30000);
}

start();
