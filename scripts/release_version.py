#!/usr/bin/env python3
"""Deterministic SemVer release planner and 4-file lockstep version bumper for OutWriter."""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

SEMVER_RE = re.compile(r"^v?(\d+)\.(\d+)\.(\d+)$")
SEMVER_FULL_RE = re.compile(
    r"^v?(?P<ver>\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?)$"
)
CONVENTIONAL_HEADER_RE = re.compile(
    r"^(?P<type>[a-z]+)(?:\([^)\r\n]*\))?(?P<breaking>!)?:\s+.+"
)
SQUASH_PR_SUBJECT_RE = re.compile(r"\(#\d+\)\s*$")
BREAKING_FOOTER_RE = re.compile(r"^(?:BREAKING CHANGE|BREAKING-CHANGE):\s+.+", re.MULTILINE)
WORKSPACE_CRATES = ("outwriter-cli", "outwriter-desktop", "outwriter-engine")


def parse_semver(raw: str) -> tuple[int, int, int]:
    match = SEMVER_RE.match(raw.strip())
    if not match:
        raise ValueError(f"Invalid SemVer version: {raw!r}")
    return int(match.group(1)), int(match.group(2)), int(match.group(3))


def format_semver(parts: tuple[int, int, int]) -> str:
    return f"{parts[0]}.{parts[1]}.{parts[2]}"


def bump_semver(parts: tuple[int, int, int], level: str) -> tuple[int, int, int]:
    major, minor, patch = parts
    if level == "major":
        return (major + 1, 0, 0)
    if level == "minor":
        return (major, minor + 1, 0)
    if level == "patch":
        return (major, minor, patch + 1)
    raise ValueError(f"Unsupported bump level: {level!r}")


def _is_Automated_bump_message(msg: str) -> bool:
    first = msg.strip().splitlines()[0].strip() if msg.strip() else ""
    return first.startswith("chore: bump version to ") or first.startswith("chore(release):")


def _classify_commits(commits: list[str], major: int) -> str | None:
    has_breaking = False
    has_feat = False
    has_patch = False

    for raw_commit in commits:
        msg = raw_commit.strip()
        if not msg or _is_Automated_bump_message(msg):
            continue
        if BREAKING_FOOTER_RE.search(msg):
            has_breaking = True
        lines = msg.splitlines()
        subject = lines[0].strip()
        candidate_headers = [subject]
        if subject.startswith("Merge ") or SQUASH_PR_SUBJECT_RE.search(subject):
            for body_line in lines[1:]:
                stripped = body_line.strip()
                if stripped.startswith("* "):
                    candidate_headers.append(stripped[2:].strip())

        for header in candidate_headers:
            match = CONVENTIONAL_HEADER_RE.match(header)
            if not match:
                continue
            commit_type = match.group("type")
            if match.group("breaking"):
                has_breaking = True
            if commit_type == "feat":
                has_feat = True
            elif commit_type in {"fix", "perf", "refactor"}:
                has_patch = True

    if has_breaking:
        return "minor" if major == 0 else "major"
    if has_feat:
        return "patch" if major == 0 else "minor"
    if has_patch:
        return "patch"
    return None


def compute_bump(
    commits: list[str],
    current_version: str,
    head_message: str,
    head_tags: list[str],
    bump_override: str = "auto",
) -> dict[str, str]:
    override = (bump_override or "auto").strip().lower()
    if override not in {"auto", "patch", "minor", "major", "none"}:
        raise ValueError(f"Invalid bump_override: {bump_override!r}")

    no_release = {
        "should_release": "false",
        "release_version": "",
        "release_tag": "",
    }

    if override == "none":
        return {**no_release, "reason": "bump_override is none"}

    current_parts = parse_semver(current_version)

    if override in {"patch", "minor", "major"}:
        next_version = format_semver(bump_semver(current_parts, override))
        return {
            "should_release": "true",
            "release_version": next_version,
            "release_tag": f"v{next_version}",
            "reason": f"manual {override} override",
        }

    semver_head_tags = [t for t in head_tags if SEMVER_RE.match(t.strip())]
    if semver_head_tags:
        return {**no_release, "reason": f"HEAD already tagged ({semver_head_tags[0]})"}

    if "[skip release]" in head_message.lower():
        return {**no_release, "reason": "HEAD contains [skip release]"}

    if _is_Automated_bump_message(head_message):
        return {**no_release, "reason": "HEAD is an automated version bump commit"}

    level = _classify_commits(commits, major=current_parts[0])
    if level is None:
        return {**no_release, "reason": "no release-triggering commits since last tag"}

    next_version = format_semver(bump_semver(current_parts, level))
    return {
        "should_release": "true",
        "release_version": next_version,
        "release_tag": f"v{next_version}",
        "reason": f"auto {level} bump from {format_semver(current_parts)}",
    }


