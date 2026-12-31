# Third-Party Notices

Gpt_Codex_HWP project-authored code is distributed under SE-PL-P-1.2 (`LICENSE`).
The third-party components, test fixtures, and production inputs below remain
subject to their respective upstream copyrights and licenses; inclusion or
packaging alongside this project does not relicense them as SE-PL-P-1.2.
Preserve these notices in source and binary distributions.

## Rust Native Runtime Dependencies (`Cargo.lock`)

The standalone native executable (`codex-hwp-native`) is built exclusively from
locked Rust crates pinned in `packages/gpt-codex-hwp/rust/Cargo.lock` (104
external crates per target platform across Windows x64, Linux x64, and macOS
arm64). Every crate in the dependency graph uses a permissive license (`MIT`,
`Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `Zlib`, `0BSD`, `CC0-1.0`,
`Unlicense`, or `Unicode-3.0`); no GPL, LGPL, AGPL, or MPL crates are linked.

Key direct crates include:

- `resvg` / `usvg` / `tiny-skia` / `fontdb` (`MIT OR Apache-2.0`) — SVG parsing and rasterization
- `rustybuzz` (`MIT`) and `ttf-parser` (`MIT OR Apache-2.0`) — OpenType shaping and font metric parsing
- `quick-xml` (`MIT`), `roxmltree` (`MIT OR Apache-2.0`), `serde` / `serde_json` (`MIT OR Apache-2.0`) — XML and JSON handling
- `zip` (`MIT`), `flate2` (`MIT OR Apache-2.0`), `cfb` (`MIT`) — HWPX ZIP and HWP 5 OLE/CFB container parsing
- `image` / `png` (`MIT OR Apache-2.0`), `base64`, `sha2`, `crc32fast`, `memchr`, `simdutf8`, `same-file`, `tempfile` (`MIT OR Apache-2.0` / `Unlicense OR MIT`)

When packaging a release archive (`scripts/package-native.py`), the complete
verbatim upstream `LICENSE` / `NOTICE` texts for every transitive crate in the
target platform build are automatically compiled into `RUST-NOTICES.txt` inside
the archive and verified by `SHA256SUMS`.

## rhwp Test Fixture

- Repository: <https://github.com/edwardkim/rhwp>
- Release / revision: `v0.7.17` (`03351190ec35436e58cbfee0aa9278a8fdc04a59`)
- Copyright: `Copyright (c) 2025-2026 Edward Kim`
- License: MIT (full license text retained at `packages/gpt-codex-hwp/tests/fixtures/rhwp/LICENSE`)
- Use in this project: pinned public HWP 5 regression fixture `packages/gpt-codex-hwp/tests/fixtures/rhwp/re-01-hangul-only-hancom.hwp` (provenance recorded in `provenance.json`). The previous `@rhwp/core` npm runtime dependency has been removed.

## Pixelify Sans

- Repository directory: <https://github.com/google/fonts/tree/main/ofl/pixelifysans>
- Source repository recorded by Google Fonts: <https://github.com/eifetx/Pixelify-Sans>
- Source commit recorded by Google Fonts metadata: `39df74aba80df8157546034b878e8be1eb565ced`
- Copyright: `Copyright 2021 The Pixelify Sans Project Authors (https://github.com/eifetx/Pixelify-Sans)`
- License: SIL Open Font License, Version 1.1 (`OFL-1.1`)
- Use in this project: production-only typography input for rasterizing the title into `assets/gpt-codex-hwp-banner.png`. No font files are bundled in the repository, plugin, or generated HWPX documents; only the rendered PNG is distributed.

## Historical Pre-Rust Runtime Note

Earlier TypeScript/Node.js revisions (through v0.3.8) relied on npm packages
including `kordoc`, `@rhwp/core`, `@modelcontextprotocol/sdk`, `sharp`
(`libvips`, LGPL-3.0-or-later), `jszip`, `cfb`, `markdown-it`, `@xmldom/xmldom`,
`saxes`, `xmlchars`, `fast-uri`, `zod`, and adapted Python packaging ideas from
`hwpx-editing-skill` (MIT). Those Node.js/TypeScript/Python runtime files and
`package-lock.json` dependencies have been removed from the shipped native Rust
runtime and are no longer distributed in release archives.
