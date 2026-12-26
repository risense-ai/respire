const { test } = require("node:test");
const assert = require("node:assert/strict");
const { i18nMessages } = require("./frontend-source.cjs");
const { Element, fixture, flush, frontend, large, small, variants } = require("./models-page-fixture.cjs");

const taskContent = "[data-model-task-content]";
const reopenButton = '[data-model="reopen-download"]';

test("model mirror form saves built-in and trimmed custom URLs, and notices dismiss or clear", async () => {
  const f = fixture();
  await f.mount();
  const form = f.root.querySelector("[data-mirror]"), mirror = form.querySelector("[name=mirror]");
  for (const [selected, custom, expected] of [
    ["https://hf-mirror.com", "", "https://hf-mirror.com"],
    ["custom", " https://mirror.example.org ", "https://mirror.example.org"],
  ]) {
    mirror.value = selected;
    await mirror.emit("change");
    assert.equal(form.querySelector("[data-mirror-custom]").hidden, selected !== "custom");
    if (selected === "custom") {
      form.querySelector("[name=mirror-custom]").value = custom;
      await form.emit("submit");
    }
    await flush();
    assert.deepEqual(f.patches.at(-1), { modelMirror: expected });
  }
  form.querySelector("[name=mirror-custom]").value = "https://user:pass@mirror.example.org";
  await form.emit("submit");
  assert.equal(f.patches.length, 2);
  const notice = f.document.querySelector("#notice");
  f.core.notify("Dismiss me", true);
  const dismiss = notice.children.find(node => node.attributes.has("data-notice-dismiss"));
  assert.ok(dismiss);
  dismiss.emit("click");
  assert.equal(notice.hidden, true);
  assert.deepEqual(notice.children, []);
  f.core.notify("Stale");
  await f.core.action(new Element(), () => {
    assert.equal(notice.textContent, "");
    assert.equal(notice.hidden, true);
  });
});

test("curated catalog uses the Granite default and shows a legacy selection read-only", async () => {
  const legacy = "bge-m3-distill-8l";
  const f = fixture({ model: legacy, active: { model: legacy, variant: "quantized", engine: "cpu" } });
  await f.mount();
  const cards = f.root.querySelector("[data-catalog-models]").innerHTML;
  assert.deepEqual([...cards.matchAll(/data-catalog-model="([^"]+)"/g)].map(match => match[1]),
    [large, "m3"]);
  assert.match(cards, /data-catalog-model="granite-311m-r2" aria-pressed="true"/);
  assert.equal(f.kit.DEFAULT_MODEL, large);
  assert.equal(f.kit.defaultVariantForModel(small), "quantized");
  assert.equal(f.kit.defaultVariantForModel("m3"), "quantized");
  assert.ok(f.root.querySelector("[data-legacy-model]").innerHTML.includes(legacy));
  await f.pick({ catalogModel: "m3" });
});

test("retired active families and variants stay visible while candidates use pinned weights", async () => {
  for (const [model, variant] of [
    ["granite-97m-r2", "quint8_avx2"], ["bge-base-zh-v1.5", "quantized"],
    ["bge-small-zh-v1.5", "quantized"], [large, "standard"], [large, "quantized"], ["m3", "fp16"],
    ["custom-serving-model", "custom"], ["m3", null],
  ]) {
    const f = fixture({ active: { model, variant, engine: "cpu" } });
    await f.mount();
    const banner = f.root.querySelector("[data-legacy-model]");
    assert.equal(banner.hidden, false, model + ":" + variant);
    assert.ok(banner.innerHTML.includes(variant || model));
    await f.pick({ catalogModel: model === "m3" ? "m3" : large });
    const dock = f.root.querySelector("[data-model-dock]").innerHTML;
    assert.ok(dock.includes(model === "m3" ? "quantized" : "quint8_avx2"));
    assert.deepEqual(f.switches, []);
  }
});

