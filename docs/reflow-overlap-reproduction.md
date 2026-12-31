> Historical Node-based release. See the current README for the Rust package.

# Reproduce issue #25

The fixture uses the real Markdown generator, font normalization, and
`after-paragraph` image insertion. It contains a long Korean table cell, the
following row, and a rectangle between two paragraphs. The rectangle is a local
SVG; no external assets or credentials are required.

From `packages/gpt-codex-hwp`, after installing dependencies and building:

```sh
node --import tsx --test benchmarks/reflow-overlap-repro.test.ts
node --import tsx benchmarks/reproduce-reflow-overlap.mjs
```

The second command prints a new temporary directory containing `source.md`,
`source.hwpx`, `mixed.hwpx`, and their reflow SVG/PNG previews. An optional output
directory argument must not already exist. Keep these generated artifacts outside
the repository. Open both HWPX files in Hancom separately for a native-layout
comparison; synthetic reflow alone cannot establish native layout correctness.

The original fixture placed its last baseline at 356.70 pt with a row bottom
at 356.79 pt, leaving less than the requested 1.41 pt bottom padding. The
renderer measured text without margins and applied the top margin when drawing.
The generator now sets each eligible row to at least the maximum measured
content height plus both margins and updates the table total. The renderer is
unchanged. Existing files, merged cells, nested tables and multi-paragraph
cells are outside this adjustment.

All four geometry checks now pass. The normal validation regression suite
also checks a generated Korean table with two pictures, manifest links, PNG
contents, bottom padding and a round trip through the read tool.

The current `after-paragraph` image case reserves its full height and passes the
neighboring-paragraph geometry check. The image-overlap report is not reproduced
by this fixture; other placements and a native Hancom comparison remain open.
