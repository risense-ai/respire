"""Compare a disposable structured control to authenticated #359 evidence."""

from contextlib import closing
from itertools import zip_longest
import json
from pathlib import Path
import sqlite3


def require(condition, label):
    if not condition:
        raise AssertionError(label)


def decode(text):
    def unique(pairs):
        result = dict(pairs)
        require(len(result) == len(pairs), "duplicate JSON key")
        return result

    return json.loads(text, object_pairs_hook=unique)


def expected(root, source):
    reads = decode((root / "reads.json").read_text(encoding="utf8"))
    pending = reads.pop("pending")
    payloads = {}
    for row in source.execute("SELECT * FROM memories"):
        key = row["id"]
        item = reads.pop(key)
        wire = item["wire"]
        require(all(row[name] == value for name, value in wire.items()), key)
        raw = item["raw"]
        # Frozen typed reads normalize kind/tags and supply metadata defaults.
        typed = dict(raw, id=key, kind="Context", tags=["a", "b"] if key == "split" else [])
        if key == "extension":
            require(row["memory_contract"] == 0 and row["artifact"] is None, "legacy projection")
            require(raw["memory_contract"] == 1 and "artifact" in raw, "authenticated metadata")
            typed.update(review_at=None, source_refs=[], summary=None, valid_until=None,
                         verification=None, artifact=dict(raw["artifact"], commit=None,
                                                         purpose=None, repo=None))
        require(typed == item["typed"], f"typed read {key}")
        payloads[key] = raw
    require(not reads and len(payloads) == 4, "source identities")
    rows = source.execute("SELECT * FROM sync_outbox ORDER BY seq")
    for row, item in zip(rows, pending, strict=True):
        op = item["operation"]
        for name in ("op_id", "base_rev", "parent_op_id"):
            require(row[name] == op[name], name)
        require(all(row[k] == v for k, v in op["blob"].items()), "pending envelope")
        require(row["state"] == "pending", "pending state")
        payloads[row["op_id"]] = item["raw"]
    require(len(payloads) == 6, "pending identities")
    # Only the expected side supplies known missing-field values. Keep the
    # raw artifact intact, including absent keys added by typed serialization.
    return {key: {"supersedes": "", "superseded_by": "", "memory_contract": 0,
                  "summary": None, "source_refs": [], "review_at": None,
                  "valid_until": None, "verification": None, "artifact": None, **raw}
            for key, raw in payloads.items()}


def compare(source, target, payloads):
    # SQL projection for the #368 draft. Pending storage is still undecided.
    seen = set()
    for row in target.execute("""
        SELECT version, title, kind, tags, computer, project, created_at, parent_id,
               importance, device, modified_by, payload_user AS user,
               payload_updated_at AS updated_at, content, emotion, supersedes,
               superseded_by, see_also, extensions, memory_contract, artifact,
               summary, source_refs, review_at, valid_until, verification
        FROM control
    """):
        actual = dict(row)
        key = actual.pop("version")
        require(key not in seen, "duplicate version")
        seen.add(key)
        wanted = payloads[key]
        for name, value in actual.items():
            expected = {} if name == "extensions" else wanted[name]
            if isinstance(expected, (list, dict)):
                require(type(value) is str, f"{key}.{name}")
                actual[name] = decode(value)
            else:
                require(type(value) is type(expected), f"{key}.{name}")
        extensions = actual.pop("extensions")
        require(isinstance(extensions, dict) and not actual.keys() & extensions.keys(), "extensions")
        actual.update(extensions)
        require(actual.keys() == wanted.keys(), f"fields {key}")
        for field, value in actual.items():
            # Python equates True with 1, including inside lists and objects.
            require(json.dumps(value, sort_keys=True) == json.dumps(wanted[field], sort_keys=True),
                    f"{key}.{field}")
    require(seen == payloads.keys(), "version set")

    tables = "SELECT name FROM sqlite_schema WHERE type='table'"
    names = {row[0] for row in source.execute(tables)}
    require({row[0] for row in target.execute(tables)} == names | {"control"}, "table set")
    for name in sorted(names):
        keys = source.execute("SELECT name FROM pragma_table_info(?) WHERE pk ORDER BY pk", (name,))
        order = ",".join(f'"{key[0]}"' for key in keys) or "rowid"
        query = f'SELECT * FROM "{name}" ORDER BY {order}'
        before = source.execute(query)
        after = target.execute(query)
        require(before.description == after.description, name)
        for left, right in zip_longest(before, after):
            require(left is not None and right is not None, name)
            require(all(type(a) is type(b) and a == b for a, b in zip(left, right)), name)


