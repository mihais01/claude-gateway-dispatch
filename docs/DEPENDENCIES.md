# Dependencies and License Policy

Rust dependencies are pinned in `Cargo.lock` and checked by `cargo audit` and `cargo deny` (config: [deny.toml](../deny.toml), cargo-deny 0.22.3). Flutter/Dart dependencies are pinned in `mobile/pubspec.lock` and audited separately.

## Policy

- **Target graph:** `x86_64-pc-windows-msvc` for the workspace (backend, hook relay, UI Automation helper).
- **Sources:** crates.io only; unknown registries and git dependencies are denied.
- **Advisories:** vulnerabilities and yanked crates fail; unmaintained workspace-relevant crates fail; current `ignore` list is empty (any future ignore requires a documented reason).
- **Licenses allowed globally:** MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-2-Clause, BSD-3-Clause, ISC, Unicode-3.0, Zlib, Unlicense. `webpki-roots` is allowed `CDLA-Permissive-2.0` as a data-only exception. LGPL/BSL branches are avoided where dual-licensed alternatives exist; no GPL/AGPL crate is allowed.
- **Bans:** `openssl`, `openssl-sys`, and `native-tls` are denied so TLS stays on rustls; wildcard version requirements are denied; duplicate crate versions are reported as warnings for review.
- **Workspace crates:** the three Rust crates are MIT.

## Commands

```powershell
cargo audit
cargo deny check advisories bans licenses sources
```

CI runs `cargo audit` and the pinned cargo-deny job in `.github/workflows/security.yml`; Rust CI uses `--locked`. Install cargo-deny locally with `cargo install cargo-deny --version 0.22.3 --locked` or run a checksum-verified prebuilt release.

## Notes and future work

- `libsqlite3-sys` is MIT with bundled SQLite in the public domain; include SQLite and third-party notices in Step 8 release artifacts.
- Flutter/Dart packages (http, web_socket_channel, flutter_secure_storage, shared_preferences, flutter_markdown_plus, re_highlight, app_links) and Android transitive dependencies need a separate license notice/SBOM in Step 8; cargo-deny does not cover them.
- No release SBOM or automated license-notice bundle exists yet.
