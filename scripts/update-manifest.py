#!/usr/bin/env python3
"""Writes and signs a release's update manifest; see docs/UPDATES.md.

  update-manifest.py keygen KEY
      Makes an Ed25519 key at KEY and prints its public key in hex, for
      the app's source. Keep KEY offline and in the release secrets.
  update-manifest.py public KEY
      Prints KEY's public key in hex.
  update-manifest.py write --app NAME --version X.Y.Z --tag TAG --key KEY DIR TARGET=FILE[,FILE...]...
      Writes DIR/update.json, listing each target's files from DIR with
      their sizes and SHA-256, and its signature, DIR/update.json.sig.

Targets are SYSTEM-PROCESSOR-KIND[-FLAVOR], such as linux-x86_64-tarball,
linux-aarch64-deb-ubuntu24.04 or macos-aarch64-pkg, with the processor
named as Rust names it (x86_64, aarch64, riscv64). Signing uses the
openssl command, 3.0 or later.
"""

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile

SYSTEMS = ("linux", "windows", "macos")
PROCESSORS = ("x86_64", "aarch64", "riscv64")
KINDS = ("msi", "zip", "dmg", "pkg", "appimage", "tarball", "deb", "rpm")


def openssl(*args, data=None):
    return subprocess.run(["openssl", *args], input=data, capture_output=True, check=True).stdout


def public_hex(key):
    der = openssl("pkey", "-in", key, "-pubout", "-outform", "DER")
    return der[-32:].hex()


def keygen(key):
    if os.path.exists(key):
        sys.exit(f"{key} exists already")
    old = os.umask(0o077)
    try:
        openssl("genpkey", "-algorithm", "ed25519", "-out", key)
    finally:
        os.umask(old)
    print(public_hex(key))


def check_target(name):
    parts = name.split("-", 3)
    if len(parts) < 3 or parts[0] not in SYSTEMS or parts[1] not in PROCESSORS or parts[2] not in KINDS:
        sys.exit(f"not a target: {name}")
    if len(parts) == 4 and not re.fullmatch(r"[A-Za-z0-9.]+", parts[3]):
        sys.exit(f"not a flavor: {parts[3]}")


def describe(folder, name):
    if "/" in name or "\\" in name or name.startswith("."):
        sys.exit(f"not a plain file name: {name}")
    path = os.path.join(folder, name)
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for chunk in iter(lambda: file.read(1 << 20), b""):
            digest.update(chunk)
    return {"name": name, "size": os.path.getsize(path), "sha256": digest.hexdigest()}


def write(args):
    targets = {}
    for pair in args.targets:
        name, _, files = pair.partition("=")
        check_target(name)
        if name in targets or not files:
            sys.exit(f"target given twice or without files: {name}")
        targets[name] = [describe(args.folder, file) for file in files.split(",")]
    if not re.fullmatch(r"\d+\.\d+\.\d+([-+][0-9A-Za-z.-]+)?", args.version):
        sys.exit(f"not a version: {args.version}")
    manifest = {"app": args.app, "version": args.version, "tag": args.tag, "targets": targets}
    data = (json.dumps(manifest, indent=1) + "\n").encode()
    with tempfile.TemporaryDirectory() as scratch:
        unsigned = os.path.join(scratch, "update.json")
        with open(unsigned, "wb") as file:
            file.write(data)
        signature = openssl("pkeyutl", "-sign", "-inkey", args.key, "-rawin", "-in", unsigned)
        raw = os.path.join(scratch, "update.json.sig")
        with open(raw, "wb") as file:
            file.write(signature)
        openssl("pkeyutl", "-verify", "-inkey", args.key, "-rawin", "-in", unsigned, "-sigfile", raw)
    with open(os.path.join(args.folder, "update.json"), "wb") as file:
        file.write(data)
    with open(os.path.join(args.folder, "update.json.sig"), "w") as file:
        file.write(signature.hex() + "\n")
    print(f"update.json: {args.app} {args.version}, {len(targets)} targets, key {public_hex(args.key)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("keygen").add_argument("key")
    commands.add_parser("public").add_argument("key")
    writer = commands.add_parser("write")
    writer.add_argument("--app", required=True)
    writer.add_argument("--version", required=True)
    writer.add_argument("--tag", required=True)
    writer.add_argument("--key", required=True)
    writer.add_argument("folder")
    writer.add_argument("targets", nargs="+")
    args = parser.parse_args()
    if args.command == "keygen":
        keygen(args.key)
    elif args.command == "public":
        print(public_hex(args.key))
    else:
        write(args)


if __name__ == "__main__":
    main()
