"""Replay the #359 ledger against the published fixture and native Runtime storage."""

from collections import defaultdict
from contextlib import closing
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
RUNTIME = ROOT / "apps/runtime"
CRATES = RUNTIME / "crates"
BASE = "410c3cc0668ca59e51dc4dd81ba10db7a62a7ae2"
GOLDEN = HERE.parent / "respire-1x-synthetic.db"
DIGEST = "a081b149521d3dd516fdda50bc744249293fb30990e3b98d1ee392189fe02c9d"


def equal(label, actual, expected):
    if actual != expected:
        raise ValueError(f"{label}: observed {actual!r}, expected {expected!r}")


def rows(document, heading, width):
    section = document.split(f"## {heading}\n", 1)[1].split("\n## ", 1)[0]
    lines = [line for line in section.splitlines() if line.startswith("|")]
    if len(lines) <= 2:
        raise ValueError(f"Empty {heading}")
    for line in lines[2:]:
        cells = [value.strip() for value in line.strip("|").split("|")]
        if len(cells) != width or not all(cells):
            raise ValueError(f"Incomplete {heading} classification: {line}")
        yield cells


def columns(document, section):
    result = defaultdict(list)
    for table, fields, owner, retention in rows(document, section, 4):
        result[table].extend(fields.split())
    return result


def check_columns(db, expected):
    tables = {name for name, in db.execute("SELECT name FROM sqlite_schema WHERE type='table'")}
    equal("tables", tables, set(expected))
    for table in tables:
        actual = db.execute('SELECT name, "notnull" FROM pragma_table_xinfo(?) ORDER BY cid', (table,))
        equal(table, [name if required else name + "?" for name, required in actual], expected[table])


def schema(path, marker, ledger, historical=False):
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        equal("integrity", db.execute("PRAGMA quick_check").fetchall(), [("ok",)])
        equal("version", db.execute("PRAGMA user_version").fetchone(), (marker,))
        expected = columns(ledger, "Common catalog")
        triggers = [name for names, owner, effect in rows(ledger, "Trigger effects", 3)
                    for name in names.split()]
        if historical:
            for table, column, trigger, owner, rule in rows(ledger, "Historical variants", 5):
                expected[table].append(column)
                if trigger != "none":
                    triggers.append(trigger)
        check_columns(db, expected)
        objects = {(kind, name, table): sql.replace("\r\n", "\n") if sql else sql
                   for kind, name, table, sql in db.execute("SELECT type,name,tbl_name,sql FROM sqlite_schema")}
        equal("triggers", sorted(name for kind, name, _ in objects if kind == "trigger"), sorted(triggers))
        return objects


def compare_objects(old, new):
    equal("schema objects", old.keys(), new.keys())
    for key in old:
        equal(key, new[key], old[key])


def source(relative):
    return (CRATES / relative).read_text(encoding="utf-8")


def additional_shapes(ledger):
    diary = re.search(r'const CACHE_SCHEMA: &str = "([^"]+)"', source("app/src/diary.rs"))[1]
    with closing(sqlite3.connect(":memory:")) as db:
        db.executescript(diary)
        for name in ("snapshot", "snapshot/backup_archive", "snapshot/backup_export_stage"):
            sql = re.search(r'DROP TABLE IF EXISTS snapshot_key_check; CREATE TABLE snapshot_key_check[^"]+',
                            source(f"app/src/{name}.rs"))[0]
            db.executescript(sql)
            check_columns(db, columns(ledger, "Additional shapes"))


def fields(text, name):
    # The pinned declarations use named fields without nested inline structs.
    body = re.search(rf"(?:struct |enum ){name}(?:<'a>)? \{{(.*?)\n\}}", text, re.S)[1]
    return field_list(body)


def field_list(body):
    body = re.sub(r"//[^\n]*", "", body)
    body = re.sub(r"#\[.*?\]", "", body, flags=re.S)
    result = []
    for part in re.split(r",(?![^<>]*>)", body):
        if part.strip():
            key, value = part.strip().removeprefix("pub ").split(":", 1)
            result.append((key, value.strip()))
    return result


def check_registers(ledger):
    records = list(rows(ledger, "Local register payloads", 4))
    for path, name, keys, retention in records:
        text = source(path)
        if name == "WriteReceipt":
            body = text.split("let receipt = json!({")[1].split("});")[0]
            actual = re.findall(r'"(\w+)"\s*:', body)
            equal(name, actual, [key.rstrip("?") for key in keys.split()])
            public = text.split("fn public_receipt")[1].split("Ok(receipt)")[0]
            equal("public receipt", re.findall(r'"(\w+)"', public),
                  [key for key in actual if key not in {"snapshot", "parent_id", "fingerprint"}])
        else:
            actual = [key + ("?" if ty.startswith("Option<") else "") for key, ty in fields(text, name)]
            equal(name, actual, keys.split())
    equal("local register records", len(records), 14)


