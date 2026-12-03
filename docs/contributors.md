# Contributor policy

Treat outside code as untrusted until reviewed. Familiar authors, passing CI,
small diffs, and generated files are not substitutes for inspection.

## Look for harm first

Before running an external PR, perform these five checks:

1. **Read the whole execution path.** Inspect the diff, dependency and lockfile
   changes, setup hooks, build scripts, test helpers, and CI workflows. Check
   generated or vendored changes against their inputs. Identify what will run.
2. **Look for secrets leaving the machine.** Check network calls, telemetry,
   uploads, shell commands, environment reads, credential access, and logs.
   Reject unexpected access to tokens, SSH keys, keyrings, or private profiles.
3. **Look for destructive or persistent effects.** Check filesystem writes,
   recursive deletion, symlink/reparse handling, migrations, process control,
   autostart, services, permissions, and changes outside the working copy.
4. **Check the trust boundary.** Trace untrusted input into commands, paths,
   deserialization, HTML, and database writes. Confirm validation, escaping,
   authorization, and fail-closed handling of unreadable state.
5. **Choose a contained run.** Use a disposable worktree and temporary profiles,
   synthetic data, minimal permissions, and no production credentials. Provision
   dependencies deliberately; keep tests offline. Confirm cleanup before running.

If any step is unclear, stop execution and resolve it through inspection or
maintainer review. Do not approve or run a contribution merely to see what it does.

## Review and responsibility

Authors explain the goal, affected behavior, and exact verification results.
Reviewers check safety first, then correctness, compatibility, and maintainability.
Use [code standards](code-standards.md) and [subsystem ownership](subsystems/README.md).
Agents follow the same rules and must disclose unavailable checks.

Do not post private data in public Issues. Report suspected vulnerabilities
privately through the repository's Security tab. Keep third-party notices and
comply with [LICENSE](../LICENSE) and [commercial terms](../COMMERCIAL-LICENSE.md).

## Credit contributors

Credit actual co-authors in the commit message body with their agreed identity:

```text
Co-authored-by: Contributor Name <author@example.invalid>
```

Obtain consent before publishing a person's name or email. Use their requested
public or no-reply address. Do not invent identities or credit a reviewer as an
author without a real contribution. Describe automated assistance honestly;
it does not transfer responsibility for the change away from the author.
