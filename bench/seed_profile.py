#!/usr/bin/env python3
"""Makes a throwaway data folder signed in to bench/mock_server.py: seed_profile.py DIR [PORT].

The token goes in `token_fallback`, so the OS credential store is never asked."""
import pathlib, sqlite3, sys

root, port = pathlib.Path(sys.argv[1]), sys.argv[2] if len(sys.argv) > 2 else "18200"
if root.exists() and any(root.iterdir()):
    sys.exit(f"{root} isn't empty")
root.mkdir(parents=True, exist_ok=True)
files = sorted((pathlib.Path(__file__).parent.parent / "migrations").glob("*.sql"))
db = sqlite3.connect(root / "jellocal.db")
db.execute("PRAGMA journal_mode=WAL")
for f in files:
    db.executescript(f.read_text())
db.execute(f"PRAGMA user_version={len(files)}")
server = "be" * 16
db.execute("INSERT INTO servers VALUES (?,?,?)", (server, f"http://127.0.0.1:{port}", "Bench"))
db.execute("INSERT INTO accounts VALUES (?,?,?,1,?,1)", (server, "ad" * 16, "bench", "bench-token"))
db.execute("INSERT INTO app_state (id, device_id, active_server) VALUES (1,?,?)", ("bench-device", server))
db.commit()
