const { test } = require("node:test");
const assert = require("node:assert/strict");
const { readFrontend, i18nMessages } = require("./frontend-source.cjs");

function fixture({ replies = [] } = {}) {
  const streams = [], events = [], requests = [], timers = [];
  class EventSource {
    constructor(url) { this.url = url; this.handlers = new Map(); streams.push(this); }
    addEventListener(name, handler) { this.handlers.set(name, handler); }
    close() { this.closed = true; }
    frame(name, state = name, id = "op", progress = {}) {
      this.handlers.get(name)({ data: JSON.stringify({ event: name, data: {
        operation_id: id, state, progress_percent: 40, message: "Working",
        ...(name === "failed" ? { error: { detail: "Download checksum failed" } } : {}),
        ...progress,
      } }) });
    }
  }
  const core = readFrontend("ui/core.js").replace(/^export /gm, "");
  const helpers = new Function("document", "CustomEvent", "EventSource", "fetch", "setTimeout",
    core + "\nreturn {watchRuntimeOperation, cancelRuntimeOperation, observeRuntimeSwitch, currentRuntimeSwitch};")(
    { dispatchEvent(event) { events.push(event); } },
    class { constructor(type, init) { this.type = type; this.detail = init.detail; } }, EventSource,
    async (url, options) => { requests.push({ url, options }); return Response.json(replies.shift()); },
    (fn, ms) => { timers.push(ms); queueMicrotask(fn); },
  );
  return { ...helpers, streams, events, requests, timers };
}

test("Runtime SSE delivers progress and completion without state or snapshot polling", async () => {
  const f = fixture(), progress = [];
  const watch = f.watchRuntimeOperation({ operation_id: "op", stream: true }, data => progress.push(data));
  const [source] = f.streams;
  assert.equal(source.url, "/api/runtime-operation-events?id=op");
  source.frame("progress", "running");
  assert.equal(progress[0].progress_percent, 40);
  source.frame("completed");
  assert.equal((await watch.done).state, "completed");
  assert.equal(source.closed, true);
  assert.equal(f.requests.length, 0);
  assert.deepEqual(f.timers, []);
  assert.deepEqual(f.events.map(event => event.type), ["respire-runtime-progress", "respire-runtime-progress", "respire-operation"]);
});

for (const terminal of ["failed", "cancelled"]) {
  test(`Runtime ${terminal} is exposed without inventing success`, async () => {
    const f = fixture();
    const watch = f.watchRuntimeOperation({ operation_id: "op", stream: true });
    f.streams[0].frame(terminal);
    await assert.rejects(watch.done, terminal === "failed" ? /Download checksum failed/ : { cancelled: true });
    assert.equal(f.streams[0].closed, true);
    assert.equal(f.requests.length, 0);
  });
}

test("SSE transport failure is explicit and never starts a hidden poller", async () => {
  const f = fixture();
  const watch = f.watchRuntimeOperation({ operation_id: "op", stream: true });
  f.streams[0].onerror();
  await assert.rejects(watch.done, /stream disconnected/);
  assert.equal(f.streams[0].closed, true);
  assert.deepEqual(f.timers, []);
  assert.equal(f.requests.length, 0);
});

test("wrong SSE operation identity is rejected", async () => {
  const f = fixture();
  const watch = f.watchRuntimeOperation({ operation_id: "op", stream: true });
  f.streams[0].frame("completed", "completed", "other");
  await assert.rejects(watch.done, /Invalid Runtime operation/);
});

test("snapshot-only Runtime uses operation snapshots", async () => {
  const f = fixture({ replies: [
    { ok: true, result: { operation_id: "op", state: "running" } },
    { ok: true, result: { operation_id: "op", state: "completed" } },
  ] });
  assert.equal((await f.watchRuntimeOperation({ operation_id: "op", stream: false }).done).state, "completed");
  assert.equal(f.streams.length, 0);
  assert.deepEqual(f.requests.map(request => request.url), ["/api/runtime-operation?id=op", "/api/runtime-operation?id=op"]);
  assert.deepEqual(f.timers, [1000]);
});

