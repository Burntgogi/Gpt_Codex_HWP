# Native architecture

The Rust executable owns stdio MCP and oneshot dispatch. workspace.rs checks the operator's root, schemas, file identity and exclusive publication. The fixed-path server in mcp.rs grants narrower access. text.rs projects HWPX with a streaming XML reader and ole.rs reads HWP 5. hwp5.rs inspects compressed definitions and referenced pictures on request. session.rs reuses the search index and spills blocks to a temporary file.

compose.rs streams ZIP entries. edition.rs maps authored sections, named fields, numbering, captions and notes to paragraph controls. typography.rs extracts portable style values. merged.rs validates and sizes grid spans. The editor copies untouched ZIP members with raw_copy_file, preserving original style definitions. audit.rs checks cross references. visual_layout.rs and visual_preview.rs estimate the printed sheet without invoking Hancom.

Use the native package builder in scripts under the package directory. Packaging includes the host executable, documentation, plugin metadata, license texts and a SHA-256 manifest.
