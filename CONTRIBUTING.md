# Contributing to fast

## Before your first pull request

Sign the [Contributor License Agreement](CLA.md). It takes one line in
`CLA_SIGNATURES.md` and one comment in the pull request. Pull requests from
people who have not signed it cannot be merged.

Why: besides fast Community, the maintainer offers a commercial edition, fast
Pro, built on the same core. The CLA lets the maintainer ship your code in
both. In return, every release of fast Community that contains your code is
AGPL-3.0-or-later.

## License of new files

Everything in this repository is AGPL-3.0-or-later. Start every new source
file with:

```rust
// SPDX-License-Identifier: AGPL-3.0-or-later
```

The core does not depend on any edition's code: editions add features
through the extension points in `crates/fast/src/ext.rs`.

## Third-party code

- Do not copy code from other projects into fast unless its license allows it
  under any terms (MIT, Apache-2.0, BSD, ISC, Zlib, or similar), and keep its
  notice.
- Never copy code from GPL or AGPL projects: the CLA could not cover it.
  Reading their file formats from public specifications is fine; copying
  their source is not.
- New dependencies need a permissive license (MIT, Apache-2.0, BSD, ISC, Zlib,
  Unicode-3.0). Ask first for anything else, including MPL-2.0.

## Pull requests

- One topic per pull request.
- `cargo fmt`, `cargo clippy`, and `cargo test` pass.
- Explain what changed and why in the description.
