const assert = require("node:assert/strict");
const { posix } = require("node:path");
const { i18nMessages, readFrontend } = require("./frontend-source.cjs");

const catalogClick = "[data-catalog-model], [data-catalog-variant], [data-catalog-engine], [data-catalog-action]";
const small = "granite-97m-r2", large = "granite-311m-r2";
const variants = { [small]: ["quint8_avx2", "onnx/model_quint8_avx2.onnx"], [large]: ["quint8_avx2", "onnx/model_quint8_avx2.onnx"], m3: ["q4f16", "onnx/model_q4f16.onnx"] };
const cancelButton = '[data-model="cancel"]';
const flush = () => new Promise(resolve => setImmediate(resolve));

class Element {
  nodes = new Map();
  handlers = new Map();
  attributes = new Map();
  children = [];
  dataset = {};
  open = false;
  isConnected = true;
  classList = { toggle() {}, add() {}, remove() {} };
  querySelector(selector) {
    if (!this.nodes.has(selector)) this.nodes.set(selector, new Element());
    return this.nodes.get(selector);
  }
  querySelectorAll(selector) { return this.lists?.[selector] || []; }
  set textContent(value) { this.text = value; this.children = []; }
  get textContent() { return this.children.length ? this.children.map(node => node.textContent).join("") : this.text; }
  replaceChildren(...nodes) { this.children = nodes; }
  setAttribute(name, value) { this.attributes.set(name, value); }
  addEventListener(name, handler) {
    const previous = this.handlers.get(name);
    this.handlers.set(name, event => { previous?.(event); return handler(event); });
  }
  emit(name, target = this) { return this.handlers.get(name)({ target, currentTarget: target, preventDefault() {}, stopPropagation() {} }); }
  closest() { return null; }
  focus() {}
  cloneNode() { return new Element(); }
  remove() { this.isConnected = false; }
  showModal() { this.open = true; }
  close() { this.open = false; this.emit("close"); }
}

function frontend(globals) {
  const cache = new Map(Object.entries({
    "pages/overview.js": { heading: () => "", phase: value => value || "" },
    "pages/recall.js": { recallChecks: () => () => {} },
    "ui/i18n.js": { t: value => value },
  }));
  function load(file) {
    if (cache.has(file)) return cache.get(file);
    const imports = {}, exports = [];
    const loadRelative = path => load(posix.normalize(posix.join(posix.dirname(file), path)));
    const source = readFrontend(file)
      .replace(/^import \{([^}]+)\} from "([^"]+)";\r?\n/gm, (_, names, path) => {
        const dependency = loadRelative(path);
        for (const name of names.split(",").map(name => name.trim()).filter(Boolean)) {
          assert.ok(Object.hasOwn(dependency, name), `Missing ${name} from ${path}`);
          imports[name] = dependency[name];
        }
        return "";
      })
      .replace(/^export \{([^}]+)\} from "([^"]+)";\r?\n/gm, (_, names, path) => {
        const dependency = loadRelative(path);
        for (const name of names.split(",").map(name => name.trim())) {
          imports[name] = dependency[name];
          exports.push(name);
        }
        return "";
      })
      .replace(/^export (?=(?:async )?(?:function|const|class) ([$\w]+))/gm, (_, name) => {
        exports.push(name);
        return "";
      });
    const scope = { i18nMessages, ...globals, ...imports };
    const module = new Function(...Object.keys(scope), `${source}\nreturn {${exports.join(",")}};`)(...Object.values(scope));
    cache.set(file, module);
    return module;
  }
  return load;
}

