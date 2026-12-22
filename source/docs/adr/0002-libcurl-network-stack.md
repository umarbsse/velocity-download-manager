# ADR 0002: libcurl (via the `curl` crate) as the network stack

Status: Accepted (2026-12-10)

## Context
Requirements include HTTP/1.1, HTTP/2, optional HTTP/3, FTP/FTPS, HTTP and
SOCKS4/4a/5 proxies, proxy auth, Basic/Digest/NTLM/Negotiate/Kerberos, system
certificate store, IPv4/IPv6.

## Decision
Use libcurl, statically linked through `curl`/`curl-sys` with Schannel (Windows
TLS + certificate store) and SSPI (NTLM/Negotiate/Kerberos), plus nghttp2 for
HTTP/2. Transfers are driven by libcurl's multi interface on dedicated worker
threads; data flows into the Rust writer via bounded channels.

Pure-Rust `reqwest/hyper` was rejected: no NTLM/Kerberos, no SOCKS4, no FTP.

## HTTP/3
libcurl's HTTP/3 needs ngtcp2 + a QUIC-capable TLS backend, which Schannel is not.
HTTP/3 stays an optional build feature. It is enabled only if a reliable build
is achieved, and otherwise documented as a limitation.