def read_workspace_version(repo_root: Path) -> str:
    cargo_toml = (repo_root / "Cargo.toml").read_text(encoding="utf-8")
    section_match = re.search(
        r"(?ms)^\[workspace\.package\]\s*\n(.*?)(?=^\[|\Z)",
        cargo_toml,
    )
    if not section_match:
        raise RuntimeError("Missing [workspace.package] section in Cargo.toml")
    ver_match = re.search(r'(?m)^version\s*=\s*"([^"]+)"', section_match.group(1))
    if not ver_match:
        raise RuntimeError("Missing version in [workspace.package] of Cargo.toml")
    return format_semver(parse_semver(ver_match.group(1)))


def apply_version_to_repo(repo_root: Path, new_version: str) -> str:
    full_match = SEMVER_FULL_RE.match(new_version.strip())
    if not full_match:
        raise ValueError(f"Invalid SemVer version: {new_version!r}")
    normalized = full_match.group("ver")

    # 1. Cargo.toml ([workspace.package] version only)
    cargo_toml_path = repo_root / "Cargo.toml"
    cargo_toml = cargo_toml_path.read_text(encoding="utf-8")

    def _replace_workspace_pkg(match: re.Match[str]) -> str:
        header, body = match.group(1), match.group(2)
        updated_body, count = re.subn(
            r'(?m)^(version\s*=\s*)"[^"]+"',
            rf'\1"{normalized}"',
            body,
            count=1,
        )
        if count != 1:
            raise RuntimeError("Failed to update version under [workspace.package] in Cargo.toml")
        return f"{header}{updated_body}"

    updated_cargo_toml, section_count = re.subn(
        r"(?ms)^(\[workspace\.package\]\s*\n)(.*?)(?=^\[|\Z)",
        _replace_workspace_pkg,
        cargo_toml,
        count=1,
    )
    if section_count != 1:
        raise RuntimeError("Could not locate [workspace.package] in Cargo.toml")
    cargo_toml_path.write_text(updated_cargo_toml, encoding="utf-8")

    # 2. Cargo.lock (strictly workspace crates only)
    cargo_lock_path = repo_root / "Cargo.lock"
    cargo_lock = cargo_lock_path.read_text(encoding="utf-8")
    for crate_name in WORKSPACE_CRATES:
        pattern = re.compile(
            rf'(?m)^(\[\[package\]\]\r?\nname = "{re.escape(crate_name)}"\r?\nversion = )"[^"]+"'
        )
        cargo_lock, count = pattern.subn(rf'\1"{normalized}"', cargo_lock)
        if count != 1:
            raise RuntimeError(f"Expected exactly 1 Cargo.lock package entry for {crate_name}, found {count}")
    cargo_lock_path.write_text(cargo_lock, encoding="utf-8")

    # 3. apps/desktop/package.json & 4. apps/desktop/src-tauri/tauri.conf.json
    for rel_json in ("apps/desktop/package.json", "apps/desktop/src-tauri/tauri.conf.json"):
        json_path = repo_root / rel_json
        raw_json = json_path.read_text(encoding="utf-8")
        updated_json, count = re.subn(
            r'(?m)^(\s*"version"\s*:\s*)"[^"]+"',
            rf'\1"{normalized}"',
            raw_json,
            count=1,
        )
        if count != 1:
            raise RuntimeError(f"Failed to update top-level version field in {rel_json}")
        parsed = json.loads(updated_json)
        if parsed.get("version") != normalized:
            raise RuntimeError(f"JSON version verification failed for {rel_json}")
        json_path.write_text(updated_json, encoding="utf-8")

    return normalized


def _git_output(repo_root: Path, args: list[str]) -> str:
    res = subprocess.run(
        ["git", *args],
        cwd=repo_root,
        check=True,
        capture_output=True,
        text=True,
    )
    return res.stdout


def latest_semver_tag(repo_root: Path) -> tuple[str, tuple[int, int, int]] | None:
    raw_tags = _git_output(repo_root, ["tag", "--merged", "HEAD", "-l", "v*"]).splitlines()
    parsed_tags: list[tuple[tuple[int, int, int], str]] = []
    for tag in raw_tags:
        clean = tag.strip()
        if clean.startswith("v") and SEMVER_RE.match(clean):
            parsed_tags.append((parse_semver(clean), clean))
    if not parsed_tags:
        return None
    parsed_tags.sort(key=lambda item: item[0])
    best_parts, best_tag = parsed_tags[-1]
    return best_tag, best_parts


