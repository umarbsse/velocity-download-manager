# ADR 0001: Rust core service + WPF UI as two processes

Status: Accepted (2026-12-10)

## Context
We need high throughput, low idle memory, memory-safe handling of untrusted
network data, and a professional, accessible, high-DPI Windows UI with a grid
that stays fast with thousands of rows.

## Options considered
- **C++ / Qt 6 + libcurl**: small and native, but C++ memory-safety risk in all
  our own parsing code (HLS/DASH, HTML crawler, IPC) and LGPL/commercial Qt
  licensing complexity.
- **Tauri (Rust + WebView2)**: one Rust backend, but WebView2 adds ~100+ MB and the
  UI does not feel native; accessibility depends on web markup.
- **WinUI 3**: modern look, but packaging friction and an immature DataGrid.
- **All .NET (WPF + HttpClient)**: simplest, but higher idle memory with the
  window closed; HttpClient lacks SOCKS4/FTP/FTPS breadth without extra libs.
- **Rust core + WPF UI (chosen)**.

## Decision
`vdmcore.exe` (Rust) owns all state and work and hosts the tray icon. The WPF UI
(.NET 10 LTS) is a client over a named pipe and exits when its window closes.

## Consequences
- Idle footprint is only the Rust service.
- UI crashes cannot stop downloads.
- Two languages; the IPC schema is versioned and covered by contract tests on
  both sides.
