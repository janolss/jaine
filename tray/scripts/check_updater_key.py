#!/usr/bin/env python3
"""Fails if the updater public key in tauri.conf.json is still the placeholder.

Run in release builds (and by the tray CI for tags): an app built with the placeholder
cannot verify updates, and no release may be made with it. The real key is generated once
by a human (`npm run tauri signer generate -- -w <file>`), see tray/README.md.
"""
import json
import pathlib
import sys

PLACEHOLDER = "REPLACE_WITH_JAINE_UPDATER_PUBLIC_KEY"
conf = pathlib.Path(__file__).resolve().parents[1] / "src-tauri" / "tauri.conf.json"
key = json.loads(conf.read_text(encoding="utf-8"))["plugins"]["updater"]["pubkey"].strip()
if not key or key == PLACEHOLDER:
    sys.exit(f"{conf}: plugins.updater.pubkey is still the placeholder; generate the "
             "key with `npm run tauri signer generate` and commit the public part")
print("updater public key is set")
