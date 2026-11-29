#!/usr/bin/env node
// Idempotent GitHub Project v2 status sync. Pass --apply to write and --project to select a board.

import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { ACTIVE_CARD_REPO, ARCHIVED_CARD_REPO, fetchAllCards } from "./lib/cards.mjs";

const OWNER = "risense-ai";
const PROJECT_TITLE = "Respire Transformation (001-006)";
const ARCHIVED_ISSUE_PREFIX = `https://github.com/${ARCHIVED_CARD_REPO}/issues/`;
const LIST_OPTIONS = ["--owner", OWNER, "--limit", "2147483647", "--format", "json"];

export function parseBoardArgs(args) {
  const { values } = parseArgs({ args, options: { apply: { type: "boolean" }, project: { type: "string" } } });
  const preferredNumber = values.project === undefined ? undefined : Number(values.project);
  if (preferredNumber !== undefined &&
      (!/^\d+$/.test(values.project) || !Number.isSafeInteger(preferredNumber) || preferredNumber < 1)) {
    throw new Error("--project requires a positive integer.");
  }
  return { apply: values.apply ?? false, preferredNumber };
}

export function selectProject(projects, preferredNumber) {
  const project = projects.find(({ number }) => number === Number(preferredNumber ?? 1));
  if (project) return project;
  if (preferredNumber !== undefined) throw new Error(`Project #${preferredNumber} not found under ${OWNER}.`);
  return projects.find(({ title }) => title === PROJECT_TITLE);
}

export function targetStatusName(item) {
  if (item.state === "closed") return "Done";
  if (item.labels.has("agent:in-progress") || item.labels.has("agent:verify")) return "In Progress";
  return "Todo";
}

function fetchIssues(gh, repo, filter) {
  return JSON.parse(gh(["api", "--paginate", "--slurp", `repos/${repo}/issues?${filter}&per_page=100`]))
    .flat().filter((issue) => !issue.pull_request);
}

export function fetchGuardrailIssues(gh) {
  return fetchIssues(gh, ACTIVE_CARD_REPO, "state=all&labels=guardrail").map((issue) => ({
    ref: `${ACTIVE_CARD_REPO}#${issue.number}`,
    number: issue.number,
    title: issue.title,
    state: issue.state,
    url: issue.html_url,
    labels: new Set(issue.labels.map(({ name }) => name)),
  }));
}

export function collectSyncTargets(gh) {
  const { cards } = fetchAllCards(gh, [ACTIVE_CARD_REPO]);
  const targets = new Map(cards.map((card) => [card.url, card]));
  for (const issue of fetchGuardrailIssues(gh)) {
    if (!targets.has(issue.url)) targets.set(issue.url, issue);
  }
  return [...targets.values()];
}

export function buildStatusUpdates(items, targets, archivedIssues) {
  const statuses = new Map(targets.map((issue) => [issue.url, targetStatusName(issue)]));
  for (const issue of archivedIssues) {
    if (issue.state === "closed" && issue.html_url.startsWith(ARCHIVED_ISSUE_PREFIX)) {
      statuses.set(issue.html_url, "Done");
    }
  }
  const updates = [];
  for (const item of items) {
    const url = item.content?.url;
    const status = statuses.get(url);
    if (status && item.status !== status) updates.push({ id: item.id, url, status });
  }
  return updates;
}

function runGh(args) {
  return execFileSync("gh", args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], maxBuffer: 32 * 1024 * 1024 });
}

function main() {
  const { apply, preferredNumber } = parseBoardArgs(process.argv.slice(2));
  const ghJson = (args) => JSON.parse(runGh(["project", ...args]));
  const { projects } = ghJson(["list", "--closed", ...LIST_OPTIONS]);
  let project = selectProject(projects, preferredNumber);
  if (!project && !apply) {
    console.log(`[dry-run] Would create org Project "${PROJECT_TITLE}" under ${OWNER}.`);
    return;
  }

  const targets = collectSyncTargets(runGh);
  if (project) {
    console.log(`Using existing Project #${project.number}: ${project.url}`);
  } else {
    project = ghJson(["create", "--owner", OWNER, "--title", PROJECT_TITLE, "--format", "json"]);
    console.log(`Created Project #${project.number}: ${project.url}`);
  }

  const number = String(project.number);
  const listItems = () => ghJson(["item-list", number, ...LIST_OPTIONS]).items;
  const items = listItems();
  const existingUrls = new Set(items.map((item) => item.content?.url));
  const archivedIssues = items.some((item) => item.content?.url?.startsWith(ARCHIVED_ISSUE_PREFIX))
    ? fetchIssues(runGh, ARCHIVED_CARD_REPO, "state=closed")
    : [];
  const additions = targets.filter((issue) => !existingUrls.has(issue.url));

  if (!apply) {
    for (const issue of additions) console.log(`[dry-run] Would add ${issue.ref} (${issue.title})`);
    for (const { url, status } of buildStatusUpdates(items, targets, archivedIssues)) {
      console.log(`[dry-run] Would set ${url} to ${status}.`);
    }
    console.log("Dry-run check complete. Pass --apply to execute sync.");
    return;
  }

  const { fields } = ghJson(["field-list", number, ...LIST_OPTIONS]);
  const statusField = fields.find(({ name }) => name === "Status");
  const options = new Map(statusField?.options?.map(({ name, id }) => [name, id]));
  if (!project.id || !statusField?.id || ["Todo", "In Progress", "Done"].some((status) => !options.get(status))) {
    throw new Error(`Project #${number} must have a Status field with Todo, In Progress, and Done options.`);
  }
  for (const issue of additions) {
    runGh(["project", "item-add", number, "--owner", OWNER, "--url", issue.url]);
  }

  const updates = buildStatusUpdates(additions.length ? listItems() : items, targets, archivedIssues);
  for (const { id, status } of updates) {
    runGh([
      "project", "item-edit", "--id", id, "--project-id", project.id,
      "--field-id", statusField.id, "--single-select-option-id", options.get(status),
    ]);
  }
  const archivedCount = updates.filter(({ url }) => url.startsWith(ARCHIVED_ISSUE_PREFIX)).length;
  console.log(`Project #${number} sync complete: added ${additions.length}, updated status ${updates.length} (${archivedCount} archived issues set to Done).`);
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  try {
    main();
  } catch (error) {
    const message = String(error.stderr || error.message).trim();
    if (/(?:missing required scopes|required scopes to execute|requires .*following scopes)/i.test(message) &&
        /\b(?:read:)?project\b/i.test(message)) {
      console.error(message);
      console.error("GitHub Project sync requires read:project for reads and project for writes.");
      process.exitCode = 2;
    } else {
      console.error(`Project sync failed: ${message}`);
      process.exitCode = 1;
    }
  }
}