test("active weights stay protected when choosing another engine, and probe can re-test", async () => {
  const f = fixture({ installed: true, active: { model: large, variant: "quint8_avx2", engine: "cpu" } });
  await f.mount();
  const dock = f.root.querySelector("[data-model-dock]");
  assert.match(dock.innerHTML, /data-catalog-action="enabled" disabled/);
  await f.pick({ catalogAction: "open" });
  assert.deepEqual(f.requests.at(-1).command, { path: "onnx/model_quint8_avx2.onnx" });
  assert.match(dock.innerHTML, /DirectML/);
  await f.pick({ catalogEngine: "npu" });
  assert.match(dock.innerHTML, /data-catalog-engine="npu" aria-pressed="true"/);
  assert.match(dock.innerHTML, /data-catalog-action="delete" disabled/);
  await f.pick({ catalogAction: "probe" });
  const modal = f.dialogs.at(-1);
  const status = modal.querySelector("[data-probe-status]");
  const log = modal.querySelector("[data-probe-log]");
  assert.deepEqual(f.requests.at(-1).command, { model: large, variant: "quint8_avx2", engine: "npu" });
  assert.equal(status.dataset.result, "pass");
  assert.match(log.textContent, /fixture-runtime|execution_provider/);
  const issue = new URL(modal.querySelector("[data-probe-issue]").href);
  assert.equal(issue.pathname, "/risense-ai/respire/issues/new");
  assert.doesNotMatch(issue.searchParams.get("body"), /model_quint8_avx2\.onnx/);
  await modal.querySelector("[data-probe-retry]").emit("click");
  await flush();
  assert.equal(status.dataset.result, "fail");
  assert.match(log.textContent, /Provider error/);
  await modal.querySelector("[data-probe-copy]").emit("click");
  assert.deepEqual(f.clipboard, [log.textContent]);
  modal.querySelector("[data-probe-close]").emit("click");
  assert.equal(modal.isConnected, false);
  assert.deepEqual(f.switches, []);
});

test("deleting an inactive variant requires confirmation and refreshes its download status", async () => {
  const f = fixture({ installed: true });
  await f.mount();
  await f.pick({ catalogAction: "delete" });
  const dialog = f.dialogs.at(-1);
  assert.equal(f.requests.some(({ path }) => path === "/api/model-delete"), false);
  await dialog.querySelector("form").emit("submit");
  await flush();
  const request = f.requests.find(({ path }) => path === "/api/model-delete");
  assert.deepEqual(request.command, { model: large, variant: "quint8_avx2" });
  assert.match(f.root.querySelector("[data-model-dock]").innerHTML, /data-catalog-action="download"/);
});