def check_payload(wire, protocol, metadata, existing):
    mapping = list(rows(wire, "PayloadV2", 4))
    equal("PayloadV2", fields(protocol, "PayloadV2"), [(key, ty) for key, ty, _, _ in mapping])
    additions = {"supersedes", "superseded_by", "see_also", "content", "emotion",
                 "payload_user", "payload_updated_at", "extensions"}
    destinations = [target for _, _, target, _ in mapping]
    equal("new destinations", set(destinations) - existing - {"flatten"}, additions)
    equal("one authority per field", len(set(destinations)), len(mapping))
    for key, _, target, _ in mapping:
        expected = {"user": "payload_user", "updated_at": "payload_updated_at",
                    "metadata": "flatten", "unknown_fields": "extensions"}.get(key, key)
        equal(key, target, expected)

    variants = dict(re.findall(r"(\w+) \{([^{}]*)\}", metadata.split("pub enum Evidence {")[1].split("\n}")[0]))
    nested = list(rows(wire, "Encrypted metadata", 3))
    expected_types = ["MemoryMeta", "SourceRef", "Artifact", "Verification", "Scope",
                      *("Evidence." + name.lower() for name in variants), "ConfirmedBy"]
    equal("metadata shapes", [name for name, _, _ in nested], expected_types)
    for name, keys, location in nested:
        shape = field_list(variants[name.split(".")[1].title()]) if "." in name else fields(metadata, name)
        equal(name, [key for key, _ in shape], keys.split())
        if name == "MemoryMeta":
            equal("metadata SQL columns", set(keys.split()) - existing, set())
            equal("custom serializer", re.findall(r'map.serialize_entry\("(\w+)"', metadata), keys.split())


def check_dtos(wire, remote, transport):
    shapes = {}
    for version, name, keys, meaning in rows(wire, "V1 and V2 types", 4):
        actual = fields(remote if version == "V1" else transport, name)
        equal(name, [key + ("?" if ty.startswith("Option<") else "") for key, ty in actual], keys.split())
        shapes[version, name] = keys.split()
    for version, text in [("V1", remote), ("V2", transport)]:
        declarations = re.findall(r"^struct (\w+)" if version == "V1" else r"^pub struct (\w+)", text, re.M)
        equal(version, declarations, [name for group, name in shapes if group == version])
    return shapes


def check_senders(wire):
    mapped = {path: (int(sends), int(calls)) for path, sends, calls, owner in
              rows(wire, "Adjacent HTTP boundaries", 4)}
    observed = {}
    for crate in ("protocol", "storage", "app", "commands"):
        for path in (CRATES / crate / "src").rglob("*.rs"):
            if path.name.endswith("_tests.rs"):
                continue
            text = path.read_text(encoding="utf-8")
            sends = len(re.findall(r"\.send_json\s*\(", text))
            calls = len(re.findall(r"\.call\s*\(\s*\)", text))
            if sends or calls:
                observed[path.relative_to(CRATES).as_posix()] = sends, calls
    equal("HTTP sources", sorted(observed), sorted(mapped))
    for path, counts in observed.items():
        equal(path, counts, mapped[path])
    return len(observed)