test("cancellation sends DELETE through the desktop boundary", async () => {
  const f = fixture({ replies: [{ ok: true, result: { state: "cancelled" } }] });
  await f.cancelRuntimeOperation("operation/a");
  assert.deepEqual(f.requests, [{ url: "/api/runtime-operation?id=operation%2Fa", options: {
    method: "DELETE", headers: { "X-Respire-Client": "1" },
  } }]);
});

test("profile switch waits on Runtime SSE instead of configuring or polling", async () => {
  const f = fixture();
  const source = readFrontend("pages/model-kit.js");
  const body = source.slice(source.indexOf("export async function submitProfileSwitch("), source.indexOf("// profileStateSettled"));
  const calls = [];
  const submit = new Function("api", "observeRuntimeSwitch", "operationID", body.replace(/^export /gm, "") + "\nreturn submitProfileSwitch;")(
    async (path, body) => { calls.push({ path, body }); return { operation_id: "op", stream: true }; }, f.observeRuntimeSwitch, runtimeModelKit().operationID,
  );
  const pending = submit("m3", "cpu", "quantized");
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls.length, 1);
  assert.equal(calls[0].path, "model-switch");
  f.streams[0].frame("completed");
  assert.equal((await pending).settled, true);
  assert.deepEqual(f.timers, []);
});

test("legacy profile switch returns its receipt for existing progress fallback", async () => {
  const source = readFrontend("pages/model-kit.js");
  const body = source.slice(source.indexOf("export async function submitProfileSwitch("), source.indexOf("// profileStateSettled"));
  let receipt = { id: "legacy" };
  const submit = new Function("api", "observeRuntimeSwitch", "operationID", body.replace(/^export /gm, "") + "\nreturn submitProfileSwitch;")(
    async () => receipt, () => { throw Error("legacy Runtime must not use operation SSE"); }, runtimeModelKit().operationID,
  );
  assert.deepEqual(await submit("model", "gpu", "fp16"), receipt);
  receipt = {};
  await assert.rejects(submit("model", "gpu", "fp16"), /operation ID/);
});

test("a remounted model page reuses the pending stream and its terminal receipt", async () => {
  const f = fixture();
  const receipt = { operation_id: "op", stream: true };
  const original = f.observeRuntimeSwitch(receipt, { model: "m3", engine: "cpu", variant: "quantized" });
  f.streams[0].frame("progress", "running");
  assert.equal(f.currentRuntimeSwitch().progress.progress_percent, 40);
  const resumed = f.observeRuntimeSwitch(receipt, { model: "m3" });
  assert.equal(original, resumed);
  assert.equal(f.streams.length, 1);
  f.streams[0].frame("completed");
  assert.equal((await resumed).state, "completed");
  assert.equal(f.currentRuntimeSwitch(), null);
});

function loadFunctions(file, dependencies, exports) {
  const source = readFrontend(file).replace(/^(?:import [\s\S]*?|export \{[^\n]*\} from [^\n]*);\r?\n/gm, "").replace(/^export /gm, "");
  return new Function(...Object.keys(dependencies), `${source}\nreturn {${exports}};`)(...Object.values(dependencies));
}

function runtimeModelKit() {
  return loadFunctions("pages/model-kit.js", { i18nMessages },
    "readProfileState, profileStateSettled, sameOperation, operationID, MODEL_CARDS, isForegroundOperation, isShadowPhase, isSwitchPhase, formatModelCombo, variantFilename");
}