test("twin cards show serving telemetry, shadow progress and a three-entry activity timeline", async () => {
  const f = fixture({ installed: true, active: { model: large, variant: "quint8_avx2", engine: "npu" },
    profile: { pending_task: { id: "shadow" }, pending_selection: { model: small, variant: "quantized", engine: "gpu" } } });
  const inference = { foreground: { active: true, capacity: 32 }, background: { active: false, capacity: 32 }, queued: 3, worker_pid: 263 };
  const index = { state: "ready" };
  Object.assign(f.ctx.desktop.health, { inference, rpc: { recent_timing_micros: [[1000, 2000], [2000, 5000]] } });
  f.ctx.status.summary = { indexed_count: 6, local_alive: 8, retrieval_index: index };
  await f.mount();
  const liveCard = f.live.querySelector("[data-inference-status]");
  assert.match(liveCard.innerHTML, /data-models-live-card/);
  assert.match(liveCard.innerHTML, /Granite 311M R2[\s\S]*quint8_avx2[\s\S]*NPU[\s\S]*\(1\)/);
  assert.match(liveCard.innerHTML, /768 [\s\S]*model_quint8_avx2\.onnx[^\n]*10\.0 KiB/);
  assert.match(liveCard.innerHTML, /1 \/ 32[\s\S]*0 \/ 32[\s\S]*263[\s\S]*7\.0 ms[\s\S]*5\.0 ms/);
  assert.match(liveCard.innerHTML, /<svg[^>]+viewBox="0 0 100 24"/);
  assert.match(liveCard.innerHTML, /6 \/ 8 \(75%\)/);
  assert.match(f.root.innerHTML, /data-models-tasks-card[\s\S]*data-copy-snapshot[\s\S]*data-recent-activity/);
  const twinCards = f.root.innerHTML.split('<section class="panel model-catalog">', 1)[0];
  assert.doesNotMatch(twinCards, /<details|<pre>/);
  assert.match(f.live.querySelector(taskContent).innerHTML, /class="model-status-cells model-readiness"/);

  for (const phase of ["switch-verify", "switch-load", "switch-index"]) {
    f.ctx.status.summary.model_operation = { id: "shadow", active: true, phase, done: 2, total: 8 };
    await f.ctx.refresh();
  }
  const task = f.live.querySelector(taskContent).innerHTML;
  assert.match(task, /BGE-M3 · quantized · GPU/);
  assert.match(task, /aria-current="step">3\./);
  assert.match(task, /2 \/ 8 \(25%\)/);
  assert.ok(task.includes(i18nMessages.modelIncumbentReady));
  assert.ok(liveCard.innerHTML.includes(`<span>${i18nMessages.modelForegroundActive}</span> (1)</span>`));
  assert.ok(liveCard.innerHTML.includes(`class="model-badge">${i18nMessages.modelBuildingShadow}</span>`));
  assert.match(liveCard.innerHTML, /6 \/ 8 \(75%\)[\s\S]*2 \/ 8 \(25%\)/);
  assert.match(liveCard.innerHTML, /<progress aria-label="[^"]*BGE-M3 · quantized · GPU"/);
  assert.equal(f.cancel.textContent, i18nMessages.modelCancelSwitch);
  await f.live.querySelector("[data-copy-snapshot]").emit("click");
  assert.deepEqual(JSON.parse(f.clipboard[0]), { inference, index, model: { ...f.ctx.status.summary.model_operation,
    targetModel: small, targetVariant: "quantized", targetEngine: "gpu" } });
  assert.equal(f.document.querySelector("#notice").children[0].textContent, i18nMessages.modelSnapshotCopied);

  index.error = "Background indexing timed out";
  for (const total of [null, 0, 256]) {
    f.ctx.status.summary.model_operation = { id: "shadow", active: true, phase: "switch-diary", done: 128, total };
    await f.ctx.refresh();
    const diary = f.live.querySelector(taskContent).innerHTML;
    assert.match(diary, /aria-current="step">3\./);
    assert.ok(diary.includes(`<span>${i18nMessages.modelDiaryShadowIndex}</span><span>${total ? "128 / 256 (50%)" : "128"}</span>`));
  }
  const error = f.live.querySelector("[data-model-task-error]");
  assert.equal(error.hidden, true);
  const assertIndexError = html => {
    assert.match(html, /<footer[^>]*>[\s\S]*data-local-index-error><strong>[^<]+<\/strong> Background indexing timed out/);
    assert.equal(html.match(/Background indexing timed out/g)?.length, 1);
  };
  assertIndexError(liveCard.innerHTML);
  f.ctx.status.summary.model_operation = { id: "shadow", active: true, phase: "switch-commit", error: "Activation failed" };
  await f.ctx.refresh();
  assert.equal(error.textContent, "Activation failed");
  await f.mount();
  const timeline = f.live.querySelector("[data-activity-entries]").innerHTML;
  assert.equal(timeline.match(/<time datetime=/g).length, 3);
  assert.ok(timeline.includes(i18nMessages.modelPipelineSwitch));
  assert.ok(!timeline.includes(`<span>${i18nMessages.modelPipelineVerify}</span>`));

  delete f.ctx.status.summary.model_operation;
  await f.mount();
  assertIndexError(f.live.querySelector("[data-inference-status]").innerHTML);
  const idleError = f.live.querySelector("[data-model-task-error]");
  assert.equal(idleError.hidden, true);
  assert.equal(idleError.textContent, "");
});