def check_routes(wire, remote):
    adapters = list(rows(wire, "Routes", 5))
    implementation = remote.split("impl MemoryTransport for RemoteTransport {")[1]
    methods = dict(re.findall(r"^    fn (\w+)(\(.*?^    \})", implementation, re.M | re.S))
    equal("adapters", set(methods), {row[2] for row in adapters})
    equal("distinct route bindings", len({tuple(row[:3]) for row in adapters}), len(adapters))
    for method, path, name, request, reply in adapters:
        body = methods[name]
        if name == "pull_v2":
            body = body.replace("{endpoint}", path.split("/")[-1])
        if method.lower() + "(" not in body or '"{}' + path + '"' not in body:
            raise ValueError(f"Unmatched {method} {path} in {name}")
        if reply not in body:
            raise ValueError(f"Unknown response for {name}")
        if method == "POST" and name != "forget" and request.split()[-1] not in body:
            raise ValueError(f"Unknown request for {name}")
    if '"{}/pull?since={n}"' not in methods["fetch_rev"]:
        raise ValueError("Missing incremental V1 pull")
    paths = set(re.findall(r'"\{\}(/[^"?]+)', remote))
    paths.remove("/v2/{endpoint}")
    paths.update("/v2/" + item for item in re.findall(r'"(snapshot|pull)"', methods["pull_v2"]))
    equal("endpoints", paths, {row[1] for row in adapters})
    for name, variable in [("put", "memory"), ("put_batch", "m")]:
        body = re.search(r"PushReq \{([^}]+)\}", methods[name])[1]
        expected = [(key, "&" + variable + "." + key) for key in ("id", "ciphertext", "nonce")]
        expected.extend([("embedding_enc", '""'), ("updated_at", f"&{variable}.updated_at"),
                         ("deleted", f"{variable}.deleted")])
        equal(name, field_list(body), expected)
    if 'json!({ "items": items })' not in methods["put_batch"] or 'json!({"id": id})' not in methods["forget"]:
        raise ValueError("Unexpected V1 body")
    if "Err(404) => return self.put_batch_fallback(memories)" not in methods["put_batch"] or "self.put(m)?" not in remote:
        raise ValueError("Missing single-item fallback")
    for name in ("push_v2", "resolve_conflicts"):
        if "serde_json::to_value(request)" not in methods[name]:
            raise ValueError(f"Unclassified request in {name}")
    for name in ("pull_v2", "fetch_resolutions"):
        equal(name, re.findall(r'\.query\("(\w+)"', methods[name]), ["epoch", "after", "until"])
    return len(adapters)


def check_blob(wire, protocol, request, shapes):
    modes = defaultdict(list)
    for mode, keys, target in rows(wire, "StoredMemory", 3):
        modes[mode].extend(keys.split())
    equal("StoredMemory", [key for key, _ in fields(protocol, "StoredMemory")], modes["wire"] + modes["skip"])
    body = protocol.split("pub struct StoredMemory {")[1].split("\n}")[0]
    equal("skipped projections", re.findall(r"#\[serde\(skip\)\]\s+pub (\w+)", body), modes["skip"])
    equal("request", sorted(request), sorted(shapes["V2", "PushRequest"]))
    operation, = request["items"]
    equal("operation", sorted(operation), sorted(key.rstrip("?") for key in shapes["V2", "Operation"]))
    equal("blob allowlist", sorted(operation["blob"]), sorted(modes["wire"]))
    equal("blob values", operation["blob"], dict(id="synthetic", user="outer", ciphertext="synthetic-body",
          nonce="synthetic-nonce", embedding_enc="", updated_at="2026-01-01T00:00:00Z", deleted=False))
    equal("unknown base", operation["base_rev"], None)
    equal("no predecessor", operation["parent_op_id"], None)


def prepare_historical(directory):
    path = directory / "historical.db"
    shutil.copyfile(GOLDEN, path)
    with closing(sqlite3.connect(path)) as db:
        db.executescript("""
            ALTER TABLE memories ADD COLUMN when_to_use TEXT;
            ALTER TABLE memories ADD COLUMN superseded_by TEXT;
            ALTER TABLE query_log ADD COLUMN hit_ids TEXT;
            ALTER TABLE query_log ADD COLUMN hit_scores TEXT;
        """)


def prepare_push(directory):
    # Compile the private DTO with its serde attributes and the single-item constructor.
    remote = source("app/src/transport/remote.rs")
    declaration = next(block for block in remote.split("\n\n") if "struct PushReq<'a>" in block)
    constructor = re.search(r"PushReq \{[^}]+\}", remote)[0]
    renamed = declaration.replace("PushReq", "RenamedPushReq").replace(
        "    id:", '    #[serde(rename = "local_title")]\n    id:', 1)
    (directory / "push.rs").write_text(f"""{{
        use serde::Serialize;
        {declaration}
        {renamed}
        ({constructor}, Renamed{constructor})
    }}""", encoding="utf-8")


