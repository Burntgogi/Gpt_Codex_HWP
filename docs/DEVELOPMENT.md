# Rust development

Work from packages/gpt-codex-hwp. The source needs rustc 1.93 or newer, Cargo and the locked crates. The XML shell and tool schemas are versioned inputs.

```sh
cargo build --locked --release --manifest-path rust/Cargo.toml
cargo test --locked --release --manifest-path rust/Cargo.toml -- --include-ignored
python -B scripts/package-native.py
python -B benchmarks/verify-all.py
```

For the combined check, install rustfmt and Clippy plus Python psutil, Pillow and z3-solver. Add pywin32 on Windows and pass --hancom to open the generated document, check pagination and inspect a binary HWP conversion. Only grant access to the generated test file. Reports and the single HWPX are under benchmark-output.

The root package.json is restricted to repository policy checks. It does not install or launch the plugin. The optional korean-official-doc plugin is independent.

The release check accepts --large-write to exercise the 384 MiB image mode with a temporary 300 MiB HWPX, including pixel comparisons after extraction. Allow at least 2 GiB of scratch space in addition to Cargo outputs. --policy enables the Node repository tests. --compare-39 requires the pinned Windows package in benchmark-output. --cross-check accepts a rustup target and is repeatable. A cross-check does not run the target binary.

The workflow exercises the host binary on Windows x64, macOS arm64 and Linux x64, and builds per-platform release archives in `release-verify.yml` (including `bin/hancom-preview.ps1` AST syntax and negative-input checks on Windows without requiring Hancom COM). Windows ARM64 receives a compile check. Before publishing, review the per-stage results, distinguish sample-based checks from actual Hancom rendering, and validate client registration on each intended host.

## Pre-release Hancom COM checklist (Windows with Hancom HWP)

GitHub-hosted Windows runners do not have Hancom HWP installed. Before tagging a release, run the live COM checks on a Windows machine with Hancom HWP:

1. `python -B packages/gpt-codex-hwp/benchmarks/verify-all.py --hancom` (approve only the generated temporary `통합검증.hwpx` access prompt; verify 2 pages, text extraction, 96 dpi bitmap render, and HWP 5 round-trip).
2. `powershell.exe -NoProfile -File .\packages\gpt-codex-hwp\scripts\hancom-preview.ps1 -InputPath <test.hwpx> -OutputPath <out.svg> -FirstPage 1 -PageCount 2` (verify SVG output and non-empty JSON metadata).

## macOS community review checklist

For macOS arm64/x64 users verifying a release candidate locally:

1. Run `cargo test --locked --release --manifest-path packages/gpt-codex-hwp/rust/Cargo.toml` and `python -B packages/gpt-codex-hwp/benchmarks/verify-all.py`.
2. Render a Korean HWPX document with `hwp_render_preview` (both default `<text>` and `glyph_paths: true`) and report macOS version, `measured_glyphs` / `unmeasured_glyphs` (confirming `Apple SD Gothic Neo` / `AppleMyungjo` fallback), and any visual layout discrepancy.
