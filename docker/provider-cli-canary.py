"""Checks the newest release of each AI CLI before it is pinned in docker/Dockerfile.

  resolve          Print the Docker build arguments for the newest Claude Code, Codex, OpenCode and
                   Cursor releases (versions and linux/amd64 and linux/arm64 checksums) and write a
                   version table to the step summary. Needs GH_TOKEN to list the GitHub releases.
  flags IMAGE      Check that each CLI in IMAGE still accepts every flag its provider passes.
  pin FILE         Write the build arguments in FILE (resolve's output) into docker/Dockerfile's
                   pins, and print the CLIs whose version changed.

No step reads credentials or calls a model.
"""

import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
CLAUDE_RELEASES = "https://storage.googleapis.com/claude-code-dist-86c565f3-f756-42ad-8dfa-d59b1c096819/claude-code-releases"


def fetch(url, binary=False, data=None):
    request = urllib.request.Request(url, data=data, headers={"User-Agent": "opencodereview-provider-cli-canary"})
    if "api.github.com" in url and os.environ.get("GH_TOKEN"):
        request.add_header("Authorization", "Bearer " + os.environ["GH_TOKEN"])
    with urllib.request.urlopen(request, timeout=120) as response:
        body = response.read()
    return body if binary else body.decode()


def sha256(url):
    return hashlib.sha256(fetch(url, binary=True)).hexdigest()


def newest_stable(releases, prefix):
    # The highest X.Y.Z release, not the one GitHub marks latest: a project can mark an older
    # maintenance release latest after a newer major (OpenCode marked v1.19.5 after v2.2.6).
    pattern = re.compile(re.escape(prefix) + r"(\d+)\.(\d+)\.(\d+)")
    versions = [
        tuple(map(int, match.groups()))
        for release in releases
        if not release["draft"] and not release["prerelease"]
        and (match := pattern.fullmatch(release["tag_name"]))
    ]
    if not versions:
        sys.exit(f"No stable release tagged {prefix}X.Y.Z")
    return ".".join(map(str, max(versions)))


RELEASES_QUERY = """
query($owner: String!, $name: String!, $after: String) {
  repository(owner: $owner, name: $name) {
    releases(first: 100, after: $after, orderBy: {field: CREATED_AT, direction: DESC}) {
      nodes { tagName isDraft isPrerelease }
      pageInfo { hasNextPage endCursor }
    }
  }
}
"""


def latest_github(repository, prefix, pages=5):
    # GraphQL asks only for tags and flags: REST release pages carry every release body and time out.
    # Several pages, so a long prerelease series cannot push every stable release off the first.
    if not os.environ.get("GH_TOKEN"):
        sys.exit("GH_TOKEN is required: GitHub's GraphQL API refuses anonymous requests")
    owner, name = repository.split("/")
    releases, after = [], None
    for _ in range(pages):
        body = json.dumps({"query": RELEASES_QUERY, "variables": {"owner": owner, "name": name, "after": after}})
        response = json.loads(fetch("https://api.github.com/graphql", data=body.encode()))
        if response.get("errors") or not (response.get("data") or {}).get("repository"):
            sys.exit(f"Could not list the releases of {repository}: {response.get('errors') or 'no such repository'}")
        page = response["data"]["repository"]["releases"]
        releases += [
            {"tag_name": node["tagName"], "draft": node["isDraft"], "prerelease": node["isPrerelease"]}
            for node in page["nodes"]
        ]
        if not page["pageInfo"]["hasNextPage"]:
            break
        after = page["pageInfo"]["endCursor"]
    return newest_stable(releases, prefix)


def latest_cursor():
    # Cursor's install script names its current release; each tarball has its checksum beside it.
    script = fetch("https://cursor.com/install")
    match = re.search(r"downloads\.cursor\.com/lab/(\d{4}\.\d{2}\.\d{2}-[0-9a-f]{7,40})/", script)
    if not match:
        sys.exit("Cursor's install script names no release")
    version = match.group(1)
    checksums = []
    for platform in ["x64", "arm64"]:
        checksum = fetch(f"https://downloads.cursor.com/lab/{version}/linux/{platform}/agent-cli-package.tar.gz.sha256").split()[0]
        if not re.fullmatch(r"[0-9a-f]{64}", checksum):
            sys.exit(f"Cursor {version} has no linux-{platform} checksum")
        checksums.append(checksum)
    return version, *checksums


def pinned():
    dockerfile = (ROOT / "docker/Dockerfile").read_text()
    return dict(re.findall(r"^ARG (\w+_CLI_VERSION)=(\S+)$", dockerfile, re.M))