function fixture({ model = large, managed = true, installed = false, active = null, rebuild, profile = {}, switchReceipt } = {}) {
  const document = new Element(), dialogs = [], streams = [], requests = [], switches = [], patches = [], intervals = new Map();
  const timers = new Map(), clipboard = [];
  const [variant, filename] = variants[model] || ["quantized", "onnx/model_quantized.onnx"];
  const engineState = { model: "quantized", engine: "cpu" };
  const storage = new Map([["respire-model", model]]);
  const ctx = { desktop: { connected: true, platform: "windows", preferences: { modelMirror: "auto" }, task: {},
    health: { instance_id: "fixture", account_id: "account", generation: 1, inference: { phase: "idle" }, capabilities: ["sse.operations.v1"] } },
  status: { summary: {} },
  async savePreferences(patch) { patches.push(patch); Object.assign(this.desktop.preferences, patch); },
  async refresh() { this.refreshes = (this.refreshes || 0) + 1; page?.update(); } };
  let snapshot = { id: "download", busy: true, stage: `Downloading ${filename}`, done: 4096, total: 10240 };
  let runtime = { operation_id: "download", kind: "model_download", message: "Downloading model assets", state: "running", progress_percent: 40 };
  let job = rebuild;
  let page, sequence = 0, probeRuns = 0;
  const globals = {
    document, ctx, CSS: { escape: value => value },
    FormData: class { *[Symbol.iterator]() {} },
    navigator: { clipboard: { async writeText(text) { clipboard.push(text); } } },
    localStorage: { getItem: key => storage.get(key), setItem: (key, value) => storage.set(key, value) },
    CustomEvent: class { constructor(type, { detail }) { Object.assign(this, { type, detail }); } },
    setInterval: (callback, ms) => { intervals.set(++sequence, { callback, ms }); return sequence; },
    clearInterval: id => intervals.delete(id),
    setTimeout: (callback, ms) => { timers.set(++sequence, { callback, ms }); return sequence; },
    clearTimeout: id => timers.delete(id),
    EventSource: class {
      constructor(url) { this.url = url; this.handlers = new Map(); streams.push(this); }
      addEventListener(name, handler) { this.handlers.set(name, handler); }
      close() { this.closed = true; }
      frame(event, data) { this.handlers.get(event)({ data: JSON.stringify({ event, data }) }); }
    },
    fetch: async (url, options) => {
      const command = JSON.parse(options?.body || "null");
      const path = new URL(url, "http://fixture").pathname;
      requests.push({ path, url, command, method: options?.method });
      let result;
      const buildVariants = (id) => {
        const names = id.startsWith("granite-") ? ["quint8_avx2", "standard"] :
          ["quantized", "fp16", "int8", "uint8", "q4", "q4f16", "bnb4", "fp32"];
        return { model: id, tokenizer_installed: id === model && installed,
          variants: names.map(name => ({ name, path: `onnx/${["standard", "fp32"].includes(name) ? "model" : `model_${name}`}.onnx`,
            installed: id === model && installed && name === variant, size: 10240 })) };
      };
      switch (path) {
        case "/api/operations": result = job ? [job] : []; break;
        case "/api/operation": result = job; break;
        case "/api/operation-ack": result = true; break;
        case "/api/model-variants": {
          result = buildVariants(new URL(url, "http://fixture").searchParams.get("model"));
          break;
        }
        case "/api/models-vm":
          result = {
            scope: "fixture/account/1", probed: [],
            inventories: Object.fromEntries(["granite-311m-r2", "granite-97m-r2", "m3", "bge-base-zh-v1.5"].map(id => [id, buildVariants(id)])),
            inventoryErrors: {}, operations: job ? [job] : [],
            profileState: { catalog: { summary: { active } }, progress: { summary: {
              operation: ctx.status.summary.model_operation || { active: false }, switch: { state: "ready" }, ...profile,
            } } },
            agentConfig: { summary: {} }, legacyEngine: { summary: engineState }, classificationConfig: { summary: {} },
          };
          break;
        case "/api/model-profile-state": result = { catalog: { summary: { active } }, progress: { summary: {
          operation: ctx.status.summary.model_operation || { active: false }, switch: { state: "ready" }, ...profile,
        } } }; break;
        case "/api/model-download":
          assert.equal(command.model, model);
          assert.ok([variant, "quantized"].includes(command.variant));
          result = { id: "download", runtime: managed, stream: managed };
          break;
        case "/api/model-probe":
          result = { ok: ++probeRuns === 1, os: "windows", arch: "amd64", client_version: "fixture-client",
            diagnostics: { runtime_version: "fixture-runtime", weights_path: filename, inference_ms: 7, dimensions: 768,
              vector_norm: 1, execution_provider: "CPUExecutionProvider", error: probeRuns > 1 ? "Provider error" : null } };
          break;
        case "/api/model-delete": installed = false; result = { status: "deleted" }; break;
        case "/api/open-model-dir": result = "Opened"; break;
        case "/api/model-download-cancel": break;
        case "/api/task": result = snapshot; break;
        case "/api/runtime-operation": result = runtime; break;
        case "/api/model-switch":
          switches.push(command);
          active = command;
          result = switchReceipt ? await switchReceipt : { operation_id: "switch", stream: true };
          break;
        case "/api/execute": {
          if (command.name === "model_cancel") {
            assert.equal(command.args.id, job.id);
            job = { ...job, state: "failed", error: "Rebuild cancelled" };
            ctx.status = { summary: { indexed_count: 4, local_alive: 10 } };
          }
          result = { ...command, state: "done", envelope: { summary: command.name === "model_engine" ? engineState : {} } };
          break;
        }
        default: assert.fail(`Unexpected endpoint ${url}`);
      }
      return Response.json({ ok: true, result });
    },
  };
  document.createElement = tag => {
    const node = new Element();
    if (tag === "dialog") dialogs.push(node);
    return node;
  };
  document.body = { append() {} };
  document.dispatchEvent = event => document.handlers.get(event.type)?.(event);
  const load = frontend(globals);
  const client = readFrontend("client.js");
  const listener = client.slice(client.indexOf('document.addEventListener("respire-runtime-progress"'), client.indexOf("let translationScheduled"));
  const poll = client.slice(client.indexOf("export function pollIntervalMs"), client.indexOf("let pollTimer"));
  const pollIntervalMs = new Function("document", "ctx", "view", `${listener}\n${poll.replace("export ", "")}\nreturn pollIntervalMs;`)(
    document, ctx, { update: () => page?.update() },
  );
  const core = load("ui/core.js"), kit = load("pages/model-kit.js");
  ctx.modelInventory = kit.createModelInventory(() => ctx.desktop);
  let root, live, cancel;
  return {
    ctx, dialogs, streams, requests, switches, patches, document, core, kit, intervals, pollIntervalMs, load, clipboard,
    get root() { return root; }, get live() { return live; }, get cancel() { return cancel; },
    mount() {
      page?.dispose();
      root = new Element();
      live = root.querySelector("[data-live]");
      cancel = live.querySelector(cancelButton);
      cancel.dataset.model = "cancel";
      root.lists = { [cancelButton]: [cancel] };
      page = load("pages/models.js").models(root, ctx);
      return flush();
    },
    click(selector, node = root.querySelector(selector)) {
      root.emit("click", { closest: candidate => candidate === selector ? node : null });
      return flush();
    },
    pick(dataset) { return this.click(catalogClick, { dataset }); },
    dialogClick(name) {
      const dialog = dialogs.at(-1), button = dialog.querySelector(`[data-dl="${name}"]`);
      button.dataset.dl = name;
      dialog.emit("click", { closest: () => button });
      return flush();
    },
    task(state = "running", file = filename) {
      if (state === "completed") installed = true;
      snapshot = { ...snapshot, busy: state === "running", stage: state === "completed" ? i18nMessages.mc0b3fbff51ccc40b : `Downloading ${file}` };
      ctx.desktop.task = snapshot;
      streams.find(stream => stream.url.startsWith("/api/task-events"))?.onmessage({ data: JSON.stringify(snapshot) });
      page?.update();
    },
    frame(state = "running", deliver = true) {
      if (state === "completed") installed = true;
      runtime = { ...runtime, state };
      if (deliver) streams[0].frame(state === "running" ? "progress" : state, runtime);
    },
    async tick(ms) {
      const match = [...timers].find(([, entry]) => entry.ms === ms);
      assert.ok(match, `No ${ms} ms timer`);
      const [id, { callback }] = match;
      timers.delete(id);
      callback();
      await flush();
    },
    completeSwitch() {
      streams.find(stream => stream.url.endsWith("=switch")).frame("completed",
        { operation_id: "switch", kind: "model_switch", state: "completed", progress_percent: 100 });
      return flush();
    },
  };
}

module.exports = { Element, fixture, flush, frontend, large, small, variants };
