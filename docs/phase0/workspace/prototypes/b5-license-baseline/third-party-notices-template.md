<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# Phase 0 third-party notices template (auto-generated)

This file is a Phase 0 `P0-B5` template generated from offline `cargo metadata --offline --locked`, all 10 Cargo prototype `Cargo.lock` files, `frontend/package-lock.json`, `license-checker`, and `deny.toml`. Root `THIRD_PARTY_NOTICES.md` is intentionally untouched by this generator.

## Scope

- **10 Cargo prototypes**: `m1-rpk-yamux`, `m2-fs-atomic`, `m3a-https`, `m3b-resume`, `b1-tauri-linux/src-tauri`, `p0-a-net-probe`, `m4-proto-v2-state-machine`, `m5-peer-relay-e2e`, `m6-trust-pins-and-storage-resilience`, `m8-five-tier-conn-engine`
- **Frontend**: `docs/phase0/workspace/frontend` (private placeholder, `0` external locked npm dependencies)
- **Machine-readable SBOM** (gitignored): `target/phase0/b5-sbom/phase0-sbom.json`
- **Policy baseline**: `deny.toml` (SHA-256 `8d717c12ba9eda68cea81a7191e5779327b13ef02c79a5ca30e19a358e99a002`)

## License policy baseline & DEC-014 MPL-2.0 compliance

Explicitly approved upstream licenses beyond permissive MIT/Apache-2.0/BSD/ISC/Unlicense/Unicode-3.0/CC0-1.0/MIT-0:

| SPDX license | Observed crate | Version | Upstream repository | Referencing prototypes | Decision / obligation |
| --- | --- | --- | --- | --- | --- |
| `Zlib` | `foldhash` | `0.2.0` | https://github.com/orlp/foldhash | `b1-tauri-linux` | Allowed in `deny.toml` baseline |
| `Apache-2.0 WITH LLVM-exception` | `target-lexicon` | `0.13.5` | https://github.com/bytecodealliance/target-lexicon | `b1-tauri-linux` | Allowed in `deny.toml` baseline |
| `MPL-2.0` | `cssparser` | `0.38.0` | https://github.com/servo/rust-cssparser | `b1-tauri-linux` | Approved unmodified upstream (`DEC-014`; retain notice, disclose source only if modified) |
| `MPL-2.0` | `cssparser-macros` | `0.7.1` | https://github.com/servo/rust-cssparser | `b1-tauri-linux` | Approved unmodified upstream (`DEC-014`; retain notice, disclose source only if modified) |
| `MPL-2.0` | `dtoa-short` | `0.3.5` | https://github.com/upsuper/dtoa-short | `b1-tauri-linux` | Approved unmodified upstream (`DEC-014`; retain notice, disclose source only if modified) |
| `MPL-2.0` | `option-ext` | `0.2.0` | https://github.com/soc/option-ext.git | `b1-tauri-linux` | Approved unmodified upstream (`DEC-014`; retain notice, disclose source only if modified) |
| `MPL-2.0` | `selectors` | `0.41.0` | https://github.com/servo/stylo | `b1-tauri-linux` | Approved unmodified upstream (`DEC-014`; retain notice, disclose source only if modified) |

## Prototype & frontend dependency inventory

| Target | Manifest directory | Lock / total packages | External packages | Local packages | Lock SHA-256 (prefix) |
| --- | --- | ---: | ---: | ---: | --- |
| `m1-rpk-yamux` | `docs/phase0/workspace/prototypes/m1-rpk-yamux` | 89 | 88 | 1 | `3f3ef07f41b44e50` |
| `m2-fs-atomic` | `docs/phase0/workspace/prototypes/m2-fs-atomic` | 2 | 0 | 2 | `7fe1b10e1cd7d43d` |
| `m3a-https` | `docs/phase0/workspace/prototypes/m3a-https` | 114 | 113 | 1 | `43680ac720a882d2` |
| `m3b-resume` | `docs/phase0/workspace/prototypes/m3b-resume` | 80 | 79 | 1 | `1cea056fc492ce7b` |
| `b1-tauri-linux` | `docs/phase0/workspace/prototypes/b1-tauri-linux/src-tauri` | 384 | 383 | 1 | `2dba98266d31bde4` |
| `p0-a-net-probe` | `docs/phase0/workspace/prototypes/p0-a-net-probe` | 5 | 4 | 1 | `d3e76240cd860dcf` |
| `m4-proto-v2-state-machine` | `docs/phase0/workspace/prototypes/m4-proto-v2-state-machine` | 74 | 72 | 2 | `498130a06ef84c7d` |
| `m5-peer-relay-e2e` | `docs/phase0/workspace/prototypes/m5-peer-relay-e2e` | 60 | 58 | 2 | `153f7c66cc308b9e` |
| `m6-trust-pins-and-storage-resilience` | `docs/phase0/workspace/prototypes/m6-trust-pins-and-storage-resilience` | 84 | 82 | 2 | `0b494d0be1c12039` |
| `m8-five-tier-conn-engine` | `docs/phase0/workspace/prototypes/m8-five-tier-conn-engine` | 50 | 49 | 1 | `4e36ca1c0cee7c0c` |
| `frontend` | `docs/phase0/workspace/frontend` | 1 | 0 | 1 (private root) | `6f00160086f04254` |