test("a running switch ignores target metadata and errors from a previous switch", async () => {
  const stale = { id: "previous", state: "failed", target: small, variant: "old-variant", engine: "gpu", error: "Previous switch failed" };
  const operation = { id: "current", active: true, phase: "switch-index", item: large };
  const f = fixture({ active: {model: large, variant: "quint8_avx2", engine: "cpu"}, profile: { switch: stale } });
  const { liveModelOperation } = f.load("pages/models-view.js");
  for (const [switchState, op] of [
    [stale, operation],
    [{ ...stale, id: operation.id }, operation],
    [{ ...stale, state: "pending" }, operation],
    [{ ...stale, id: operation.id, state: "pending" }, { ...operation, background: true }],
  ]) {
    const profileState = { progress: { summary: { switch: switchState, operation: op } } };
    const live = liveModelOperation({ profileState }, {});
    assert.equal(live.targetModel, op.background ? undefined : large);
    assert.equal(live.targetVariant, undefined);
    assert.equal(live.targetEngine, undefined);
  }

  f.ctx.status.summary.model_operation = operation;
  await f.mount();
  const error = f.live.querySelector("[data-model-task-error]");
  assert.equal(error.hidden, true);
  assert.equal(error.textContent, "");
  assert.doesNotMatch(f.live.querySelector(taskContent).innerHTML, /BGE-M3|old-variant|GPU/);
  assert.doesNotMatch(f.live.querySelector("[data-inference-status]").innerHTML, /BGE-M3|GPU|Previous switch failed/);
});

for (const receipt of [{ operation_id: "switch", stream: true }, { id: "switch" }]) {
  test("Enable retry suppresses the previous failure with " + (receipt.stream ? "SSE" : "profile polling"), async () => {
    let accept;
    const switchReceipt = new Promise(resolve => { accept = resolve; });
    const profile = { switch: { id: "previous", state: "failed", error: "Previous switch failed" } };
    const f = fixture({ installed: true, switchReceipt, profile });
    await f.mount();
    await f.pick({ catalogAction: "probe" });
    await f.pick({ catalogAction: "enable" });
    assert.equal(f.switches.length, 1);
    const error = f.live.querySelector("[data-model-task-error]");
    assert.equal(error.textContent, "");
    accept(receipt);
    await flush();
    const poll = [...f.intervals.values()][0].callback;
    await poll();
    assert.match(f.live.querySelector(taskContent).innerHTML, /model-task-pipeline/);
    assert.equal(error.textContent, "");
    assert.doesNotMatch(f.document.querySelector("#notice").textContent || "", /Previous switch failed/);
    if (receipt.stream) {
      await f.completeSwitch();
    } else {
      profile.switch = { id: "switch", state: "ready" };
      await poll();
    }
    assert.doesNotMatch(f.live.querySelector(taskContent).innerHTML, /model-task-pipeline/);
  });
}

test("a remounted page follows the next external switch across profile polls", async () => {
  const profile = {
    switch: { id: "first", state: "pending", target: large },
    operation: { id: "first", active: true, phase: "switch-index", done: 1, total: 10 },
  };
  const f = fixture({ profile });
  await f.mount();
  const poll = [...f.intervals.values()][0].callback;
  profile.switch = { id: "next", state: "pending", target: small };
  profile.operation = { ...profile.operation, id: "next", done: 5 };
  await poll();
  assert.match(f.live.querySelector(taskContent).innerHTML, /BGE-M3[\s\S]*5 \/ 10/);
  profile.switch.state = "ready";
  profile.operation.active = false;
  await poll();
  assert.doesNotMatch(f.live.querySelector(taskContent).innerHTML, /model-task-pipeline/);
  assert.equal(f.intervals.size, 0);
});