function modelControls(f) {
  const { $, h, bytes, number } = loadFunctions("ui/core.js", {}, "$, h, bytes, number");
  const kit = runtimeModelKit();
  const { statusProgress, progressParts } = loadFunctions("pages/models-status.js", { h, number }, "statusProgress, progressParts");
  const { activeDownloadSession } = loadFunctions("pages/model-download-modal.js", {}, "activeDownloadSession");
  return loadFunctions("pages/models-view.js", { i18nMessages, $, h, bytes, number, ...kit, statusProgress, progressParts,
    activeDownloadSession, currentRuntimeSwitch: f.currentRuntimeSwitch, phase: value => value },
  "liveModelOperation, modelOperationProgress, syncModelCancel, cancellableModelID, nextSwitchStallState, switchStep, modelTaskState");
}

test("latency uses Runtime queue and execution timings with a flat empty baseline", () => {
  const { rpcLatency } = loadFunctions("pages/models-status.js", {}, "rpcLatency");
  assert.deepEqual(rpcLatency([]), { latest: undefined, average: undefined, points: "1,23.00 99,23.00" });
  const timings = rpcLatency([[250, 750], null, [1000, 2000]]);
  assert.equal(timings.latest, 3);
  assert.equal(timings.average, 2);
  assert.equal(timings.points, "1.00,15.67 99.00,1.00");
});

test("switch settlement requires the submitted operation identity", () => {
  const verdict = (record, expectedId) => runtimeModelKit().profileStateSettled(
    { progress: { summary: { switch: record } } }, expectedId);
  for (const id of ["previous", "", " ", undefined, 1]) {
    assert.equal(verdict({ id, state: "failed" }, "retry").settled, false);
  }
  assert.equal(verdict({ id: "retry", state: "failed" }).settled, false);
  assert.deepEqual(verdict({ operation_id: "retry", state: "failed" }, "retry"), { settled: true, failed: true });
  assert.deepEqual(verdict({ id: "retry", state: "ready" }, "retry"), { settled: true, failed: false });
});

test("switch targets come from a single matching record, and asset verify is a download", async () => {
  const f = fixture();
  const { liveModelOperation, modelTaskState } = modelControls(f);
  const operation = { id: "retry", active: true, phase: "switch-index", item: "granite-311m-r2" };
  const selection = { model: "granite-97m-r2", variant: "stale-variant", engine: "gpu" };
  const render = fields => liveModelOperation({ profileState: { progress: { summary: {
    operation, pending_selection: selection, ...fields,
  } } } }, {});
  const target = op => [op.targetModel, op.targetVariant, op.targetEngine];
  assert.deepEqual(target(render({ pending_task: { id: "previous" } })), [operation.item, undefined, undefined]);
  assert.deepEqual(target(render({ switch: { id: operation.id, state: "pending", target: operation.item },
    pending_task: { id: operation.id } })), [operation.item, undefined, undefined]);
  assert.deepEqual(target(render({ pending_task: { operation_id: operation.id } })), Object.values(selection));
  assert.deepEqual(target(render({})), Object.values(selection));
  assert.deepEqual(target(render({ switch: { operation_id: "previous", state: "failed" } })),
    [operation.item, undefined, undefined]);
  const observing = f.observeRuntimeSwitch({ operation_id: operation.id, stream: true }, { model: operation.item });
  assert.deepEqual(target(render({ pending_task: { id: operation.id } })), [operation.item, undefined, undefined]);
  f.streams[0].frame("completed", "completed", operation.id);
  await observing;
  for (const item of ["model_quantized.onnx", operation.item]) {
    const verify = render({ operation: { ...operation, phase: "verify", item } });
    assert.deepEqual(target(verify), [undefined, undefined, undefined]);
    assert.equal(modelTaskState({ op: verify, index: {}, view: {}, model: {} }).kind, "download");
  }
});

test("switch phases take precedence over SSE percentages", () => {
  const { switchStep } = modelControls(fixture());
  assert.deepEqual(["switch-verify", "switch-load", "switch-index", "switch-diary", "switch-commit"].map(phase =>
    switchStep({ phase, progress_percent: 90 })), [0, 1, 2, 2, 3]);
  assert.deepEqual([5, 15, 20, 80].map(progress_percent => switchStep({ phase: "running", progress_percent })), [0, 1, 2, 3]);
});

