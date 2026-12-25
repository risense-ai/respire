import { messages as i18nMessages } from "../ui/i18n/messages.js";
import {
  summary,
  execute,
  api,
  observeRuntimeSwitch,
} from "../ui/core.js";

// Shared model business rules for the models page and the onboarding wizard:
// catalog metadata, device availability, the download dialog, and engine
// application. Both surfaces must use these; neither copies its own version.

export const MIRROR_OPTIONS = [
  ["auto", i18nMessages.md8539b76b38011d1],
  ["https://hf-mirror.com", "hf-mirror.com"],
  ["https://hf-mirror.net", "hf-mirror.net"],
  ["https://huggingface.co", "huggingface.co"],
  ["custom", i18nMessages.m3cf919d6fc3b7fe4],
];

export const MODEL_OPTIONS = [
  ["m3", i18nMessages.m32ff0afa36013d05],
  ["bge-base-zh-v1.5", i18nMessages.mb25f222e3bd3ef66],
  ["bge-m3-distill-8l", i18nMessages.m8e77e6012f356980],
  ["granite-311m-r2", i18nMessages.mbdb1553b745a333f],
  ["granite-97m-r2", i18nMessages.m8dab78f66fc2dec9],
];

export const MODEL_HINTS = {
  m3: i18nMessages.m026d9f185ee9ad4a,
  "bge-base-zh-v1.5":
    i18nMessages.mf1244ec89a9292f8,
  "bge-m3-distill-8l":
    i18nMessages.mffd16b9de5fa61f3,
  "granite-311m-r2": i18nMessages.m1df80e9abdb662d5,
  "granite-97m-r2": i18nMessages.m7840829177780380,
};

// Wizard card copy: positioning only; download sizes come from the live
// inventory so numbers never go stale.
export const MODEL_CARDS = [
  {
    id: "m3",
    title: "BGE-M3",
    detail: i18nMessages.mfc2587ac4b0b7e43,
  },
  {
    id: "bge-base-zh-v1.5",
    title: "BGE-base-zh-v1.5",
    detail: i18nMessages.m9317beae11e2c758,
  },
  {
    id: "bge-m3-distill-8l",
    title: "BGE-M3-Distill-8L",
    detail: i18nMessages.m894e2b97d07f2591,
  },
  { id: "granite-311m-r2", title: "Granite 311M R2", detail: i18nMessages.m951a04d65044cc37 },
  { id: "granite-97m-r2", title: "Granite 97M R2", detail: i18nMessages.m8bf18719af6ce02b },
];

export const DEFAULT_MODEL = "granite-311m-r2";
export const graniteVariant = (model) => model?.startsWith("granite-") ? "quint8_avx2" : undefined;
export const defaultVariantForModel = (model) => graniteVariant(model) || "quantized";

export const CURATED_MODELS = [
  { id: DEFAULT_MODEL, repo: "ibm-granite/granite-embedding-311m-multilingual-r2", dims: 768, context: 32768, variantCount: 2, tag: i18nMessages.modelTagMultilingual },
  { id: "granite-97m-r2", repo: "ibm-granite/granite-embedding-97m-multilingual-r2", dims: 384, context: 32768, variantCount: 2, tag: i18nMessages.modelTagCompact },
  { id: "m3", repo: "Xenova/bge-m3", dims: 1024, context: 512, variantCount: 8, tag: i18nMessages.modelTagMultilingual },
  { id: "bge-base-zh-v1.5", repo: "Xenova/bge-base-zh-v1.5", dims: 768, context: 512, variantCount: 8, tag: i18nMessages.modelTagChinese },
].map((model) => ({ ...MODEL_CARDS.find(({ id }) => id === model.id), ...model }));

// Weight per device: CPU stays quantized; GPU prefers fp16.
export const DEVICE_VARIANTS = { cpu: "quantized", gpu: "fp16" };

export const DEVICES = [
  {
    id: "cpu",
    title: "CPU",
    detail: i18nMessages.me20e7deca37a99cb,
  },
  {
    id: "gpu",
    title: "GPU",
    detail: i18nMessages.mc935637ded3b5ec6,
  },
];

export function validateMirrorURL(isCustom, rawValue) {
  const value = isCustom ? String(rawValue || "").trim() : rawValue;
  if (!isCustom) return { ok: true, value };
  if (!URL.canParse(value)) return { ok: false };
  const parsed = new URL(value);
  return ["http:", "https:"].includes(parsed.protocol) && !parsed.username && !parsed.password
    ? { ok: true, value }
    : { ok: false };
}

export function pendingDownloadSize(inventory, model, variantName, device) {
  const variant = inventory?.variants?.find((item) => item.name === variantName);
  const weights = variant?.installed ? 0 : variant?.size || 0;
  const needsCPU = model === "m3" && device === "cpu" && variantName === "quantized";
  const cpuContainer = needsCPU && !inventory?.cpu_container_ready ? inventory?.cpu_container_size || 0 : 0;
  return weights + cpuContainer;
}

export const isProfileModel = (model) => model !== "m3";