test("live inference renders a shadow footer without an index", () => {
  const { renderLiveInference } = frontend({})("pages/models-status.js");
  assert.match(renderLiveInference({ model: {}, status: {}, shadow: {} }), /data-models-live-card/);
});

test("background indexing keeps Probe, Enable and Delete available in index and verify phases", async () => {
  for (const phase of ["index", "verify"]) {
    const f = fixture({ installed: true, active: { model: small, variant: "quantized", engine: "cpu" } });
    await f.mount();
    f.ctx.status.summary.model_operation = { id: "background", active: true, background: true, phase };
    await f.ctx.refresh();
    assert.equal(f.cancel.textContent, i18nMessages.modelCancelRebuild);
    assert.match(f.live.querySelector(taskContent).innerHTML, /BGE-M3 · quantized · CPU/);
    await f.pick({ catalogAction: "probe" });
    assert.equal(f.dialogs.at(-1).querySelector("[data-probe-status]").dataset.result, "pass");
    const actions = [...f.root.querySelector("[data-model-dock]").innerHTML.matchAll(/data-catalog-action="([^"]+)"([^>]*)>/g)];
    assert.deepEqual(actions.filter(([, , attrs]) => !attrs.includes(" disabled")).map(([, action]) => action).sort(),
      ["delete", "enable", "probe"]);
  }
});

test("serving card follows the Runtime selection independently of the selected catalog family", async () => {
  for (const [active, title, dims] of [
    [null, "BGE-M3", 1024],
    [{ model: small, variant: "quantized", engine: "gpu" }, "BGE-M3", 1024],
    [{ model: "m3", variant: "quantized", engine: "cpu" }, "BGE-M3", 1024],
  ]) {
    const f = fixture({ active });
    await f.mount();
    const html = f.live.querySelector("[data-inference-status]").innerHTML;
    assert.ok(html.includes(`<strong>${title}</strong>`));
    assert.ok(html.includes(dims.toLocaleString()));
  }
});

for (const model of [small, large]) {
  for (const managed of [false, true]) {
    test(`${model} displays task progress via ${managed ? "Runtime SSE" : "host task"}`, async () => {
      const f = fixture({ model, managed, active: {model: "retired", variant: "quantized", engine: "cpu"} });
      const [variant, filename] = variants[model];
      await f.mount();
      assert.equal(f.kit.variantFromItem("onnx/model_missing.onnx", f.ctx.modelInventory.get(model)), "");
      assert.equal(f.kit.taskMatchesVariant({ busy: true, stage: "model_missing.onnx" }, { name: variant, path: filename }), false);
      await f.pick({ catalogAction: "download" });
      const session = f.kit.activeDownloadSession();
      assert.equal(session.variant, variant);
      const dock = f.root.querySelector("[data-model-dock]");
      if (managed) f.frame(); else f.task();
      const panel = f.live.querySelector(taskContent).innerHTML;
      assert.match(f.root.innerHTML, /data-model-task-progress><div data-model-task-content>/);
      assert.match(panel, managed ? /40%[\s\S]*value="40" max="100"/ : /4\.0 KiB \/ 10\.0 KiB \(40%\)[\s\S]*value="4096" max="10240"/);
      assert.ok(panel.includes(i18nMessages.modelMirrorOrigin));
      if (managed) {
        f.ctx.status.summary.model_operation = { id: "download", active: true, phase: "download", item: "tokenizer.json", done: 4096, total: 10240 };
        await f.ctx.refresh();
        assert.match(f.live.querySelector(taskContent).innerHTML, /tokenizer\.json[\s\S]*4\.0 KiB \/ 10\.0 KiB \(40%\)/);
        delete f.ctx.status.summary.model_operation;
      }
      assert.match(dock.innerHTML, /data-catalog-action="download" disabled/);
      if (managed) f.frame("completed"); else f.task("completed");
      assert.equal(await session.done, true);
      await flush();
      assert.match(dock.innerHTML, /data-catalog-action="enable"[^>]*disabled/);
      assert.deepEqual(f.switches, []);
    });
  }
}