def native(directory):
    equal("released fixture", sha256(GOLDEN.read_bytes()).hexdigest(), DIGEST)
    prepare_historical(directory)
    prepare_push(directory)
    manifest = directory / "Cargo.toml"
    shutil.copyfile(RUNTIME / "Cargo.lock", directory / "Cargo.lock")
    manifest.write_text(f'''[package]
name="inventory362"
version="0.1.0"
edition="2021"
[[bin]]
name="inventory362"
path="{(HERE / 'probe.rs').as_posix()}"
[dependencies]
respire_storage={{path="{(CRATES / 'storage').as_posix()}"}}
anyhow="1"
serde={{version="1",features=["derive"]}}
serde_json="1"
''', encoding="utf-8")
    env = os.environ.copy()
    env.setdefault("CARGO_HOME", str(Path.home() / ".cargo"))
    env.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))
    env.update(HOME=str(directory), USERPROFILE=str(directory), RSRS_DATA_DIR=str(directory),
               CARGO_TARGET_DIR=str(directory / "target"))
    subprocess.run(["cargo", "run", "--offline", "--quiet", "--manifest-path", str(manifest)],
                   cwd=directory, env=env, check=True)


def reject(label, action):
    try:
        action()
    except ValueError:
        return
    raise AssertionError(f"Accepted mutation: {label}")


def verify(directory):
    ledger = (HERE / "catalog.md").read_text(encoding="utf-8")
    wire = (HERE / "wire.md").read_text(encoding="utf-8")
    witness = directory / "released.db"
    shutil.copyfile(GOLDEN, witness)
    old = schema(witness, 0, ledger)
    historical = directory / "historical.db"
    schema(historical, 1, ledger, historical=True)
    fresh = schema(directory / "fresh.db", 1, ledger)
    compare_objects(old, fresh)
    additional_shapes(ledger)
    check_registers(ledger)
    common = columns(ledger, "Common catalog")
    existing = {key.rstrip("?") for key in common["memories"]}
    protocol = source("protocol/src/lib.rs")
    metadata = source("protocol/src/metadata.rs")
    remote = source("app/src/transport/remote.rs")
    check_payload(wire, protocol, metadata, existing)
    shapes = check_dtos(wire, remote, source("storage/src/transport/protocol.rs"))
    push, renamed = json.loads((directory / "v1.json").read_bytes())
    allowed = sorted(shapes["V1", "PushReq"])
    equal("serialized PushReq", sorted(push), allowed)
    reject("V1 serde rename", lambda: equal("serialized PushReq", sorted(renamed), allowed))
    count = check_routes(wire, remote)
    senders = check_senders(wire)
    request = json.loads((directory / "push.json").read_bytes())
    check_blob(wire, protocol, request, shapes)

    for field in ("when_to_use?", "superseded_by?", "hit_ids?", "hit_scores?",
                  "memory_revision_when_to_use_update", "memory_revision_superseded_by_update"):
        incomplete = ledger.replace(f"| {field} |", "| none |")
        reject(field, lambda: schema(historical, 1, incomplete, historical=True))
    reject("missing column", lambda: schema(witness, 0, ledger.replace("embedding?", "")))
    reject("missing retention owner", lambda: columns(ledger.replace("| Audit |", "| |"), "Common catalog"))
    altered = fresh.copy()
    altered["trigger", "sync_capture_insert", "memories"] += " -- changed"
    reject("trigger body", lambda: compare_objects(old, altered))
    reject("unknown payload", lambda: check_payload(wire, protocol.replace("pub struct PayloadV2 {",
           "pub struct PayloadV2 { pub extra: String,"), metadata, existing))
    reject("duplicate destination", lambda: check_payload(wire.replace("| payload_user |", "| title |"),
           protocol, metadata, existing))
    reject("V1 leak", lambda: check_routes(wire, remote.replace("&m.id,", "&m.local_title,")))
    reject("single fallback leak", lambda: check_routes(wire, remote.replace("&memory.id,", "&memory.local_title,")))
    request["items"][0]["blob"]["local_title"] = "unexpected"
    reject("V2 leak", lambda: check_blob(wire, protocol, request, shapes))
    print(f"PASS v0/v1: {len(common)} tables, {sum(map(len, common.values()))} columns, "
          f"{sum(k[0] == 'index' for k in old)} indexes, {sum(k[0] == 'trigger' for k in old)} triggers, "
          "3 auxiliary tables, 14 local register shapes")
    print(f"PASS {len(fields(protocol, 'PayloadV2'))} payload fields, 10 metadata shapes, "
          f"{len(shapes)} sync DTOs, {count} route bindings, {senders} HTTP source files, "
          "4 historical columns, 2 historical triggers, 15 rejected mutations, 0 unclassified inputs")


if __name__ == "__main__":
    subprocess.run(["git", "diff", "--exit-code", "--quiet", BASE, "--", "apps/runtime/crates"],
                   cwd=ROOT, check=True)
    with tempfile.TemporaryDirectory(dir=HERE) as tmp:
        native(Path(tmp))
        verify(Path(tmp))