export function variantFilename(variant) {
  return (variant?.path && String(variant.path).split(/[/\\]/).pop()) ||
    (["standard", "fp32"].includes(variant?.name) ? "model.onnx" :
      variant?.name ? `model_${variant.name}.onnx` : "");
}

function matchesFilename(item, filename) {
  if (!filename) return false;
  const escaped = filename.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`(?:^|[^a-zA-Z0-9_.-])${escaped}(?:$|[^a-zA-Z0-9_.-])`).test(item || "");
}

export function taskMatchesVariant(task, variant) {
  return Boolean(task?.busy) && matchesFilename(task.stage, variantFilename(variant));
}

export function variantFromItem(item, inventory) {
  return inventory?.variants?.find((entry) => matchesFilename(item, variantFilename(entry)))?.name || "";
}

export function engineAvailable(platform, engine) {
  if (engine === "cpu") return true;
  return (engine === "gpu" || engine === "npu") && /^(windows|darwin|linux)\b/.test(platform || "");
}

export function createModelInventory(getDesktop) {
  const entries = new Map();
  let scope;
  function currentScope() {
    const desktop = getDesktop();
    const next = desktop?.connected ? activeModelScope(desktop.health) ?? desktop.health?.data_dir ?? "connected" : null;
    if (scope !== next) {
      entries.clear();
      scope = next;
    }
    return next;
  }
  return {
    get(model) {
      currentScope();
      return entries.get(model)?.value ?? null;
    },
    hydrate(map) {
      currentScope();
      if (!map || typeof map !== "object") return;
      for (const [id, value] of Object.entries(map)) {
        if (value) entries.set(id, { value });
      }
    },
    load(model) {
      const owner = currentScope();
      const entry = entries.get(model) || {};
      if (entry.pending) return entry.pending;
      entries.set(model, entry);
      entry.pending = api("model-variants?model=" + encodeURIComponent(model))
        .then((value) => {
          if (currentScope() !== owner || entries.get(model) !== entry)
            throw new Error("Runtime changed while reading model inventory");
          entry.value = value;
          return value;
        }).finally(() => { entry.pending = null; });
      return entry.pending;
    },
  };
}

export async function fetchProfileState() {
  try {
    return await api("model-profile-state");
  } catch {
    return null;
  }
}

// The runtime reports a switch in progress.summary: `switch` carries the
// terminal state (pending / ready / failed + error), `operation` the live
// phase, and catalog.active the running selection. Read that shape in one
// place so the models page, the wizard and the overview never diverge.
export function readProfileState(state) {
  const progressEnvelope = state?.progress || {};
  const progress = progressEnvelope.details || progressEnvelope.summary || {};
  const catalogEnvelope = state?.catalog || {};
  const catalog = catalogEnvelope.details || catalogEnvelope.summary || {};
  return {
    switchState: progress.switch || {},
    pendingSelection: progress.pending_selection || null,
    pendingTask: progress.pending_task || null,
    operation: progress.operation || {},
    active: catalog.active || null,
    activeKnown: Object.hasOwn(catalog, "active"),
  };
}

export function operationID(record) {
  return [record?.id, record?.operation_id].find((id) => typeof id === "string" && id.trim());
}

export function sameOperation(op, record) {
  const id = operationID(op);
  return id !== undefined && id === operationID(record);
}

export const isBackgroundOperation = (op) => Boolean(op?.active && op.background === true);
export const isForegroundOperation = (op) => Boolean(op?.active && !isBackgroundOperation(op));
const SHADOW_PHASES = ["switch-index", "switch-diary", "shadow-index"];
const SWITCH_PHASES = new Set([
  "queued", "switch-verify", "switch-download", "switch-load", "switch-probe",
  ...SHADOW_PHASES, "switch-commit", "probe", "commit", "switch",
]);
export const isSwitchPhase = (phase) => SWITCH_PHASES.has(phase);
export const isShadowPhase = (phase) => SHADOW_PHASES.includes(phase);

export function formatModelCombo(selection, titleOverride) {
  const model = selection?.model;
  const title = titleOverride || MODEL_CARDS.find(({ id }) => id === model)?.title || model;
  return [title, selection?.variant, selection?.engine?.toUpperCase()].filter(Boolean).join(" · ");
}

const canonicalModelID = (id) => (id === "bge-m3" ? "m3" : id);

export const activeModelScope = (health) =>
  health?.instance_id && health.account_id && health.generation > 0
    ? [health.instance_id, health.account_id, health.generation].join("/")
    : null;

export function activeVariantSelection(active, legacy) {
  // Only the authoritative null selection establishes implicit legacy M3.
  if (active === null && legacy?.model && legacy?.engine) {
    return { model: "m3", variant: legacy.model, engine: legacy.engine };
  }
  if (!active?.model) return null;
  const model = canonicalModelID(active.model);
  const variant = !active.variant || (active.variant === "quantized" && graniteVariant(model))
    ? defaultVariantForModel(model) : active.variant;
  return { model, variant, engine: active.engine };
}