for (const outcome of ["completed", "cancelled", "failed"]) {
  test(`backgrounded download settles ${outcome} without switching`, async () => {
    const f = fixture();
    await f.mount();
    await f.pick({ catalogAction: "download" });
    const session = f.kit.activeDownloadSession(), [stream] = f.streams;
    f.frame();
    await f.dialogClick("background");
    await f.ctx.refresh();
    assert.equal(session.element.open, false);
    assert.equal(f.live.querySelector(reopenButton).hidden, false);
    assert.equal(f.kit.activeDownloadSession(), session);
    assert.ok(!stream.closed);
    await f.click("[data-model]", { dataset: { model: "reopen-download" } });
    assert.equal(session.element.open, true);
    assert.equal(session.element.querySelector('[data-dl="pause"]').hidden, true);
    assert.equal(session.element.querySelector("[data-dl-bytes]").textContent, "40%");
    await f.dialogClick("background");
    if (outcome === "cancelled") {
      session.element.querySelector('[data-dl="cancel"]').click = () => f.dialogClick("cancel");
      assert.equal(f.cancel.textContent, i18nMessages.modelCancelDownload);
      assert.equal(f.cancel.hidden, false);
      await f.cancel.emit("click");
      assert.ok(f.requests.some(request => request.method === "DELETE" && request.url === "/api/runtime-operation?id=download"));
    } else f.frame(outcome);
    assert.equal(await session.done, outcome === "completed");
    assert.equal(f.kit.activeDownloadSession(), null);
    assert.equal(stream.closed, true);
    await flush();
    assert.deepEqual(f.switches, []);
    const dock = f.root.querySelector("[data-model-dock]");
    if (outcome === "completed") {
      assert.match(dock.innerHTML, /data-catalog-action="enable"[^>]*disabled/);
      await f.pick({ catalogAction: "enable" });
      assert.deepEqual(f.switches, []);
      await f.pick({ catalogAction: "probe" });
      await flush();
      f.dialogs.at(-1).querySelector("[data-probe-close]").emit("click");
      assert.match(dock.innerHTML, /data-catalog-action="enable"[^>]*>/);
      assert.doesNotMatch(dock.innerHTML, /data-catalog-action="enable"[^>]*disabled/);
      await f.pick({ catalogAction: "enable" });
      assert.deepEqual(f.switches, [{ model: large, variant: "quint8_avx2", engine: "cpu" }]);
      await f.completeSwitch();
      assert.match(dock.innerHTML, /data-catalog-action="enabled" disabled/);
    } else assert.match(dock.innerHTML, /data-catalog-action="download"/);
  });
}

test("only active foreground work uses the three-second interval with SSE available", () => {
  const { ctx, pollIntervalMs } = fixture();
  assert.equal(pollIntervalMs(ctx, false), 30000);
  ctx.desktop.task = { busy: true };
  assert.equal(pollIntervalMs(ctx, false), 3000);
  ctx.desktop.task = { busy: false };
  for (const summary of [
    { retrieval_index: { running: true } }, { retrieval_index: { scheduled: true } }, { model_operation: { active: true } },
  ]) {
    ctx.status = { summary };
    assert.equal(pollIntervalMs(ctx, false), 3000);
    assert.equal(pollIntervalMs(ctx, true), 30000);
  }
});

