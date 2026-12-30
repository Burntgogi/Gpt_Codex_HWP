---
name: gpt-codex-hwp
description: Read HWP and HWPX, preserve a form, or author an editable Korean HWPX document with tables, figures and equations.
---

Use the nine hwp_* tools from the native server. For local packaged use, resolve bin/codex-hwp-native relative to the plugin root (.exe on Windows). Use oneshot --root ABSOLUTE_FOLDER with a UTF-8 request on stdin and parse structuredContent. Grant only a trusted, non-root folder chosen for the task. Never widen the grant or overwrite an existing file.

Read START.md for the schema and examples. For a large document, use hwp_read with text_only and queries. Request include_styles when copying typography. Preserve a user's existing form with hwp_fill_form or hwp_patch_document, inspect unmatched fields and compare output. Use hwp_generate_hwpx to create a new file. Read back the saved document, call hwp_validate with layout_check, and report unresolved warnings. Preview estimates do not establish printed pagination.

For long files use hwp_read with text_only and structure first, then supply UTF-16 ranges (offset and limit, total limit 64000) for the relevant paragraphs. For image-heavy HWPX generation or extraction, large_images raises the total image allowance to 384 MiB. Confirm adequate disk space and check the returned warnings.

To read a fixed revision across repeated calls, set text_only and reuse, then pass the returned source_fingerprint as snapshot_fingerprint for later ranges on the same path and session. This reads the cached text even if the file changed. Omit snapshot_fingerprint before editing or when checking the latest version. On SNAPSHOT_EXPIRED reopen and recheck the revision.

For a trusted local document on Windows with Hancom installed, the optional bin/hancom-preview.ps1 uses Hancom to render a specific print page range. See START.md. Keep the standard Rust preview for searchable text. Never suppress Hancom access prompts.
