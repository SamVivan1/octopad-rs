#!/usr/bin/env python3
"""Build and sign the Rust app's ``latest.json``, or ``--verify`` a release folder.

Same document shape and signature as the Python app's feed (schema 1, canonical
JSON, ECDSA P-256 over SHA-256, DER), but its own key and no firmware: the pad
firmware keeps coming from the Python feed. Verification uses only the public
key committed in ``crates/octopad-core/src/update/keys.rs``.
"""
import argparse
import base64
import datetime
import hashlib
import json
import os
import re
import sys

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
KEYS_RS = os.path.join(ROOT, "crates", "octopad-core", "src", "update", "keys.rs")


def read(path):
    with open(path, "rb") as handle:
        data = handle.read()
    if not data:
        raise SystemExit(f"empty file: {path}")
    return data


def sign(key_path, data):
    key = serialization.load_pem_private_key(read(key_path), None)
    return key.sign(data, ec.ECDSA(hashes.SHA256()))


def committed_keys():
    text = read(KEYS_RS).decode()
    found = re.findall(r'const (RUST_APP_\w+): &str = "([A-Za-z0-9+/=]+)"', text)
    return {name: serialization.load_der_public_key(base64.b64decode(b64)) for name, b64 in found}


def asset(base_url, path):
    data = read(path)
    return {
        "url": f"{base_url}/{os.path.basename(path)}",
        "sha256": hashlib.sha256(data).hexdigest(),
        "size": len(data),
    }


def build(args):
    if args.tag != "v" + args.version:
        raise SystemExit("the tag does not match the version")
    if not re.fullmatch(r"\d+\.\d+\.\d+", args.version):
        raise SystemExit("the version must be X.Y.Z")
    repository = args.base_url.split("/releases/")[0]
    document = {
        "schema": 1,
        "channel": "stable",
        "key_id": args.key_id,
        "version": args.version,
        "released": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "notes_url": f"{repository}/releases/tag/{args.tag}",
        # The app can install these two; the Linux archive is a manual download
        # and stays out of the feed on purpose.
        "app": {
            "rust-windows": asset(args.base_url, args.windows),
            "rust-linux": asset(args.base_url, args.linux),
        },
        "firmware": None,
    }
    body = (json.dumps(document, sort_keys=True, separators=(",", ":")) + "\n").encode()
    os.makedirs(args.out, exist_ok=True)
    for name, content in (("latest.json", body), ("latest.json.sig", sign(args.key, body))):
        with open(os.path.join(args.out, name), "wb") as handle:
            handle.write(content)


def verify(folder):
    body = read(os.path.join(folder, "latest.json"))
    signature = read(os.path.join(folder, "latest.json.sig"))
    document = json.loads(body)
    public = committed_keys().get(document["key_id"].replace("-", "_").upper())
    if public is None:
        raise SystemExit(f"no committed key for {document['key_id']}")
    public.verify(signature, body, ec.ECDSA(hashes.SHA256()))
    for entry in document["app"].values():
        data = read(os.path.join(folder, os.path.basename(entry["url"])))
        if len(data) != entry["size"] or hashlib.sha256(data).hexdigest() != entry["sha256"]:
            raise SystemExit(f"asset does not match the manifest: {entry['url']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verify", metavar="DIR")
    for name in ("version", "tag", "base-url", "windows", "linux", "key", "out"):
        parser.add_argument("--" + name)
    parser.add_argument("--key-id", default="rust-app-2026")
    args = parser.parse_args()
    if args.verify:
        try:
            verify(args.verify)
        except Exception as exc:  # noqa: BLE001
            print(f"verification failed: {type(exc).__name__}: {exc}", file=sys.stderr)
            return 1
        print("release verified")
        return 0
    missing = [n for n, v in vars(args).items() if v is None and n != "verify"]
    if missing:
        parser.error("missing: " + ", ".join(missing))
    build(args)
    return 0


if __name__ == "__main__":
    sys.exit(main())