test("remounted page tracks a running rebuild, renders counts and cancels its terminal job", async () => {
  const f = fixture({ rebuild: { id: "rebuild", name: "index_rebuild", state: "running" } });
  await f.mount();
  await f.mount();
  assert.deepEqual([...f.intervals.values()].map(interval => interval.ms), [3000]);
  assert.match(f.live.querySelector(taskContent).innerHTML, /<progress\b[^>]*>/);
  assert.doesNotMatch(f.live.querySelector(taskContent).innerHTML, /\bvalue=/);
  f.ctx.status.summary = { retrieval_index: { running: true }, indexed_count: 4, local_alive: 10,
    model_operation: { id: "rebuild", active: true, phase: "index", done: 4, total: 10 } };
  await [...f.intervals.values()][0].callback();
  assert.equal(f.ctx.refreshes, 1);
  assert.match(f.live.querySelector("[data-inference-status]").innerHTML, /4 \/ 10/);
  assert.match(f.live.querySelector(taskContent).innerHTML, /value="4" max="10"/);
  assert.equal(f.cancel.hidden, false);
  assert.equal(f.cancel.disabled, false);
  assert.equal(f.cancel.textContent, i18nMessages.modelCancelRebuild);
  await f.click("[data-model]", f.cancel);
  await f.tick(120);
  assert.ok(f.requests.some(({ command }) => command?.name === "model_cancel"));
  assert.ok(f.requests.some(({ command, path }) => path === "/api/operation-ack" && command.id === "rebuild"));
  assert.equal(f.intervals.size, 0);
  assert.equal(f.cancel.hidden, true);
  assert.doesNotMatch(f.live.querySelector(taskContent).innerHTML, /<progress/);
  assert.match(f.document.querySelector("#notice").textContent, /Rebuild cancelled/);
});

for (const [path, outcome] of [
  ["direct", "completed"], ["background", "completed"], ["close", "completed"],
  ["background", "cancelled"], ["background", "failed"], ["close", "cancelled"], ["close", "failed"],
]) {
  test(`wizard ${path} download ${outcome}`, async () => {
    const f = fixture(), root = new Element();
    const wizard = { state: { model: large, variant: "quint8_avx2", device: "cpu" } };
    const { renderExecute } = f.load("onboarding/wizard-model.js").modelSteps(wizard, { root, ctx: f.ctx, frame: () => "" });
    renderExecute(root.querySelector(".wizard-body"));
    await flush();
    const session = f.kit.activeDownloadSession();
    assert.equal(wizard.state.stages.download, "active");
    if (path === "background") await f.dialogClick("background");
    if (path === "close") {
      session.element.close();
      assert.equal(await session.done, false);
      await flush();
      f.frame(outcome, false);
      await f.tick(1500);
      assert.equal(f.requests.filter(request => request.path === "/api/runtime-operation").length, 2);
    } else {
      f.frame(outcome);
      assert.equal(await session.done, outcome === "completed");
      await flush();
    }
    if (outcome === "completed") {
      assert.equal(wizard.state.stages.download, "done");
      assert.equal(wizard.state.stages.verify, "done");
      assert.ok(f.requests.some(request => request.path === "/api/model-probe"));
      assert.equal(f.switches.length, 1);
      await f.completeSwitch();
      assert.equal(wizard.state.stages.index, "done");
    } else {
      assert.equal(wizard.state.stages.download, "failed");
      assert.deepEqual(f.switches, []);
    }
    assert.equal(wizard.state.executing, false);
  });
}

test("wizard halts before switching when load and inference probe fails", async () => {
  const f = fixture({ installed: true }), root = new Element();
  await f.mount();
  await f.pick({ catalogAction: "probe" });
  const wizard = { state: { model: large, variant: "quint8_avx2", device: "gpu", executing: false } };
  const { renderExecute } = f.load("onboarding/wizard-model.js").modelSteps(wizard, { root, ctx: f.ctx, frame: () => "" });
  renderExecute(root.querySelector(".wizard-body"));
  await flush();
  assert.equal(wizard.state.stages.probe, "failed");
  assert.deepEqual(f.switches, []);
});
