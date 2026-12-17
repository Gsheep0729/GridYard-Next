<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# One-time offline preparation guide

This guide is intentionally bounded. It is used only when the Phase 0 B5
checker reports `Blocked` because a scanner is missing.

## cargo-deny

1. Obtain a reviewed `cargo-deny` release artifact or a complete source and
   dependency cache outside the repository. Treat downloaded files as
   untrusted, keep each archive in a new empty directory, and review its
   provenance before use.
2. Place the reviewed executable at
   `target/phase0/tools/bin/cargo-deny`, or record an already reviewed isolated
   executable in `docs/phase0/workspace/tools/tool-paths.json`.
3. Verify it without changing user Cargo/Rustup homes:

   ```text
   HOME=<root>/target/phase0/home \
   CARGO_HOME=<root>/target/phase0/cargo-home \
   RUSTUP_HOME=<root>/target/phase0/rustup-home \
   CARGO_NET_OFFLINE=true \
   <root>/target/phase0/tools/bin/cargo-deny \
     --config <root>/docs/phase0/workspace/prototypes/b5-license-baseline/deny.toml \
     check licenses --manifest-path <prototype>/Cargo.toml --locked
   ```

4. Run the checker once for all five Phase 0 Cargo prototypes (`m1-rpk-yamux`, `m2-fs-atomic`, `m3a-https`, `m3b-resume`, `b1-tauri-linux`). A missing crate, missing
   index metadata, or missing scanner remains `Blocked`; do not retry through
   the network or install globally.

The preparation attempt performed for this work was exactly one offline
`cargo install cargo-deny --offline --locked --root
<root>/target/phase0/tool-installs/cargo-deny`; it exited 101 because the
isolated registry had no `cargo-deny` package metadata.

## npm

Use an existing reviewed scanner or a reviewed executable copied into
`target/phase0/tools/bin`. Keep npm's user/global configuration and cache under
`target/phase0/`, use the fixed official registry and disabled audit/fund
settings, and do not install globally. If no scanner and no `package-lock.json`
are available, retain `Blocked` and preserve the manifest based pending list.
