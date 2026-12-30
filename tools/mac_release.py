#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# ///
"""Build the Mac download, target/F2D2-VERSION-mac.zip: one program for Intel
and Apple chips, signed with the Developer ID and checked by Apple.

Needs both Rust targets (rustup target add x86_64-apple-darwin
aarch64-apple-darwin), the "Developer ID Application" certificate, and the
notary login F4-notary in the keychain (shared with FreakyFastFileFinder).
Run: uv run tools/mac_release.py
"""
import os, re, subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "target" / "mac"
TARGETS = ["aarch64-apple-darwin", "x86_64-apple-darwin"]

def run(*cmd, **kw):
    print("+", *cmd)
    return subprocess.run([str(c) for c in cmd], check=True, cwd=ROOT, text=True, **kw)

version = re.search(r'^version = "(.+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M)[1]
# rustup's own cargo: Homebrew's has no Intel target.
cargo = Path(run("rustup", "which", "cargo", capture_output=True).stdout.strip())
env = dict(os.environ, MACOSX_DEPLOYMENT_TARGET="11.0", PATH=f"{cargo.parent}{os.pathsep}{os.environ['PATH']}")
run(cargo, "build", "--release", *(a for t in TARGETS for a in ("--target", t)), env=env)
OUT.mkdir(parents=True, exist_ok=True)
prog = OUT / "f2d2"
run("lipo", "-create", "-output", prog, *(ROOT / "target" / t / "release" / "f2d2" for t in TARGETS))
ids = run("security", "find-identity", "-v", "-p", "codesigning", capture_output=True).stdout
ident = re.search(r'"(Developer ID Application: .+)"', ids)[1]
run("codesign", "--force", "--options", "runtime", "--timestamp", "--identifier", "com.freakyfastfilefinder.f2d2",
    "--sign", ident, prog)
z = ROOT / "target" / f"F2D2-{version}-mac.zip"
z.unlink(missing_ok=True)
run("ditto", "-c", "-k", prog, z)
said = run("xcrun", "notarytool", "submit", z, "--keychain-profile", "F4-notary", "--wait", capture_output=True).stdout
print(said)
if "status: Accepted" not in said:
    raise SystemExit("Apple did not accept it")
print("ready:", z)