test("SSE diary counts stay indeterminate until the final count and reset the stall timer", async () => {
  const f = fixture();
  const { liveModelOperation, modelOperationProgress, nextSwitchStallState, switchStep } = modelControls(f);
  const done = f.observeRuntimeSwitch({ operation_id: "op", stream: true }, { model: "m3" });
  const [source] = f.streams;
  const ctx = { status: { summary: {} } };
  const client = readFrontend("client.js");
  const listener = client.match(/document\.addEventListener\("respire-runtime-progress", ([\s\S]*?)\r?\n\}\);/)[1] + "\n}";
  let updates = 0;
  const view = { update() { updates += 1; } };
  const render = new Function("ctx", "view", "return (" + listener + ");")(ctx, view);
  let stall = { key: "", ticks: 0 };
  for (const [count, total, progress_percent, message] of [
    [0, undefined, 80, "Preparing diary fragments"],
    [1, undefined, 80, "Another wording, independent of counts"],
    [2, undefined, 80, "Still working on the diary"],
    [2, 2, 99, "Diary is ready"],
  ]) {
    const diary = { phase: "switch-diary", done: count, ...(total !== undefined ? { total } : {}) };
    assert.equal(switchStep({ ...diary, progress_percent }), 2);
    source.frame("progress", "running", "op", { kind: "model_switch", ...diary, progress_percent, message });
    if (count === 0) ctx.status.summary.model_operation = { id: "previous", active: true, ...diary, total: 2 };
    const previousUpdates = updates;
    render(f.events.at(-1));
    assert.equal(updates, previousUpdates + 1);
    const snapshot = ctx.status.summary.model_operation;
    assert.deepEqual(snapshot, { id: "op", kind: "model_switch", active: true, progress_percent, ...diary });
    const op = liveModelOperation({}, {});
    assert.equal(switchStep(op), 2);
    assert.equal(op.phase, diary.phase);
    assert.equal(op.done, count);
    assert.equal(op.total, total);
    assert.equal(op.progress_percent, progress_percent);
    for (const displayed of [op, snapshot]) {
      const html = modelOperationProgress(displayed);
      if (total == null) {
        assert.match(html, new RegExp("<span>" + count + "</span>"));
        assert.match(html, /<progress><\/progress>/);
        assert.doesNotMatch(html, /\d+\s*\/\s*\d+|80%/);
      } else {
        assert.match(html, /<span>2 \/ 2 \(100%\)<\/span>/);
        assert.match(html, /<progress value="2" max="2"><\/progress>/);
      }
    }
    stall = nextSwitchStallState(stall.key, 600, op);
    assert.equal(stall.ticks, 0);
    assert.equal(stall.expired, false);
  }
  const measured = ctx.status.summary.model_operation;
  assert.deepEqual([measured.done, measured.total], [2, 2]);
  const newPass = { kind: "model_switch", phase: "switch-diary", done: 0, progress_percent: 80 };
  source.frame("progress", "running", measured.id, newPass);
  const previousUpdates = updates;
  render(f.events.at(-1));
  assert.equal(updates, previousUpdates + 1);
  assert.deepEqual(ctx.status.summary.model_operation,
    { id: measured.id, active: true, ...newPass });
  const profileState = { progress: { summary: { operation: { ...measured, phase: "switch-index" } } } };
  for (const status of [ctx.status, { summary: { model_operation: measured } }]) {
    const op = liveModelOperation({ profileState }, status);
    assert.deepEqual([op.id, op.phase, op.done, op.total], [measured.id, "switch-diary", 0, undefined]);
  }
  for (const terminal of ["completed", "failed", "cancelled"]) {
    render({ detail: { kind: "model_switch", operation_id: "op", state: terminal } });
    const status = ctx.status.summary.model_operation;
    assert.equal(status.active, false);
    for (const field of ["phase", "done", "total"]) assert.equal(Object.hasOwn(status, field), false);
  }
  source.frame("completed");
  await done;
});

