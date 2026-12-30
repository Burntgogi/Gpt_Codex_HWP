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

The workflow exercises the host binary on Windows x64, macOS arm64 and Linux x64. Windows ARM64 receives a compile check. Before publishing, review the per-stage results, distinguish sample-based checks from actual Hancom rendering, and validate client registration on each intended host.
