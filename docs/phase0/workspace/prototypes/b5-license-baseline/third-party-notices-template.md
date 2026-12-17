<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# Initial third party notices template

This file is a Phase 0 B5 template. It becomes release evidence only after a real
`cargo-deny check licenses` run and an npm dependency license scan complete with
exit code 0 for every listed project.

## Scope

- Cargo prototypes: `m1-rpk-yamux`, `m2-fs-atomic`, `m3a-https`, `m3b-resume`
- Frontend: `docs/phase0/workspace/frontend`
- Source of truth for each run: the checked in `Cargo.lock`, `DEPENDENCIES.json`,
  `package.json`, and (when present) `package-lock.json`.

## Dependency notices

| Ecosystem | Package | Version | Source | Declared license | Notice or license file | Scan evidence |
| --- | --- | --- | --- | --- | --- | --- |
| cargo/npm | `<package>` | `<version>` | `<registry or path>` | `<SPDX expression>` | `<path or pending>` | `<result path>` |

## Review record

- LIC-01 state: `Pending`
- cargo-deny version and path: `Pending`
- npm scanner version and path: `Pending`
- Full Phase 1 dependency graph: `Not covered by this template`