test("empty diary counts render a percentage bar with a nonzero maximum", () => {
  const { h, number } = loadFunctions("ui/core.js", {}, "h, number");
  const { statusProgress } = loadFunctions("pages/models-status.js", { h, number }, "statusProgress");
  const { modelOperationProgress, modelTaskState } = modelControls(fixture());
  for (const percent of [undefined, 0, 42, 99]) {
    const op = { active: true, phase: "switch-diary", done: 0, total: 0, progress_percent: percent };
    const task = modelTaskState({ op, view: {}, index: {} });
    assert.equal(task.kind, "switch");
    for (const html of [statusProgress("Diary", 0, 0, { percent }), task.markup, modelOperationProgress(op)]) {
      assert.match(html, /0 \/ 0 \(0%\)/);
      assert.match(html, /value="0" max="100"/);
      assert.doesNotMatch(html, /NaN|max="0"/);
    }
  }
});

test("SSE model switch snapshots omit absent fields and keep zero progress", () => {
  const ctx = { status: { summary: {} } };
  const listener = readFrontend("client.js").match(/document\.addEventListener\("respire-runtime-progress", ([\s\S]*?)\r?\n\}\);/)[1] + "\n}";
  const render = new Function("ctx", "view", "return (" + listener + ");")(ctx, {});
  const base = { kind: "model_switch", operation_id: "op" };
  const snapshot = { kind: base.kind, id: base.operation_id };
  const progress = { phase: "switch-diary", done: 0, total: 0, progress_percent: 0 };
  for (const [state, fields, expected] of [
    ["running", {}, { active: true }],
    ["running", progress, { active: true, ...progress }],
    ["completed", progress, { active: false, progress_percent: 0 }],
  ]) {
    render({ detail: { ...base, state, ...fields } });
    assert.deepEqual(ctx.status.summary.model_operation, { ...snapshot, ...expected });
  }
});

test("old Runtime message-only progress stays a percentage-only switch in new Client2", async () => {
  const f = fixture();
  const { liveModelOperation, modelTaskState } = modelControls(f);
  const ctx = { status: { summary: {} } };
  const client = readFrontend("client.js");
  const listener = client.match(/document\.addEventListener\("respire-runtime-progress", ([\s\S]*?)\r?\n\}\);/)[1] + "\n}";
  const render = new Function("ctx", "view", "return (" + listener + ");")(ctx, {});
  const payload = { kind: "model_switch", operation_id: "op", state: "running", progress_percent: 42,
    message: "switch-diary: 999/999" };
  render({ detail: payload });
  const snapshot = ctx.status.summary.model_operation;
  assert.equal(snapshot.kind, "model_switch");
  assert.equal(Object.hasOwn(snapshot, "phase"), false);
  const done = f.observeRuntimeSwitch({ operation_id: "op", stream: true });
  const [source] = f.streams;
  source.frame("progress", payload.state, payload.operation_id, payload);
  const op = liveModelOperation({}, ctx.status);
  assert.equal(op.kind, "model_switch");
  assert.equal(op.phase, undefined);
  assert.equal(op.done, undefined);
  assert.equal(op.total, undefined);
  const task = modelTaskState({ op, view: {}, index: {} });
  assert.equal(task.kind, "switch");
  assert.match(task.markup, /42%/);
  assert.doesNotMatch(task.markup, /999/);
  source.frame("completed");
  await done;
});