MUTATIONS = {
    **{f"text-null-{field}": (f"UPDATE control SET {field}='null' WHERE version='parent'",
                             f"parent.{field}") for field in ("artifact", "verification")},
    **{f"blob-{field}": (f"UPDATE control SET {field}=CAST({field} AS BLOB) WHERE version='parent'",
                        f"parent.{field}") for field in ("extensions", "see_also", "content")},
    "tail": (
        "UPDATE control SET content=substr(content,1,501) WHERE version='split'",
        "split.content",
    ),
    "kind": ("UPDATE control SET kind='context' WHERE kind=' Context '", "kind"),
    "null": (
        "UPDATE control SET artifact=json_remove(artifact,'$.future.key') WHERE version='extension'",
        "extension.artifact",
    ),
    "link": (
        "UPDATE control SET see_also='[\"a\",\"b\",\"b\"]' WHERE version='split'",
        "split.see_also",
    ),
    "nested": (
        "UPDATE control SET artifact=json_set(artifact,'$.future.extra','') WHERE version='extension'",
        "extension.artifact",
    ),
    "duplicate": (
        """UPDATE control SET artifact='{"path":"fixture","future":{"key":"bad","key":null}}'
           WHERE version='extension'""",
        "duplicate JSON key",
    ),
    "owner": ("UPDATE control SET payload_user='route' WHERE version='split'", "split.user"),
    "clock": (
        "UPDATE control SET payload_updated_at='2026-02-01T00:00:00Z' WHERE version='split'",
        "split.updated_at",
    ),
    "extension": ("UPDATE control SET extensions='{}' WHERE version='split'", "fields split"),
    "order": ("UPDATE sync_outbox SET seq=3 WHERE seq=1", "sync_outbox"),
    "parent": ("UPDATE sync_outbox SET parent_op_id=NULL WHERE seq=2", "sync_outbox"),
    "pending": ("DELETE FROM sync_outbox WHERE seq=2", "sync_outbox"),
}


def exercise(root):
    uri = (root / "source.db").as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True)) as source, closing(sqlite3.connect(":memory:")) as target:
        source.row_factory = target.row_factory = sqlite3.Row
        payloads = expected(root, source)
        source.backup(target)
        sql = Path(__file__).with_name("control.sql").read_text(encoding="utf8")
        target.execute(sql, {"ascii": "x" * 501 + "tail", "unicode": "\u96ea" * 501 + "tail"})
        compare(source, target, payloads)
        tables = source.execute("SELECT count(*) FROM sqlite_schema WHERE type='table'").fetchone()[0]
        print(f"Clean control matched four heads, two pending versions and {tables} source tables")
        for label, (mutation, reason) in MUTATIONS.items():
            target.execute("BEGIN")
            try:
                require(target.execute(mutation).rowcount == 1, "mutation cardinality")
                try:
                    compare(source, target, payloads)
                except AssertionError as error:
                    require(str(error) == reason or str(error).endswith("." + reason), str(error))
                    print("Rejected", label)
                else:
                    raise AssertionError(f"Missed {label}")
            finally:
                target.rollback()
        compare(source, target, payloads)
        print("Restored clean control matched")
