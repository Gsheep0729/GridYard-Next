<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# Initial third party notices template

This file is a Phase 0 B5 template. Cargo license baseline decisions (`Zlib`, `Apache-2.0 WITH LLVM-exception`, and unmodified upstream `MPL-2.0` per `DEC-014`) are recorded below; npm scan status is tracked in the review record.

## Scope

- Cargo prototypes: `m1-rpk-yamux`, `m2-fs-atomic`, `m3a-https`, `m3b-resume`,
  `b1-tauri-linux/src-tauri`
- Frontend: `docs/phase0/workspace/frontend`
- Source of truth for each run: the checked in `Cargo.toml`, `Cargo.lock`,
  `DEPENDENCIES.json`, `package.json`, and `package-lock.json`.

## License policy changes recorded in this baseline

The following explicitly observed upstream licenses were added to the isolated
`deny.toml` allow list and approved per `DEC-014`:

| SPDX license | Observed package | Version | Evidence | Decision |
| --- | --- | --- | --- | --- |
| `Zlib` | `foldhash` | `0.2.0` | `target/phase0/b5-preflight-scan-2/b1-tauri-linux-src-tauri.stderr.log` | Allowed in this baseline |
| `Apache-2.0 WITH LLVM-exception` | `target-lexicon` | `0.13.5` | `target/phase0/b5-preflight-scan-2/b1-tauri-linux-src-tauri.stderr.log` | Allowed in this baseline |
| `MPL-2.0` | `cssparser` | `0.38.0` | `DEC-014` + `cargo-deny` scan | Approved unmodified upstream (`DEC-014`; retain notice) |
| `MPL-2.0` | `cssparser-macros` | `0.7.1` | `DEC-014` + `cargo-deny` scan | Approved unmodified upstream (`DEC-014`; retain notice) |
| `MPL-2.0` | `dtoa-short` | `0.3.5` | `DEC-014` + `cargo-deny` scan | Approved unmodified upstream (`DEC-014`; retain notice) |
| `MPL-2.0` | `option-ext` | `0.2.0` | `DEC-014` + `cargo-deny` scan | Approved unmodified upstream (`DEC-014`; retain notice) |
| `MPL-2.0` | `selectors` | `0.41.0` | `DEC-014` + `cargo-deny` scan | Approved unmodified upstream (`DEC-014`; retain notice) |

## Dependency notices

| Ecosystem | Package | Version | Source | Declared license | Notice or license file | Scan evidence |
| --- | --- | --- | --- | --- | --- | --- |
| cargo/npm | `<package>` | `<version>` | `<registry or path>` | `<SPDX expression>` | `<path or pending>` | `<result path>` |

## Review record

- LIC-01 state: `Pass` (for Phase 0 prototypes; full Phase 1 graph deferred)
- cargo-deny version and path: `0.22.3`; `/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/tools/bin/cargo-deny` (isolated fallback discovery)
- Cargo scan result: all 5 Phase 0 prototypes exited `0` (`[0, 0, 0, 0, 0]`) under `DEC-014`
- npm scanner version and path: `license-checker-rseidelsohn@4.4.2`; `/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/tools/bin/license-checker` (exit `0`)
- Full Phase 1 dependency graph: `Not covered by this template`
