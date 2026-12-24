"""Check or update the Git revisions shared by the terminal and desktop builds."""
import argparse
from pathlib import Path
import re
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]
CLI = Path("Cargo.toml")
HOOKS = Path("crates/roomkit-hooks/Cargo.toml")
DESKTOP = Path("desktop/Cargo.toml")
MANIFESTS = (CLI, HOOKS, DESKTOP)
LOCKS = (Path("Cargo.lock"), Path("desktop/Cargo.lock"))
SHA = re.compile("[0-9a-f]{40}")
# The one dependency at a second revision. Account tokens need roomkit-auth 0.2
# on Windows; the other systems keep the revision of roomkit-providers. Remove
# this and the alias once roomkit-providers moves to 0.2.
WINDOWS_AUTH = "roomkit-auth-windows"


def git_dependencies(manifest):
    """Include workspace, target-specific, development, build and patch tables."""
    for table in (manifest, manifest.get("workspace", {}), *manifest.get("target", {}).values()):
        for section in ("dependencies", "dev-dependencies", "build-dependencies"):
            yield from git_entries(table.get(section, {}))
    for entries in manifest.get("patch", {}).values():
        yield from git_entries(entries)


def windows_auth(manifest):
    entries = manifest.get("target", {}).get("cfg(windows)", {}).get("dependencies", {})
    return next(git_entries({"roomkit-auth": entries.get(WINDOWS_AUTH)}), None)


def git_entries(entries):
    for name, spec in entries.items():
        if name == WINDOWS_AUTH:
            continue
        if isinstance(spec, dict) and "git" in spec:
            revision = spec.get("rev", "")
            if not isinstance(revision, str) or not SHA.fullmatch(revision) or {"branch", "tag"} & spec.keys():
                raise ValueError(f"{name} needs a single full Git revision")
            yield spec.get("package", name), spec["git"], revision


def pins(files):
    revisions = {}
    for path in MANIFESTS:
        for name, url, sha in git_dependencies(tomllib.loads(files[path])):
            if revisions.setdefault(url, sha) != sha:
                raise ValueError(f"{path}: {name} uses a different revision of {url}")
    return revisions


def check(files):
    """Both lockfiles must actually select the pinned source, including patches."""
    revisions = pins(files)
    windows = windows_auth(tomllib.loads(files[CLI]))
    # Desktop consumes Code as a library. Its lock omits Code's dev dependencies.
    for lock, manifests in [(LOCKS[0], (CLI, HOOKS)), (LOCKS[1], (DESKTOP,))]:
        packages = tomllib.loads(files[lock])["package"]
        locked = {(p["name"], p.get("source")) for p in packages}
        if sum(p["name"] == "roomkit" for p in packages) != 1:
            raise ValueError(f"{lock}: expected exactly one RoomKit engine")
        for name, source in locked:
            if not source or not source.startswith("git+"):
                continue
            url = source[4:].split("?")[0].split("#")[0]
            revision = source.split("#")[-1]
            if (name, url, revision) == windows:
                continue
            if revisions.setdefault(url, revision) != revision:
                raise ValueError(f"{lock}: conflicting revision of {url} for {name}")
        for path in manifests:
            for name, url, sha in git_dependencies(tomllib.loads(files[path])):
                if (name, f"git+{url}?rev={sha}#{sha}") not in locked:
                    raise ValueError(f"{lock}: {name} from {path} is not locked to {url} at {sha}")


def revised(files, updates):
    """Replace rev fields only, preserving comments and formatting."""
    changes = {}
    expected = pins(files)
    for update in updates:
        name, _, sha = update.partition("=")
        matches = [url for url in expected if url.rsplit("/", 1)[-1] == name]
        if len(matches) != 1 or not SHA.fullmatch(sha):
            raise ValueError(f"Expected a known repository and full revision, got {update!r}")
        url = matches[0]
        if url in changes:
            raise ValueError(f"Duplicate update for {name}")
        changes[url] = sha
        expected[url] = sha
    proposed = {path: files[path] for path in MANIFESTS}
    for url, sha in changes.items():
        # Match the inline Git tables in these manifests, without reformatting
        # unrelated TOML or replacing another repository's identical SHA.
        pattern = re.compile(
            r'^(\s*[\w.-]+\s*=\s*\{[^#}\n]*\bgit\s*=\s*"' + re.escape(url)
            + r'"[^#}\n]*\brev\s*=\s*")[0-9a-f]{40}(?=")', re.MULTILINE
        )
        for path, text in proposed.items():
            proposed[path] = pattern.sub(lambda m: m[1] + sha, text)
    if pins(proposed) != expected:
        raise ValueError("Ambiguous revision replacement, no files changed")
    return proposed


def read_files(root):
    return {path: (root / path).read_text() for path in (*MANIFESTS, *LOCKS)}


def update(root, updates):
    files = read_files(root)
    proposed = revised(files, updates)
    changed = [path for path in MANIFESTS if proposed[path] != files[path]]
    if not changed:
        check(files)
        return
    builds = [DESKTOP] if changed == [DESKTOP] else [CLI, DESKTOP]
    try:
        for path in changed:
            (root / path).write_text(proposed[path])
        for path in builds:
            subprocess.run(["cargo", "metadata", "--manifest-path", str(path), "--format-version", "1"],
                           cwd=root, check=True, stdout=subprocess.DEVNULL)
        check(read_files(root))
    except (Exception, KeyboardInterrupt):
        for path in [*changed, *(manifest.with_suffix(".lock") for manifest in builds)]:
            (root / path).write_text(files[path])
        raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("updates", nargs="*", metavar="REPOSITORY=SHA")
    try:
        update(ROOT, parser.parse_args().updates)
    except (ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"{error}\n")
    print("Git revisions agree across manifests and lockfiles.")
