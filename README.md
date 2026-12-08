# pifiles

A tiny file server for the Pi: one Rust file, one dependency (`tiny_http`), a few MB of RAM.
It holds PDFs of kept Daily Feed items (blogs rendered by PiMiniCPM's digest, arXiv papers) on the SSD.

| | |
|---|---|
| `PUT /<path>` | `Authorization: Bearer $FILES_TOKEN`; writes via temp file + rename; 100 MB cap |
| `DELETE /<path>` | same token; files only (used to drop PDFs whose Trilium note is gone) |
| `GET /<path>` | the file, or an HTML listing for a directory; no auth |
| paths | `[A-Za-z0-9._-]` segments only; no `..`, no dotfiles |

## Access
- **Uploads:** only from containers on the internal Docker network `pifiles` (PiMiniCPM's `digest` and `trilium-saver`).
- **Browser:** https://dvpi-1.tailaae134.ts.net:8443 (tailnet only: `tailscale serve --bg --https=8443 http://127.0.0.1:8095`; never funnel).
- **LAN:** http://dvpi.local (port 80). Trilium notes link here.
- **iPad / Apple Notes:** Files → ⋯ → Connect to Server → `smb://192.168.137.2`, Guest. It's a read-only share on the Pi's LAN address only. Then Notes → Attach File can browse `papers/` and `blogs/`.

## Deploy (Pi)
```
rsync -a --exclude target --exclude .git ./ dvpi@dvpi.local:work/pifiles/
cd ~/work/pifiles
umask 077; echo "FILES_TOKEN=$(head -c 24 /dev/urandom | base64 | tr -d /+=)" > files.env   # once
docker compose up -d --build
```
Bring this stack up before PiMiniCPM's, so the `pifiles` network exists. Data: `/mnt/drive/files`.

Self-check: `cargo run -- --test` (it also runs in the Docker build).
