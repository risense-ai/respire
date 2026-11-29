import assert from "node:assert/strict";
import test from "node:test";
import {
  buildStatusUpdates,
  collectSyncTargets,
  fetchGuardrailIssues,
  parseBoardArgs,
  selectProject,
  targetStatusName,
} from "./sync-project-board.mjs";

const activeRepo = "risense-ai/respire";
const archivedRepo = "risense-ai/respire-resources";

function issue(number, repo = activeRepo, state = "open", labels = []) {
  return { number, html_url: `https://github.com/${repo}/issues/${number}`, title: `Issue #${number}`, state, labels };
}

test("prefer Project #1 even if it was renamed, then fall back to the old title", () => {
  const renamed = { number: 1, title: "Renamed board" };
  const legacy = { number: 7, title: "Respire Transformation (001-006)" };
  assert.equal(selectProject([legacy, renamed]), renamed);
  assert.equal(selectProject([legacy]), legacy);
  assert.equal(selectProject([]), undefined);
  assert.equal(selectProject([legacy, renamed], "7"), legacy);
});

test("reject missing explicit projects and invalid project numbers", () => {
  assert.deepEqual(parseBoardArgs([]), { apply: false, preferredNumber: undefined });
  const options = parseBoardArgs(["--apply", "--project", "4"]);
  assert.deepEqual(options, { apply: true, preferredNumber: 4 });
  assert.throws(() => selectProject([{ number: 1 }], options.preferredNumber), /Project #4.*not found/);
  assert.throws(() => selectProject([{ number: 7, title: "Respire Transformation (001-006)" }], 1), /Project #1.*not found/);
  assert.throws(() => parseBoardArgs(["--project"]));
  assert.throws(() => parseBoardArgs(["--project", "-1"]));
  for (const invalid of ["0", "2.5", "1e2", "9007199254740992"]) {
    assert.throws(() => parseBoardArgs(["--project", invalid]), /positive integer/);
  }
});

test("collect active cards and guardrail issues from all pages, deduplicated by URL", () => {
  const guardrail = { name: "guardrail" };
  const active = [128, 129, 130, 131].map((number) => ({
    ...issue(number),
    body: `<!-- respire-card\nid: CARD-${number}\nchange: 008\nmilestone: M8\n-->`,
  }));
  const open = issue(135, activeRepo, "open", [guardrail]);
  const closed = issue(136, activeRepo, "closed", [guardrail]);
  const other = issue(137);
  const pull = { ...issue(138), pull_request: {} };
  const gh = (args) => {
    assert.deepEqual(args.slice(0, 3), ["api", "--paginate", "--slurp"]);
    const endpoint = new URL(args[3], "https://api.github.com/");
    assert.equal(endpoint.pathname, `/repos/${activeRepo}/issues`);
    assert.equal(endpoint.searchParams.get("state"), "all");
    if (endpoint.searchParams.has("labels")) {
      assert.equal(endpoint.searchParams.get("labels"), "guardrail");
      return JSON.stringify([[active[0], open, pull], [closed]]);
    }
    return JSON.stringify([active, [open, closed, other]]);
  };
  assert.deepEqual(fetchGuardrailIssues(gh).map(({ number, state }) => [number, state]), [
    [128, "open"], [135, "open"], [136, "closed"],
  ]);
  const targets = collectSyncTargets(gh);
  assert.deepEqual(targets.map(({ number }) => number), [128, 129, 130, 131, 135, 136]);
  assert.equal(targets[0].meta.id, "CARD-128");
  assert.equal(targetStatusName(targets.at(-1)), "Done");
});

test("map issue state and progress labels to board statuses", () => {
  assert.equal(targetStatusName({ state: "closed", labels: new Set(["agent:verify"]) }), "Done");
  for (const label of ["agent:in-progress", "agent:verify"]) {
    assert.equal(targetStatusName({ state: "open", labels: new Set([label]) }), "In Progress");
  }
  assert.equal(targetStatusName({ state: "open", labels: new Set(["guardrail"]) }), "Todo");
});

test("plan updates only for matching active issues or closed archive issues on the board", () => {
  const boardItem = (id, number, repo, status) => ({ id, content: { url: issue(number, repo).html_url }, status });
  const archived = [
    issue(54, archivedRepo, "closed"), issue(55, archivedRepo, "closed"),
    issue(56, archivedRepo, "closed"), issue(57, archivedRepo),
  ];
  const active = { url: issue(135).html_url, state: "open", labels: new Set(["agent:verify"]) };
  const items = [
    boardItem("archive-54", 54, archivedRepo, "Todo"),
    boardItem("archive-55", 55, archivedRepo, "Done"),
    boardItem("archive-open", 57, archivedRepo, "Todo"),
    boardItem("other-54", 54, "risense-ai/other", "Todo"),
    boardItem("active-135", 135, activeRepo, "Todo"),
    { id: "draft" },
  ];
  assert.deepEqual(buildStatusUpdates(items, [active], archived), [
    { id: "archive-54", url: archived[0].html_url, status: "Done" },
    { id: "active-135", url: active.url, status: "In Progress" },
  ]);
});