def resolve():
    claude = fetch(f"{CLAUDE_RELEASES}/latest").strip()
    codex = latest_github("openai/codex", "rust-v")
    opencode = latest_github("anomalyco/opencode", "v")
    cursor, cursor_amd64, cursor_arm64 = latest_cursor()
    manifest = json.loads(fetch(f"{CLAUDE_RELEASES}/{claude}/manifest.json"))
    codex_release = f"https://github.com/openai/codex/releases/download/rust-v{codex}"
    opencode_release = f"https://github.com/anomalyco/opencode/releases/download/v{opencode}"
    # The build uses the amd64 arguments; the arm64 ones keep every pin of a bump consistent.
    args = {
        "CLAUDE_CLI_VERSION": claude,
        "CLAUDE_CLI_SHA256_AMD64": manifest["platforms"]["linux-x64"]["checksum"],
        "CLAUDE_CLI_SHA256_ARM64": manifest["platforms"]["linux-arm64"]["checksum"],
        "CODEX_CLI_VERSION": codex,
        "CODEX_CLI_SHA256_AMD64": sha256(f"{codex_release}/codex-x86_64-unknown-linux-musl.tar.gz"),
        "CODEX_CLI_SHA256_ARM64": sha256(f"{codex_release}/codex-aarch64-unknown-linux-musl.tar.gz"),
        "CODEX_CODE_MODE_HOST_SHA256_AMD64": sha256(f"{codex_release}/codex-code-mode-host-x86_64-unknown-linux-musl.tar.gz"),
        "CODEX_CODE_MODE_HOST_SHA256_ARM64": sha256(f"{codex_release}/codex-code-mode-host-aarch64-unknown-linux-musl.tar.gz"),
        "OPENCODE_CLI_VERSION": opencode,
        "OPENCODE_CLI_SHA256_AMD64": sha256(f"{opencode_release}/opencode-linux-x64.tar.gz"),
        "OPENCODE_CLI_SHA256_ARM64": sha256(f"{opencode_release}/opencode-linux-arm64.tar.gz"),
        "CURSOR_CLI_VERSION": cursor,
        "CURSOR_CLI_SHA256_AMD64": cursor_amd64,
        "CURSOR_CLI_SHA256_ARM64": cursor_arm64,
    }
    current = pinned()
    rows = ["| CLI | Pinned | Newest |", "| --- | --- | --- |"]
    for name in ["CLAUDE", "CODEX", "OPENCODE", "CURSOR"]:
        key = name + "_CLI_VERSION"
        mark = "" if current.get(key) == args[key] else " (new)"
        rows.append(f"| {name.title()} | {current.get(key, '?')} | {args[key]}{mark} |")
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a") as file:
            file.write("## Provider CLI releases\n\n" + "\n".join(rows) + "\n")
    print("\n".join(rows), file=sys.stderr)
    for key, value in args.items():
        print(f"{key}={value}")


def pin(path):
    # Only the pins resolve prints, each an existing `ARG NAME=value` line, so a changed
    # Dockerfile fails loudly instead of gaining a pin the build never reads.
    args = {}
    for line in pathlib.Path(path).read_text().splitlines():
        name, _, value = line.partition("=")
        if not re.fullmatch(r"[A-Z0-9_]+_(CLI_VERSION|SHA256_(AMD64|ARM64))", name) or not re.fullmatch(r"[0-9A-Za-z.\-]+", value):
            sys.exit(f"Not a CLI pin: {line!r}")
        args[name] = value
    dockerfile = ROOT / "docker/Dockerfile"
    text = dockerfile.read_text()
    before = pinned()
    for name, value in args.items():
        text, count = re.subn(rf"^ARG {name}=\S+$", f"ARG {name}={value}", text, flags=re.M)
        if count != 1:
            sys.exit(f"docker/Dockerfile has no single ARG {name}")
    dockerfile.write_text(text)
    for key, version in pinned().items():
        if before.get(key) != version:
            print(f"{key.removesuffix('_CLI_VERSION').title()} {before.get(key)} -> {version}")


def provider_flags(name):
    source = (ROOT / f"backend/src/providers/{name}.rs").read_text().split("#[cfg(test)]")[0]
    return sorted(set(re.findall(r'"(--[a-z][a-z-]*)"', source)))


def run(image, *command, entrypoint=None, env=(), stdin=None, timeout=60):
    args = ["docker", "run", "--rm", "-i", "-e", "HOME=/tmp/home", *[part for pair in env for part in ("-e", pair)]]
    if entrypoint:
        args += ["--entrypoint", entrypoint]
    result = subprocess.run([*args, image, *command], input=stdin, text=True, capture_output=True, timeout=timeout)
    return result.returncode, result.stdout + result.stderr


def flags(image):
    # The help screen of the subcommand each provider runs.
    help_commands = {
        "claude": ["claude", "--help"],
        "codex": ["codex", "exec", "--help"],
        "opencode": ["opencode", "run", "--help"],
        # Cursor hides the flags that keep it to the review (`--disable-auto-update`, ...) from its
        # help, so its bundle is searched instead.
        "cursor": ["sh", "-c", "cat /opt/cursor/bin/*.js | grep -o -- '--[a-z][a-z-]*' | sort -u"],
    }
    failures = []
    for name, command in help_commands.items():
        _, output = run(image, "sh", "-c", 'mkdir -p "$HOME" && exec "$@"', "sh", *command, entrypoint="")
        expected = provider_flags(name)
        missing = [flag for flag in expected if not re.search(re.escape(flag) + r"(?![a-z-])", output)]
        print(f"{'FAIL' if missing else 'PASS'} {name}: {len(expected) - len(missing)}/{len(expected)} flags in {' '.join(command)}")
        if missing:
            failures.append(f"{name} no longer lists {', '.join(missing)}")
    if failures:
        sys.exit("\n".join(failures))


if __name__ == "__main__":
    command = sys.argv[1] if len(sys.argv) > 1 else ""
    if command == "resolve":
        resolve()
    elif command in ("flags", "pin") and len(sys.argv) == 3:
        globals()[command](sys.argv[2])
    else:
        sys.exit(__doc__)
