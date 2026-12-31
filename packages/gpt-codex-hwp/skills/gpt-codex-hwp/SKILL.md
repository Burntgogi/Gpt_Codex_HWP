---
name: gpt-codex-hwp
description: Read HWP and HWPX, preserve a form, or author an editable Korean HWPX document with tables, figures and equations.
---

Use the nine hwp_* tools from the native server. For local packaged use, resolve bin/codex-hwp-native relative to the plugin root (.exe on Windows). Use oneshot --root ABSOLUTE_FOLDER with a UTF-8 request on stdin and parse structuredContent. Grant only a trusted, non-root folder chosen for the task. Never widen the grant or overwrite an existing file.

Read START.md for the schema and examples. For a large document, use hwp_read with text_only and queries. Request include_styles when copying typography. Preserve a user's existing form with hwp_fill_form or hwp_patch_document, inspect unmatched fields and compare output. Use hwp_generate_hwpx to create a new file. Read back the saved document, call hwp_validate with layout_check, and report unresolved warnings. Preview estimates do not establish printed pagination.