export function marksActiveVariant(active, model, variant, engine) {
  return Boolean(active?.variant && active.model === canonicalModelID(model) &&
    active.variant === variant && (engine === undefined || active.engine === engine));
}

export function probeComboKey(scope, model, variant, engine, meta) {
  return JSON.stringify([scope || "", canonicalModelID(model), variant || "", engine || "", meta?.size ?? "", meta?.path || ""]);
}

export function managedM3ApplySelection(result) {
  // The existing managed switch receipt identifies the activated pair.
  // An ordinary legacy inference probe does not establish a profile change.
  const receipt = result?.probe;
  const selection = receipt?.result?.selection;
  if (result?.fallback || receipt?.state !== "ready" || receipt.active_changed !== true ||
      canonicalModelID(selection?.model) !== "m3" || !selection.variant || !selection.engine ||
      selection.variant !== result.model || selection.engine !== result.engine) return undefined;
  return selection;
}

export async function applyLegacyEngine(engine, variant) {
  const receipt = await api("model-switch", { model: "m3", engine, variant });
  if (receipt?.operation_id) {
    const operation = await observeRuntimeSwitch(receipt, { model: "m3", engine, variant });
    return { envelope: { status: "ok", summary: operation }, result: {
      engine, model: variant, fallback: false,
      probe: { state: "ready", active_changed: true, result: { selection: { model: "m3", engine, variant } } },
    } };
  }
  const envelope = await execute("model_engine_apply", {
    engine,
    model: variant,
  });
  return { envelope, result: summary(envelope) };
}

export async function submitProfileSwitch(model, engine, variant, onAccepted) {
  const receipt = await api("model-switch", { model, engine, variant });
  const id = operationID(receipt);
  if (!id) throw new Error("Runtime model switch receipt is missing an operation ID");
  if (id !== receipt.operation_id) {
    onAccepted?.(id);
    return receipt;
  }
  const done = observeRuntimeSwitch(receipt, { model, engine, variant });
  onAccepted?.(id);
  await done;
  return { ...receipt, settled: true };
}

// profileStateSettled reports whether a switch task reached a terminal
// state, and whether that state is success. Only switch.state is authoritative:
// pending → ready | failed; the live operation phase never settles.
export function profileStateSettled(state, expectedId) {
  const { switchState } = readProfileState(state);
  if (sameOperation({ id: expectedId }, switchState)) {
    if (switchState.state === "failed") return { settled: true, failed: true };
    if (switchState.state === "ready") return { settled: true, failed: false };
  }
  return { settled: false, failed: false };
}

// waitForProfileSwitch polls model-profile-state until the switch settles or
// the deadline passes; it never reports success without a runtime receipt.
export async function waitForProfileSwitch({ expectedId, onTick, timeoutMs = 15 * 60_000 } = {}) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const state = await fetchProfileState();
    onTick?.(state);
    const verdict = profileStateSettled(state, expectedId);
    if (verdict.settled) return { ...verdict, details: readProfileState(state) };
    await new Promise((resolve) => setTimeout(resolve, 3000));
  }
  return { settled: true, failed: true, details: {}, timeout: true };
}

export { activeDownloadSession, openDownloadModal, reopenActiveDownloadModal } from "./model-download-modal.js";

// notifyFallback surfaces the runtime's real post-probe engine when the
// selected device failed verification; the wizard and models page share it so
// a fallback can never be presented as success of the chosen device. The
// probe failure cause travels in result.warning — always show it.
export function fallbackMessage(engine, result) {
  if (!result?.fallback) return "";
  const reason = result.warning ? `${i18nMessages.mda047c04c9b5e27e}${result.warning}${i18nMessages.mf2e44c6c9545f08b}` : "";
  const restored = result.engine
    ? `${result.engine.toUpperCase()} · ${result.model}`
    : `${i18nMessages.m8b1a33da0e112553}${result.model}${i18nMessages.mf2e44c6c9545f08b}`;
  return `${engine.toUpperCase()}${i18nMessages.m36536183cc74a8f9}${reason}${i18nMessages.m67d420897c7ab363}${restored}${i18nMessages.m186daccba0b7642b}`;
}

export async function applyEngineChoice({ model, engine, variant }) {
  if (isProfileModel(model)) {
    const receipt = await submitProfileSwitch(model, engine, variant);
    const verdict = receipt?.settled ? { settled: true, failed: false, details: readProfileState(await fetchProfileState()) } : await waitForProfileSwitch({ expectedId: operationID(receipt) });
    return {
      engine,
      variant,
      fallback: false,
      failed: verdict.failed,
      warning: verdict.failed
        ? verdict.timeout
          ? i18nMessages.mde475b35590ce61d
          : i18nMessages.m96cf31ee716f8903
        : "",
      details: verdict.details,
    };
  }
  const { envelope, result } = await applyLegacyEngine(engine, variant);
  const active = managedM3ApplySelection(result);
  return {
    details: { activeKnown: active !== undefined, active },
    engine: result.engine,
    variant: result.model,
    fallback: Boolean(result.fallback),
    failed: false,
    warning: fallbackMessage(engine, result),
    envelope,
  };
}
