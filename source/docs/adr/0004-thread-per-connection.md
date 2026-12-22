# ADR 0004: One thread per connection instead of the libcurl multi interface

Status: Accepted (2026-12-11). Amends ADR 0002.

## Context
ADR 0002 planned to drive transfers with libcurl's multi interface. When
implementing dynamic segmentation, each connection needs to: keep its own
connection alive across segments, react to its segment end shrinking at any
moment, and retry with its own backoff.

## Decision
Each connection is a thread that owns one libcurl easy handle for its whole
life, running blocking `perform()` calls. The handle's connection cache gives
connection reuse when the next segment comes from the same host. A
coordinator thread per download spawns workers, writes checkpoints and
finishes the download.

## Consequences
- Simple, linear per-connection code. Each worker's retry and backoff is local.
- Thread count = active connections (bounded: 32 per download, and later a
  global limit in `vdmcore`). Each thread uses ~1 MiB of write buffer plus a
  small stack. Measured: ~9 MB total for 1 connection, ~29 MB for 16 (CLI process).
- HTTP/2 multiplexing across connections is not used. For download
  acceleration, separate TCP connections are the goal anyway.
