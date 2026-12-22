# Performance measurements

All numbers are measured, not estimated. No comparison with IDM has been made
yet (that needs a licensed IDM installation).

## Test machine
- Intel Xeon W-2235 (6 cores / 12 threads, 3.8 GHz), 128 GB RAM, Windows 11 Pro 22621
- Download target: Samsung 870 QVO 2 TB (SATA, QLC flash)
- Build: `cargo build --release` (thin LTO), `vdm.exe` 3.5 MB, statically linked
  libcurl 8.22 (Schannel), SQLite

## 1. Local, controlled conditions (2026-12-11, milestone M1)

`scripts/bench-local.ps1`: `vdm.exe` against `vdm-testserver` on loopback.
Wall time is from process start to exit. It **includes** SHA-256 verification of
the whole file and the durable flush (FlushFileBuffers) before completion.
Every file was verified correct.

| Scenario | Result | Time (s) | MB/s | CPU (s) | Peak RAM (MB) |
|---|---|---:|---:|---:|---:|
| 1 GiB, unthrottled, 1 conn | OK, SHA-256 verified | 14.59 | 70 | 5.00 | 9.0 |
| 1 GiB, unthrottled, 8 conns | OK, SHA-256 verified | 16.20 | 63 | 5.59 | 18.4 |
| 1 GiB, unthrottled, 16 conns | OK, SHA-256 verified | 14.64 | 70 | 5.58 | 28.7 |
| 100 MB, 2 MB/s per conn, 1 conn | OK, SHA-256 verified | 50.65 | 2 | 0.45 | 7.9 |
| 100 MB, 2 MB/s per conn, 8 conns | OK, SHA-256 verified | 7.09 | 13 | 0.53 | 17.0 |
| 100 MB, 2 MB/s per conn, 16 conns | OK, SHA-256 verified | 4.35 | 22 | 0.50 | 27.7 |
| 200 MB, first 3 conns dropped at 5 MB, 8 conns | OK, SHA-256 verified | 3.57 | 53 | 0.91 | 18.4 |
| 200 MB, no range support (single stream) | OK, SHA-256 verified | 3.13 | 61 | 1.02 | 9.1 |

### What limits the unthrottled 1 GiB case
Measured separately (8 connections, 1 GiB):
- All bytes received after **~1.5 s** (~700 MB/s; the test server's own
  single-stream ceiling, measured with curl to NUL, is ~640 MB/s).
- The remaining ~8.5 s is Windows writing the data to this QLC SATA SSD:
  the engine waits for `FlushFileBuffers` before declaring the file complete,
  so a power cut can never leave a "completed" file that is not on disk.
- For comparison, `curl -o file` (no flush) finishes in 3.9 s; its data is
  still in the OS cache when it exits.

At internet speeds the periodic 2 s checkpoints flush data as it arrives, so
the final flush only covers the last couple of seconds of data.

### Per-connection throttled servers
When a server limits each connection (common on file hosts), dynamic
segmentation scales close to linearly: 2 → 13 → 22 MB/s for 1 → 8 → 16
connections on a 100 MB file. Below the ideal 16/32 MB/s because of probe and
ramp-up time, the tail of the last segments, and hashing, all of which weigh
more on a file this small.

## 2. Real internet (2026-12-11)

`https://ash-speed.hetzner.com/100MB.bin` (public speed-test file, Ashburn VA)
from the test machine. Server: HTTP/1.1 over TLS. All files had the same SHA-256.

| Run | Tool | Connections | Avg speed |
|---|---|---:|---:|
| A | vdm | 1 | 1.5 MB/s |
| A | vdm | 8 | 4.6 MB/s |
| B (back to back) | curl | 1 | 5.1 MB/s |
| B | vdm | 1 | 4.4 MB/s |
| B | curl | 1 | 5.0 MB/s |
| B | vdm | 1 | 5.4 MB/s |
| C (back to back) | vdm | 8 | 2.35 MB/s |
| C | curl | 1 | 1.9 MB/s |

Conclusions:
- Single-connection vdm is on par with curl (run B).
- The multi-connection gain varied with network conditions from about **1.2×**
  (run C, the whole link congested) to **3×** (run A). This is consistent with
  segmentation helping only when the bottleneck is per connection.
  No general acceleration factor is claimed.

## 3. Large history (2026-12-12, milestone M7)

`scripts/bench-scale.ps1`: 10,000 downloads with 8 segments each, release
builds, isolated data folder, same test machine.

| Measurement | Before M7 fixes | After |
|---|---:|---:|
| List all downloads from the database | 206 ms | 67–95 ms |
| Duplicate check when adding a download | ~200 ms (read every download) | 0.04 ms (indexed) |
| vdmcore start-up until the pipe accepts clients | — | 93–124 ms |
| vdmcore idle CPU over 30 s / working set | — | 0 ms / 13 MB |
| Velocity: start until the status bar shows 10,000 downloads | 3.4 s | 3.0 s |
| Velocity CPU to start and list (no UI Automation client) | 6.5 s | 4.1 s |
| Velocity CPU to start with an empty list (baseline) | 3.2 s | 3.2 s |
| Velocity idle CPU after loading / working set | 0 ms / 175 MB | 0 ms / 175 MB |

Fixes: duplicate detection used to read the whole history on every add
(a site-grabber batch of 1,000 files against a 10,000-download history spent
minutes on it); the list is now read in two queries; the window adds the
list in one batch and sorts with a typed comparer.

Notes:
- Inserting is ~3.8 ms per download: each insert is its own durable
  transaction (`synchronous=FULL`, WAL). Kept on purpose: the database must
  never claim more than is on disk.
- Most of Velocity's start-up CPU is .NET compiling WPF code at start.
  The release build (M8) is published ReadyToRun: start-up CPU with an empty
  list went from 3.2 s to 2.9–3.2 s (warm disk cache; 4.1 s on the very first
  run), so the gain is small. Most of the time is in WPF and the theme.
- The idle measurement in the script waits 10 s after its own UI Automation
  queries, which otherwise keep the window busy.