def plan_from_git(
    repo_root: Path,
    ref: str,
    bump_override: str = "auto",
) -> dict[str, str]:
    override = (bump_override or "auto").strip().lower()
    if override == "none":
        return {
            "should_release": "false",
            "release_version": "",
            "release_tag": "",
            "push_bump_commit": "false",
            "reason": "bump_override is none",
        }

    clean_ref = ref.strip()
    if clean_ref.startswith("refs/tags/v"):
        tag_name = clean_ref.removeprefix("refs/tags/")
        full_match = SEMVER_FULL_RE.match(tag_name)
        if not full_match:
            raise ValueError(f"Invalid SemVer tag: {tag_name!r}")
        version_str = full_match.group("ver")
        return {
            "should_release": "true",
            "release_version": version_str,
            "release_tag": f"v{version_str}",
            "push_bump_commit": "false",
            "reason": f"direct tag build for {tag_name}",
        }

    if clean_ref != "refs/heads/main":
        return {
            "should_release": "false",
            "release_version": "",
            "release_tag": "",
            "push_bump_commit": "false",
            "reason": f"non-release ref {clean_ref}",
        }

    tag_info = latest_semver_tag(repo_root)
    ws_version = read_workspace_version(repo_root)
    ws_parts = parse_semver(ws_version)
    if tag_info is not None:
        last_tag, last_parts = tag_info
        log_range = f"{last_tag}..HEAD"
    else:
        last_parts = ws_parts
        log_range = "HEAD"

    raw_log = _git_output(repo_root, ["log", log_range, "--format=%B%x00"])
    commits = [chunk.strip() for chunk in raw_log.split("\x00") if chunk.strip()]
    head_message = _git_output(repo_root, ["log", "-1", "--format=%B", "HEAD"]).strip()
    head_tags = [
        line.strip()
        for line in _git_output(repo_root, ["tag", "--points-at", "HEAD"]).splitlines()
        if line.strip()
    ]

    if override in {"patch", "minor", "major"}:
        base_version = format_semver(max(last_parts, ws_parts))
        result = compute_bump(
            commits=commits,
            current_version=base_version,
            head_message=head_message,
            head_tags=head_tags,
            bump_override=override,
        )
    else:
        result = compute_bump(
            commits=commits,
            current_version=format_semver(last_parts),
            head_message=head_message,
            head_tags=head_tags,
            bump_override=override,
        )
        if result["should_release"] == "true":
            auto_parts = parse_semver(result["release_version"])
            final_ver = format_semver(max(ws_parts, auto_parts))
            result = {
                "should_release": "true",
                "release_version": final_ver,
                "release_tag": f"v{final_ver}",
                "reason": result["reason"],
            }
        elif (
            tag_info is not None
            and ws_parts > last_parts
            and "[skip release]" not in head_message.lower()
            and not any(SEMVER_RE.match(t) for t in head_tags)
        ):
            final_ver = format_semver(ws_parts)
            result = {
                "should_release": "true",
                "release_version": final_ver,
                "release_tag": f"v{final_ver}",
                "reason": f"pre-bumped workspace version {final_ver}",
            }

    push_commit = "true" if result["should_release"] == "true" else "false"
    return {**result, "push_bump_commit": push_commit}


def _write_github_output(output_path: Path, payload: dict[str, str]) -> None:
    with output_path.open("a", encoding="utf-8") as handle:
        for key in ("should_release", "release_version", "release_tag", "push_bump_commit", "reason"):
            val = payload.get(key, "").replace("\r", " ").replace("\n", " ")
            handle.write(f"{key}={val}\n")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    plan_p = sub.add_parser("plan", help="Plan next SemVer release from git state")
    plan_p.add_argument("--repo-root", type=Path, default=Path.cwd())
    plan_p.add_argument("--ref", default=os.environ.get("GITHUB_REF", ""))
    plan_p.add_argument("--bump-override", default="auto")
    plan_p.add_argument("--github-output", type=Path, default=None)

    apply_p = sub.add_parser("apply", help="Apply SemVer version to all 4 workspace files")
    apply_p.add_argument("version", help="Target SemVer version (e.g. 0.1.2 or v0.1.2)")
    apply_p.add_argument("--repo-root", type=Path, default=Path.cwd())

    args = parser.parse_args(argv)
    if args.command == "plan":
        result = plan_from_git(
            repo_root=args.repo_root.resolve(),
            ref=args.ref,
            bump_override=args.bump_override,
        )
        if args.github_output is not None:
            _write_github_output(args.github_output, result)
        print(json.dumps(result, indent=2))
        return 0

    if args.command == "apply":
        normalized = apply_version_to_repo(args.repo_root.resolve(), args.version)
        print(normalized)
        return 0

    return 1


if __name__ == "__main__":
    sys.exit(main())