test("advancing switch progress keeps the poll alive beyond 600 ticks", () => {
  const { nextSwitchStallState } = modelControls(fixture());
  let state = { key: "", ticks: 0 };
  const op = { id: "switch", active: true, phase: "switch-index", done: 0 };
  for (let tick = 0; tick < 1200; tick += 1) {
    if (tick === 600) op.done += 1;
    state = nextSwitchStallState(state.key, state.ticks, op);
    assert.equal(state.expired, false);
  }
  op.phase = "switch-diary";
  state = nextSwitchStallState(state.key, state.ticks, op);
  assert.equal(state.ticks, 0);
  assert.equal(state.expired, false);
});

test("unchanged switch progress expires at idle tick 601", () => {
  const { nextSwitchStallState } = modelControls(fixture());
  const op = { id: "switch", active: true, phase: "switch-index", done: 4, elapsed: 0 };
  let state = nextSwitchStallState("", 0, op);
  for (let tick = 1; tick <= 600; tick += 1) {
    op.elapsed += 3;
    state = nextSwitchStallState(state.key, state.ticks, op);
    assert.equal(state.expired, false);
  }
  state = nextSwitchStallState(state.key, state.ticks, op);
  assert.deepEqual(state, { key: "switch|switch-index|4||", ticks: 601, expired: true });
});

test("model cancel button stays hidden until an active cancellable operation appears", () => {
  const { syncModelCancel } = modelControls(fixture());
  const button = { hidden: false, disabled: false };
  const root = { querySelector: () => button };
  syncModelCancel(root, {}, { active: false });
  assert.equal(button.hidden, true);
  assert.equal(button.disabled, true);
  syncModelCancel(root, {}, { active: true, id: "op-1", cancellable: true });
  assert.equal(button.hidden, false);
  assert.equal(button.disabled, false);
});

test("fresh switch profile renders indexed items and elapsed time over a stale status snapshot", () => {
  const { liveModelOperation, modelOperationProgress } = modelControls(fixture());
  const snapshot = { id: "switch", active: true, phase: "switch-load", done: 0 };
  const operation = { id: "switch", active: true, phase: "switch-index", item: "granite", done: 24, total: 80, elapsed: 7, elapsed_secs: 99 };
  const view = { profileState: { progress: { summary: { operation } } }, profileStatus: snapshot };
  const status = { summary: { model_operation: snapshot } };
  const html = modelOperationProgress(liveModelOperation(view, status));
  assert.match(html, /granite.*24 \/ 80 \(30%\).*<span>7 /);
  assert.doesNotMatch(html, /[KM]iB|99/);
  assert.match(modelOperationProgress({ ...operation, total: null }), /<span>24<\/span>/);
  assert.match(modelOperationProgress({ phase: "verify", done: 1024, total: 2048 }), /1\.0 KiB \/ 2\.0 KiB/);
  view.profileState.progress.summary.operation = { active: false };
  assert.deepEqual(liveModelOperation(view, status), {});
});

test("overview uses the shared progress formatter for active model operations", () => {
  const source = readFrontend("pages/overview.js");
  assert.match(source, /import \{ modelOperationProgress, runtimeDownloadOperation \} from "\.\/models-view\.js"/);
  assert.match(source, /op\.active \? modelOperationProgress\(op\) : ""/);
  assert.doesNotMatch(source, /bytes\(op\.done\)/);
});

