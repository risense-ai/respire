"""Run the #364 oracle from the worktree root with cached Runtime dependencies."""

import hashlib
import os
from pathlib import Path
import subprocess
import tempfile

from compare import exercise

HERE = Path(__file__).resolve().parent
BASE = "410c3cc0668ca59e51dc4dd81ba10db7a62a7ae2"
WRITER_SHA256 = "54d742af04e466477970fd4146f6ae235e1f7eb66463dd60eb2be8c2c1761926"


def generate(root):
    if not (os.environ.get("ORT_LIB_PATH") or os.environ.get("ORT_LIB_LOCATION")):
        raise RuntimeError("Set ORT_LIB_PATH to the cached native ONNX Runtime directory")
    if os.name == "nt" and not os.environ.get("RSRS_WINML_PACKAGE"):
        raise RuntimeError("Set RSRS_WINML_PACKAGE to the cached WinML 2.4.89 package")
    writer = (HERE.parent / "writer-359.rs").read_text(encoding="utf8")
    if hashlib.sha256(writer.encode()).hexdigest() != WRITER_SHA256:
        raise ValueError("Review the changed #363 writer before inserting capture")
    archive = root / "source.tar"
    subprocess.run(["git", "archive", "-o", archive, BASE, "apps/runtime", "apps/core",
                    "contracts", "packages"], check=True)
    subprocess.run(["tar", "-xf", archive, "-C", root], check=True)
    runtime = root / "apps/runtime"
    auth = runtime / "crates/app/src/auth"
    body = writer.removesuffix("    Ok(())\n}\n")
    capture = (HERE / "oracle_359.rs").read_text(encoding="utf8")
    (auth / "oracle.rs").write_text(body + '''
    capture(&reopened, &keys, entry)?;
    drop(reopened);
    let output = std::path::PathBuf::from(std::env::var("ORACLE_359_OUTPUT")?);
    std::fs::copy(path, output.join("source.db"))?;
    Ok(())
}
''' + capture, encoding="utf8")
    with (auth / "runtime_library.rs").open("a", encoding="utf8") as module:
        module.write('\n#[cfg(test)] #[path = "oracle.rs"] mod oracle;\n')

    profile = root / "profile"
    data = profile / "data"
    data.mkdir(parents=True)
    env = dict(os.environ, HOME=str(profile), USERPROFILE=str(profile), RSRS_DATA_DIR=str(data),
               TEMP=str(profile), TMP=str(profile), TMPDIR=str(profile), ORACLE_359_OUTPUT=str(root),
               ORT_SKIP_DOWNLOAD="1", CARGO_TARGET_DIR=str(root.parent / "build"),
               CARGO_PROFILE_TEST_DEBUG="0")
    env.setdefault("CARGO_HOME", str(Path.home() / ".cargo"))
    env.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))
    subprocess.run(["cargo", "test", "--offline", "--locked", "--manifest-path",
                    runtime / "Cargo.toml", "-p", "respire_app", "--lib",
                    "auth::runtime_library::oracle::writer_359_characterization", "--", "--exact"],
                   check=True, env=env)


if __name__ == "__main__":
    target = HERE / "target"
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target) as folder:
        generate(Path(folder))
        exercise(Path(folder))
