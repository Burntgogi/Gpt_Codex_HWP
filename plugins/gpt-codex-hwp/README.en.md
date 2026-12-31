# Codex HWP

Local Rust tools for reading HWP 5 and HWPX, filling an existing form, and writing editable HWPX with tables, pictures and equations.

Build the host ZIP with Rust 1.93+ and Python 3.11+ using `python -B packages/gpt-codex-hwp/scripts/package-native.py`. Extract the ZIP. Start `bin/codex-hwp-native mcp --root /absolute/path/to/docs` with a trusted existing document folder. Use the .exe suffix on Windows. The packaged binary runs independently.

Use `tools/list` for schemas. Select `hwp_read` with `include_styles` for typography, `hwp_fill_form` for named fields and `hwp_generate_hwpx` for new documents. `hwp_validate` checks package structure. The SVG preview estimates font metrics and pagination. Confirm final page layout in Hancom before printing.

[Usage](../../docs/native-engine.md) · [Security](../../SECURITY.md) · [License](LICENSE)
