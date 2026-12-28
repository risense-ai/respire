# Preview #363 historical package roster

**HOLD · 2026-12-28 · Windows x64 · task/roster363.** Independent review pending.
The baseline is [#359][baseline]. This inventory extends the [reader receipts](legacy-readers.md)
and corrects their earliest observed V1 client. The [acceptance matrix][matrix] requires
all supported families, the oldest V1 client, #359 and the packaged Preview candidate.

## Support boundary

The [rollout guide][rollout] preserves V1 cursors and replacement replies.
The [server router][router] handles both protocols. Neither specifies a minimum
package version. Retain the full observed superset until the support owner confirms
the floor. A missing package or unresolved build identity blocks qualification.

- **V1 only.** The earliest observed publication was the Linux x64 npm package
  on 2026-09-06. Its launcher and payload share gitHead
  `a3d77f092852d127f53610cd0bf82fcd12b9cdf6`. Check [single push and cursor pull][early]
  and [dirty-row clearing][dirty]. Include 0.1.2 and 0.2.0 before the first
  [GitHub release v0.2.1][first]. [v0.2.42][last] still uses single push.
- **Negotiated V2.** [v0.2.43][dual] probes capabilities and supports V2 batch,
  V1 batch and single fallback. npm gitHeads ecd3289a and a0c70f08 show the same
  transition. [v0.2.44][conflict] adds conflict resolution. Preserve negotiated V2.
- **Monolithic readers.** Include predecessor 1.0.0 desktop and CLI through
  1.0.6-dev.16. Retain npm 1.0.6-dev.37034009625, the [dual-protocol Respire CLI][cli]
  and the [1.0.21-dev.4 app dependency][app].
- **Split entry points.** Pair [CLI dev.6][thin] with [Runtime dev.17](README.md).
  Include split 1.x and 2.x previews, Client2 0.x and 2.x, and monorepo 2.x stable
  and preview packages. Record the actual Runtime selected by each thin client.

## First observed packages by platform

GitHub columns use publication time in the component feed. Versions omit the v prefix.
A dash marks an unobserved predecessor package. Confirm Linux npm libc from the payload.

| Target | Predecessor npm | 1memory raw | 1memory desktop | respire-cli raw | respire-runtime raw and tar.gz |
| --- | --- | --- | --- | --- | --- |
| Linux x64 GNU | 0.1.0 | 0.2.1 | DEB 0.2.18, RPM 0.2.24 | 1.0.6-dev.37036634228 | 1.0.21-dev.1 |
| Linux ARM64 GNU | 0.2.1 | 0.2.1 | DEB and RPM 0.2.24 | 1.0.6-dev.37036634228 | 1.0.21-dev.1 |
| Linux x64 and ARM64 musl | - | - | - | 1.0.6-dev.37036634228 | 1.0.21-dev.1 |
| Windows x64 | 0.2.1 | 0.2.1 | Setup 0.2.18 | 1.0.6-dev.37036634228 | 1.0.21-dev.1 |
| Windows ARM64 | 0.2.24 | 0.2.24 | Setup 0.2.24 | 1.0.6-dev.37036634228 | 1.0.21-dev.1 |
| macOS ARM64 | 0.2.1 | 0.2.1 | DMG 0.2.18 | 1.0.6-dev.37036634228 | 1.0.21-dev.1 |
| macOS x64 | - | - | - | 1.0.20-dev.14 | 1.0.21-dev.2 |

[Client2][desktop] v0.1.0 includes both architectures on all three operating systems.
Windows setup and Mac ARM64 DMG appear at v2.0.0-dev.3. The first versioned
@rsrsai/macos-x64 package is 1.0.20-dev.13. Keep [launcher aliases][npm], raw binaries,
companion archives, desktop bundles and bootstrap installers distinct. Verify the
architecture and hash of each installed reader separately.

## Package anchors

The first two rows use npm SHA-512 integrity. GitHub rows use asset SHA-256.
Windows x64 anchors connect the family transitions to the existing probes.
The feed digests below cover every published platform and package in scope.

| Feed | Version | Asset | Digest |
| --- | --- | --- | --- |
| npm:@fslong520/1memory-cli | 0.1.0 | tarball | sha512-xCp1wueUsMFxUmTrTr25LntQYEbHM3K1kRQOOVk63KVaLGUTr83KVI/Bd7qzRZq3LXdEX0fTPTkjpFQ8w+l0IA== |
| npm:@fslong520/1memory-cli-linux-x64 | 0.1.0 | tarball | sha512-iR7Jdkiz69flmVkAUrEHtSk/Xgj21KvETC3wBCLpAYOa1Zzl0j3EEMstHOBjWSQUlCWO5lRvB+exaxc5F80Iyg== |
| one-memory/1memory | v0.2.1 | 1memory-x86_64-pc-windows-msvc.exe | 50f3e3d60a37eed2b7d8d048029077bccf3613914ed92350e6c1a32d6c55e70a |
| one-memory/1memory | v0.2.42 | 1memory-x86_64-pc-windows-msvc.exe | ecb2890564c6e82d0dcb58b12ef1dbd4bdd3572c7a0a45a554bac761061966ed |
| one-memory/1memory | v0.2.43 | 1memory-x86_64-pc-windows-msvc.exe | aff8843607596af98209958b95fabb349baf4c4fea0cdadcc0ed4798bcf79c9d |
| one-memory/1memory | v0.2.44 | 1memory-x86_64-pc-windows-msvc.exe | afb4902a36ca93e7b7bd5e3a7d8aa03e3e0d32aa5a8524c5f7c6df99b1b7de20 |
| one-memory/1memory-releases | v1.0.1 | 1memory-x86_64-pc-windows-msvc.exe | 79e8fb3a414e202a2536ee93c12de582b528935f1a43d576f05ccb63b0ec6be3 |
| one-memory/1memory-releases | v1.0.6-dev.16 | 1memory-x86_64-pc-windows-msvc.exe | 05144693b6e87429144879fff8b2c78db8cbc4438de5f51f17fb0725d2edbad8 |
| risense-ai/respire-cli | v1.0.6-dev.37036634228 | rsrs-x86_64-pc-windows-msvc.exe | 3041f924bfed5103cc0695a6621ff7400aec88aba05e74d0dd5c5402499b5d26 |
| risense-ai/respire-cli | v1.0.7 | rsrs-x86_64-pc-windows-msvc.exe | c708bc5317cb1e29f4640550995b0656fb661439a1e554155a383a0fc849ac64 |
| risense-ai/respire-cli | v1.0.21-dev.4 | rsrs-x86_64-pc-windows-msvc.exe | 85d78a6efffd5ae3b0d49255a503e91ad357d92364bce3b1ffe1edcdf795a086 |
| risense-ai/respire-cli | v1.0.21-dev.6 | rsrs-x86_64-pc-windows-msvc.exe | c3f340948683dcc8416468d742ba2d8a3279169730f79823c67093681860c146 |
| risense-ai/respire-cli | v2.0.0-dev.3 | rsrs-x86_64-pc-windows-msvc.exe | c484f2259f29db7eb4499656d8750ea18ca230ade33f7cbc5a9b812cf09b740d |
| risense-ai/respire-runtime | v1.0.21-dev.17 | rsrs-runtime-x86_64-pc-windows-msvc.exe | ce42f64781e736759bcb23860979a3e8bcec997514c24e2907d3ddc206f13c8a |
| risense-ai/respire-runtime | v2.0.0-dev.1 | rsrs-runtime-x86_64-pc-windows-msvc.exe | c8b5beee2fb4d6db5feb4d7146f818436a4c23b56b036d54b979bd248f0f3a97 |
| risense-ai/respire-client2 | v0.1.0 | respire-windows-amd64.exe | 8e89cc9a9ccad7fc2e2af95bb9f679194d27bcc7115714b4d86f94ad56d4be75 |
| risense-ai/respire-client2 | v2.0.0-dev.3 | respire-windows-amd64.exe | 359e7bce9ffc92399a65e0e21caa56fbf28c845ebe19dece779e9aa2275f0f0a |
| risense-ai/respire | runtime-v2.0.0 | rsrs-runtime-x86_64-pc-windows-msvc.exe | 4e5ae5fe89b506ced0deae847baa700de37485abbbd061a59ec7e5a0c9c1ae60 |
| risense-ai/respire | runtime-v2.0.4 | rsrs-runtime-x86_64-pc-windows-msvc.exe | feb1534f62f68fd611583f4be5481820c0f5c68c05e68ce5797e0efb902c30c9 |
| risense-ai/respire | runtime-v2.0.5-dev.1 | rsrs-runtime-x86_64-pc-windows-msvc.exe | 700509bd42fc1b28d3ec7227a9e1000db61ff0875bf83905bb38dedb194ff1a1 |
| risense-ai/respire | cli-v2.0.0 | rsrs-x86_64-pc-windows-msvc.exe | e375479e02dd0a48f12e18019ca3a8e6fa670307814420c69f137e2cd22993e7 |
| risense-ai/respire | client2-v2.0.0 | respire-windows-amd64.exe | 6d0ced911def589b682c4e917f6d9332a55f6a5982c31abd53605c87a028869d |

## Frozen feeds

The snapshot includes **415 published releases and 6,264 assets** across ten GitHub
feeds, plus **1,275 registry versions** across 22 npm packages. Counts include
previews, mirrors, sidecars and registry placeholders. The [raw CSV](legacy-releases.csv)
matched 1,226 executable hashes across 183 rows. Empty feeds establish visibility
at collection time only. A mirror tag can point to distribution metadata.

Each digest covers sorted compact JSON for one feed. GitHub rows contain tag,
release ID, publication time, channel, tag commit and sorted asset triples
(name, asset ID, SHA-256). npm rows contain version, gitHead and tarball integrity.
A missing source revision is recorded as a dash. The npm feeds include all optional
platform dependencies across the four launcher histories.

| Feed | Releases or versions | Assets | SHA-256 |
| --- | ---: | ---: | --- |
| npm:@1memory/cli | 44 | - | 662cb20d21215e7257a6263ffc5ec21b6306c6988a2a1f23d797f25c51feada6 |
| npm:@1memory/cli-darwin-arm64 | 44 | - | c06589b2cf1e7b04fba622e5a2567b707af0f6ce189ab10797bbbadea0a8499c |
| npm:@1memory/cli-linux-arm64 | 44 | - | a8aae66a07f522399060026244117ad0c9e049cad8805bfce53ff579cd308798 |
| npm:@1memory/cli-linux-x64 | 44 | - | 39301ce50efd93974418493b36b046b146f732bbd3b10a993ba6a5bbe7da086f |
| npm:@1memory/cli-win32-arm64 | 43 | - | 1358f997d1c097462fbf6f0231c3533d51c35c25ab715bdceb8d99c6b0654a8a |
| npm:@1memory/cli-win32-x64 | 44 | - | 279e34410c877766415b6d260a8f609936e15d14f14c21fc76b18d53b0db227a |
| npm:@fslong520/1memory-cli | 24 | - | 683b1a3309b1fcac65bfefb04b6926b54372594613605467f3702dfd50ebeef5 |
| npm:@fslong520/1memory-cli-darwin-arm64 | 21 | - | 7b5db9ada88a3c371cadfc871682461476f0fe85e92676f04851135d9ba21916 |
| npm:@fslong520/1memory-cli-linux-arm64 | 21 | - | a8dc46287408b2d1a2e63b29bde8441805113b3088c0de9d2f53846f5432f2bf |
| npm:@fslong520/1memory-cli-linux-x64 | 24 | - | 27bcbee719dd46f0e75c35e4b7e4a80a8ec8d2b12009df2e4b91b06d3e035368 |
| npm:@fslong520/1memory-cli-win32-arm64 | 16 | - | 3729b9b72b588d105d66cbd2a07fa5abf9ccfd056c76453e4c0c629c3ef6de7f |
| npm:@fslong520/1memory-cli-win32-x64 | 21 | - | a456075ffa897eafb3efd193f4da2b121980f43843fcc972d25229adfb6e08f7 |
| npm:@rsrsai/cli | 78 | - | f46299948714762abaec6efb7e422e26c7a14e9e617cdef675e7dcb32e7e1eb1 |
| npm:@rsrsai/linux-arm64 | 83 | - | 629dde044e49bd572f6da9139cf158431ee58763645344c2a7f2e4508e39bd06 |
| npm:@rsrsai/linux-arm64-gnu | 85 | - | 6a64534e7d9f6eebe191582e36e34e638f730190a0c55441d6fdd7b48461e967 |
| npm:@rsrsai/linux-x64 | 112 | - | 81392d6c5f8dccf7ce2a58a5479b968ae46791d549abb6a7d2c7bd07dfb21c56 |
| npm:@rsrsai/linux-x64-gnu | 113 | - | 92da72cdac6c68bf15d8f74b90154b39e9c80f3918c04cd6141705f7efd0bc89 |
| npm:@rsrsai/macos-arm64 | 112 | - | 1dde008ae30b22c0a44d53197de387b89ded19a0798f27ecba056f1f0d6f2f7c |
| npm:@rsrsai/macos-x64 | 28 | - | 2db8c02c16c458abe0a0fe15c910aaacbe158b9823b77cbe20201babbdb6851e |
| npm:@rsrsai/win-arm64 | 84 | - | ffc07f6ba2483f261f34278cff702d27de4be68373009fc458e6a09e515d0325 |
| npm:@rsrsai/win-x64 | 111 | - | 30b57cc8eff421b3dfb68ce800cede11f208255a4fff0812aa871b9a01ca569d |
| npm:rsrs-cli | 79 | - | 20937ee7c3ae8676bdd7ca73376ee277a8cfe0c23bd1a897e3042c70116bf6de |
| one-memory/1memory | 27 | 284 | 319726dd2117c09ffbb01105359a9055860ceb217f8260e6d6dd83bc933bf286 |
| one-memory/1memory-cli | 0 | 0 | 4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945 |
| one-memory/1memory-client | 0 | 0 | 4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945 |
| one-memory/1memory-releases | 59 | 442 | 945395ae293e78a978ca03efa0c615f06576e7a8db0fda34148b58c810b4b9d6 |
| risense-ai/respire | 47 | 926 | 1b228423633c2ec8571c1c92d675ab1c67d79aa3176734c5e4537e8a24ba34a7 |
| risense-ai/respire-cli | 107 | 1904 | 589371f09447d7b3e49a326699d9cf27a60aa816bf2f063a7068b726664edb1c |
| risense-ai/respire-client | 0 | 0 | 4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945 |
| risense-ai/respire-client2 | 85 | 929 | 7cc6170217d12a8866b3a77153132c6bf050a4ca4e97d4bb2b30de33e4233a4a |
| risense-ai/respire-releases | 40 | 687 | a3f8217b8cbef90fcaacceb2ac35520e700b28f754294e364d61c7957da9c07d |
| risense-ai/respire-runtime | 50 | 1092 | 7ee464ab56f3fefb021924994b80b08d0e785d3900c84ac01ec8b3bdac2ff351 |

## Reproduce and check

From the repository root, use PowerShell, Python 3.10+ and authenticated gh with
read access to the listed feeds. The command checks current metadata against the
snapshot. Append --list after $file to print canonical records for comparison.
A new publication, removal, changed tag or changed digest requires reconciliation.
Keep this snapshot for retries and review additions before updating the baseline.

~~~powershell
$file = 'test-cases/fixtures/db/support-roster.md'
$source = (Get-Content -Raw $file) -split '~~~python\r?\n', 2
($source[1] -split '~~~', 2)[0] | py -3 -B - $file
~~~

~~~python
import hashlib
import json
import subprocess
import sys
from pathlib import Path
from urllib.request import urlopen


def api(repo, endpoint):
    url = f"repos/{repo}/{endpoint}?per_page=100"
    pages = subprocess.check_output(["gh", "api", "--paginate", "--slurp", url])
    return [item for page in json.loads(pages) for item in page]


def github(repo):
    tags = {t["name"]: t["commit"]["sha"] for t in api(repo, "tags")}
    rows = []
    for release in api(repo, "releases"):
        tag = release["tag_name"]
        if release["draft"] or tag.startswith(("sdk-", "model-")):
            continue
        assets = []
        for asset in release["assets"]:
            algorithm, digest = asset["digest"].split(":")
            if algorithm != "sha256" or len(bytes.fromhex(digest)) != 32:
                raise ValueError((repo, tag, asset["name"]))
            assets.append([asset["name"], asset["id"], digest])
        channel = "preview" if release["prerelease"] else "stable"
        rows.append([tag, release["id"], release["published_at"], channel,
                     tags.get(tag, "-"), sorted(assets)])
    return sorted(rows)


def npm(package):
    with urlopen("https://registry.npmjs.org/" + package, timeout=30) as response:
        versions = json.load(response)["versions"]
    return sorted([version, item.get("gitHead") or "-", item["dist"]["integrity"]]
                  for version, item in versions.items())


def table(heading):
    section = document.split("## " + heading + "\n", 1)[1].split("\n## ", 1)[0]
    lines = [line for line in section.splitlines() if line.startswith("| ")]
    for line in lines[2:]:
        yield line.strip("| ").split(" | ")


document = Path(sys.argv[1]).read_text(encoding="utf-8")
feeds = {}
errors = []
for feed, count, assets, digest in table("Frozen feeds"):
    if feed.startswith("npm:"):
        rows = npm(feed[4:])
        files = "-"
    else:
        rows = github(feed)
        files = str(sum(len(row[-1]) for row in rows))
    feeds[feed] = rows
    data = json.dumps(rows, separators=(",", ":")).encode("ascii")
    observed = (str(len(rows)), files, hashlib.sha256(data).hexdigest())
    if observed != (count, assets, digest):
        errors.append((feed, observed))
    if "--list" in sys.argv:
        print(feed, data.decode("ascii"))

anchors = list(table("Package anchors"))
for feed, version, filename, digest in anchors:
    matches = [row for row in feeds[feed] if row[0] == version]
    if feed.startswith("npm:"):
        hashes = [row[2] for row in matches]
    else:
        hashes = [h for row in matches for name, _, h in row[-1] if name == filename]
    if hashes != [digest]:
        errors.append((feed, version, filename, hashes))

if errors or len(feeds) != 32 or len(anchors) != 22:
    raise SystemExit(f"Mismatch: {len(feeds)} feeds, {len(anchors)} anchors, {errors}")
print("PASS: 32 feeds, 22 package anchors", file=sys.stderr)
~~~

## Evidence limits

The [coordinator replay][replay] used Windows x64 #359 debug and published
runtime-v2.0.5-dev.1 against isolated server fb370b2a49193db64d2530c9af9a2a3895fd231c.
PostgreSQL 16.16 schema 10, loopback, mail disabled. Capabilities were [1, 2],
100 items and 1,048,576 bytes. Missing endpoints were simulated for fallback.

| Debug build | SHA-256 |
| --- | --- |
| #359 Runtime | 8510290dfa9fcb9904012bbb882163c8222cf040793d956c7e48372078d11ea7 |
| Isolated server | 0e32c01336d38e53e00e1dfb4c57aef2139a8dd563d9eecca81436e8c7e4bf3f |

[Writer observations][writer] cover a library probe. Package bytes, installation,
execution, deployment parity, old-only and mixed edits, rejection and pending history
remain UNTESTED by this collector. Require independent replay with fresh synthetic
profiles and pin the Preview candidate separately when available.

[baseline]: https://github.com/risense-ai/respire/commit/410c3cc0668ca59e51dc4dd81ba10db7a62a7ae2
[matrix]: ../../../openspec/changes/adopt-plaintext-local-sqlite/acceptance.md#L48
[rollout]: https://github.com/one-memory/1memory/blob/9149f89bd4b6b795a28b5ec637ef063c95993a62/docs/sync-v2-rollout.md#L45-L62
[router]: https://github.com/risense-ai/respire-server/blob/fb370b2a49193db64d2530c9af9a2a3895fd231c/service/src/http/sync.rs
[early]: https://github.com/one-memory/1memory/blob/a3d77f092852d127f53610cd0bf82fcd12b9cdf6/src/transport/remote.rs
[dirty]: https://github.com/one-memory/1memory/blob/a3d77f092852d127f53610cd0bf82fcd12b9cdf6/src/sync.rs
[first]: https://github.com/one-memory/1memory/blob/9878e22672374c6ef9b2bfa2d87919e32d23847d/memory/src/transport/remote.rs
[last]: https://github.com/one-memory/1memory/blob/a20f4df3e57c13f248e4d64bb1c259e74aeafd1a/cli/src/transport/remote.rs
[dual]: https://github.com/one-memory/1memory/blob/c49ce8f5bd76a3d03b83871b6439328002bb6239/cli/src/transport/remote.rs
[conflict]: https://github.com/one-memory/1memory/blob/c046b3d2be00313898b5e32cad53665c96867c71/cli/src/transport/remote.rs
[cli]: https://github.com/risense-ai/respire-cli/blob/ea5015df651dd0bcc225b6176f2d343e061b4479/crates/app/src/transport/remote.rs
[app]: https://github.com/risense-ai/respire-cli/blob/b564052f43e6d0414fbad1ab98cf4f18877bb676/cli/Cargo.toml
[thin]: https://github.com/risense-ai/respire-cli/blob/425f397db2a64347d3d27fa93db630fad6b9b520/cli/Cargo.toml
[desktop]: https://github.com/risense-ai/respire-cli/issues/163
[npm]: ../../../apps/cli/npm/README.md
[replay]: https://github.com/risense-ai/respire/issues/363#issuecomment-8138606364
[writer]: https://github.com/risense-ai/respire/issues/363#issuecomment-8138413432