test("the three-second profile poll publishes fresh counts and stops at idle", async () => {
  const controls = modelControls(fixture());
  const { readProfileState, profileStateSettled, sameOperation, operationID } = runtimeModelKit();
  const source = readFrontend("pages/models.js");
  const acceptSrc = source.slice(source.indexOf("  function acceptProfileState("), source.indexOf("  async function load("));
  const polling = source.slice(source.indexOf("  function syncProfilePolling("), source.indexOf("  async function runIndexedAction("));
  const snapshot = { active: true, id: "switch", phase: "queued", done: 0 };
  const operation = { active: true, id: "switch", phase: "switch-index", done: 4, total: 10, elapsed: 6 };
  const ctx = { status: { summary: { model_operation: snapshot } }, refresh: async () => {} };
  const view = { modelID: "granite-311m-r2", profileSwitchPending: false, switchInFlight: false, indexInFlight: false };
  let tick, interval;
  const start = new Function("view", "ctx", "fetchProfileState", "readProfileState", "profileStateSettled", "sameOperation", "operationID",
    "setInterval", "clearInterval", "liveModelOperation", "nextSwitchStallState", "i18nMessages", "notify", "activeDownloadSession", `
    let disposed = false, profileRefreshing = false, switchTimer;
    let switchProgress = { key: "", ticks: 0 };
    const scope = () => "scope";
    const isCurrent = (owner) => !disposed && owner === scope();
    ${acceptSrc}
    ${polling}
    function update() { syncProfilePolling(); }
    return update;
  `)(view, ctx, async () => ({ progress: { summary: { operation: { ...operation }, switch: { state: "pending" } } } }),
    readProfileState, profileStateSettled, sameOperation, operationID,
    (fn, ms) => { tick = fn; interval = ms; return 1; }, id => { assert.equal(id, 1); tick = null; switchTimer = null; },
    controls.liveModelOperation, controls.nextSwitchStallState, i18nMessages, assert.fail, () => null);
  start();
  assert.equal(interval, 3000);
  await tick();
  assert.deepEqual(view.runtimeProgress, operation);
  assert.deepEqual(readProfileState(view.profileState).operation, operation);
  assert.equal(controls.liveModelOperation(view, ctx.status).done, 4);
  operation.active = false;
  await tick();
  assert.equal(tick, null);
});

test("model cancel button uses the active operation ID across snapshots and streams", async () => {
  const f = fixture();
  const controls = modelControls(f);
  const snapshot = { active: true, id: "status-task" };
  const profile = { active: true, id: "profile-task" };
  const button = { dataset: { model: "cancel" }, hidden: false, disabled: false };
  const root = { querySelector: () => button, addEventListener: (_, fn) => { root.click = fn; } };
  const calls = [];
  const { bindModelActions } = loadFunctions("pages/models-actions.js", {
    ...controls, i18nMessages, action: (_, run) => run(), execute: async (...args) => { calls.push(args); },
    reopenActiveDownloadModal: () => {},
  }, "bindModelActions");

  const observed = f.observeRuntimeSwitch({ operation_id: "receipt-task", stream: true }, { model: "granite-311m-r2" });
  const receiptOperation = controls.liveModelOperation({}, {});
  assert.equal(receiptOperation.id, "receipt-task");
  f.streams[0].frame("completed", "completed", "receipt-task");
  await observed;

  for (const [view, status, id] of [
    [{}, { summary: { model_operation: snapshot } }, "status-task"],
    [{ profileState: { progress: { details: { operation: profile } } } }, {}, "profile-task"],
    [{ runtimeProgress: { operation_id: "runtime-task", state: "running" } }, {}, "runtime-task"],
    [{ runtimeProgress: { ...receiptOperation, id: "receipt-task" } }, {}, "receipt-task"],
    [{ runtimeProgress: { ...profile, cancellable: false } }, {}, undefined],
    [{ runtimeProgress: { id: "finished", state: "completed" } }, {}, undefined],
  ]) {
    controls.syncModelCancel(root, view, controls.liveModelOperation(view, status));
    assert.equal(button.disabled, !id);
    assert.equal(button.hidden, !id);
    bindModelActions(view, { root, ctx: { status }, refreshProfileState: async () => {} });
    root.click({ target: { closest: selector => selector === "[data-model]" ? button : null } });
    await new Promise(resolve => setImmediate(resolve));
  }
  assert.deepEqual(calls, ["status-task", "profile-task", "runtime-task", "receipt-task"].map(id => ["model_cancel", { id }]));
  assert.match(readFrontend("pages/models.js"), /data-model-task-progress[\s\S]*data-model="cancel"/);
});