## External Cargo SPDX license distribution

Deduplicated across all **10 Cargo prototypes**: **449** external registry crates (+ **11** local workspace packages).

| SPDX expression | Unique external crate count |
| --- | ---: |
| `MIT OR Apache-2.0` | 206 |
| `MIT` | 103 |
| `Apache-2.0 OR MIT` | 39 |
| `Unicode-3.0` | 18 |
| `Zlib OR Apache-2.0 OR MIT` | 16 |
| `MIT/Apache-2.0` | 11 |
| `MPL-2.0` | 5 |
| `Unlicense OR MIT` | 5 |
| `BSD-3-Clause` | 4 |
| `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | 3 |
| `Apache-2.0/MIT` | 3 |
| `ISC` | 3 |
| `Apache-2.0` | 2 |
| `BSD-2-Clause OR Apache-2.0 OR MIT` | 2 |
| `BSD-3-Clause OR Apache-2.0` | 2 |
| `BSD-3-Clause OR MIT OR Apache-2.0` | 2 |
| `CC0-1.0 OR MIT-0 OR Apache-2.0` | 2 |
| `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | 2 |
| `MIT OR Apache-2.0 OR Zlib` | 2 |
| `MIT OR Zlib OR Apache-2.0` | 2 |
| `Unlicense/MIT` | 2 |
| `Zlib` | 2 |
| `(MIT OR Apache-2.0) AND Unicode-3.0` | 1 |
| `0BSD OR MIT OR Apache-2.0` | 1 |
| `Apache-2.0 / MIT` | 1 |
| `Apache-2.0 AND ISC` | 1 |
| `Apache-2.0 AND MIT` | 1 |
| `Apache-2.0 OR BSL-1.0` | 1 |
| `Apache-2.0 OR ISC OR MIT` | 1 |
| `Apache-2.0 WITH LLVM-exception` | 1 |
| `BSD-3-Clause AND BSD-2-Clause` | 1 |
| `BSD-3-Clause AND MIT` | 1 |
| `BSD-3-Clause/MIT` | 1 |
| `CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception` | 1 |
| `MIT AND BSD-3-Clause` | 1 |

## Review record

- **LIC-01 state**: `Pass` (for all 10 Phase 0 Cargo prototypes + frontend placeholder; full Phase 1 graph deferred)
- **Cargo policy audit**: `unapproved=0`, `gplFamilyRequired=0`, `gplFamilyDualMentionedOnly=2`, `unknownLicense=0`, `dec014Mpl20=5/5`
- **npm scanner**: `license-checker-rseidelsohn@4.4.2` (`target/phase0/tools/bin/license-checker`, exit `0`); root package `gridyard-phase0-frontend-placeholder@0.0.0` is `private: true` (declared `MIT OR Apache-2.0`, scanner prints `UNLICENSED` due to `private: true`), external locked npm packages = `0`
- **cargo-deny**: `0.22.3` (`target/phase0/tools/bin/cargo-deny`, 10/10 Cargo prototypes verified via `P0-B5.py`)
- **Generator / verifier**: `python3 -I docs/phase0/workspace/prototypes/b5-license-baseline/generate_notices_and_sbom.py --check`
- **SBOM output**: `target/phase0/b5-sbom/phase0-sbom.json` (contains full per-crate name, version, SPDX license, repository, authors, checksum, and prototype mapping)
- **Not covered**: full Phase 1 production crate/npm dependency graph; root `THIRD_PARTY_NOTICES.md` remains untouched until Phase 1 freeze.
