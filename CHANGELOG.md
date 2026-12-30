# Changelog

This file records release tags and their publication status. Work under `Unreleased` is not a release claim.

## [Unreleased]

## [0.4.0] - 2026-12-30

### Highlights
- Replaced the Node.js/TypeScript/Sharp runtime with a standalone Rust native engine (`codex-hwp-native`) requiring no Node.js, npm, Python, or external native libraries at runtime.
- Eliminated LGPL runtime dependencies (`@img/sharp-libvips`); all 104 locked Rust external crates per platform use permissive licenses (`MIT`, `Apache-2.0`, `BSD-2/3`, `Zlib`, `0BSD`, `CC0-1.0`, `Unlicense`, `Unicode-3.0`) with verbatim `RUST-NOTICES.txt` bundled in every release archive.

### Reading, Editing, and HWPX Generation
- Implemented bounded streaming HWP 5 (OLE/CFB) and HWPX readers with session reuse (`reuse`, `snapshot_fingerprint`), UTF-16 range reads, multi-pattern search, style extraction, and image extraction.
- Added standalone HWPX composition supporting multi-section layouts, columns, headers/footers, page numbers, merged tables, inline/floating images, footnotes/endnotes, equations, form filling, and preserve-format patching.

### Standalone Preview Engine (`hwp_render_preview`)
- Added `visual_font.rs` with shared `fontdb` resolution, direct `rustybuzz` run shaping, combining-mark/ZWJ cluster preservation, and optional `glyph_paths: true` SVG `<path>` outlining (with `.notdef` guard falling back to `<text>` when host fonts lack a script).
- Implemented HWP-aligned layout rules including nested/merged table splitting, repeating headers, cell margins/vertical alignment, paragraph `condense` (space-only compression with 1 px floor), `relSz`, superscript/subscript baseline and height handling, tab stops/leaders, `SQUARE` wrap `vertOffset`, and cross-platform Windows/Linux/macOS font fallbacks (graceful estimation when no Korean font is installed).

### Release & Verification Pipeline
- Expanded `.github/workflows/release-verify.yml` to build and attest release archives across Windows x64, Linux x64, and macOS arm64.
- Added automated PowerShell AST syntax and negative-input checks for Windows-only optional `bin/hancom-preview.ps1` without requiring Hancom COM on CI runners.
- Updated `THIRD_PARTY_NOTICES.md`, `docs/native-engine.md`, and `docs/DEVELOPMENT.md` (including pre-release Hancom COM and macOS community review checklists).

## [0.3.8] - 2026-12-12

- Cut verified public release tag with neutral contributor commit identity (`v0.3.7` tag was not published due to squash-merge committer mismatch in `release:artifacts`).
- Ships owner-only POSIX permissions for `hwp_read` Markdown exports, Hono security update, and `cross-spawn@7.1.2` in both source and runtime lockfiles.

## [0.3.7] - 2026-12-12 (unreleased tag)

- Create Markdown exports from `hwp_read` with owner-only permissions on POSIX.
- Include the Hono security update and the cross-spawn 7.1.2 lockfile update.

## [0.3.6] - 2026-11-04

- Update Zod and the MCP SDK and resolve remaining npm dependency advisories.
- Ship Kordoc as a document library without its standalone CLI and MCP.
- Audit both source and distribution lockfiles in Security policy CI.

## [0.3.5] - 2026-10-21

Publication requires this version's own full immutable-tag gate, all three strict
subject attestations and four original public assets from the same run. Confirm
actual status on the [GitHub Release](https://github.com/Burntgogi/Gpt_Codex_HWP/releases/tag/v0.3.5);
prepared source alone is not a publication record. Require actual isolated-profile
upgrade, verified ZIP/cache byte comparison, explicit install, doctor and document
operation with one-shot/descendant exit before claiming upgrade success.

- Select the first actual allowlisted TAP error chronologically rather than by
  configured-code order. A real multi-failure child changed `LATER_FIXED_FAILURE`
  to `FIRST_FIXED_FAILURE`; both child and file remained failed. The permanent
  real-child regression failed before and passed after.
- Forward the existing strict public-process observer to the bounded history
  batch. Keep both `pc17` replacement-ref private-tree security findings assertions,
  workload, policy and bounds; retain the original exception as cause and report
  the fixed stage or existing safe process enum. Actual Git `cat-file` fault smoke
  changed coarse `pc17` to `pc17-replace-scan`, with exit 1 in both versions.
- Remove the obsolete catalog entry for the deleted source-copy test and use a
  semantic oracle flag instead of the brittle `rv32` ordinal. Retire incidental
  source/default/whole-output/mock-echo assertions rather than re-pinning them.
- Make the shared real-worker crash fixture wait on a test-owned four-byte
  ready-observed gate before its uncaught error. Migrate both direct-client and
  MCP factories; keep production protocol and all resource/termination limits.
  Controlled real-worker ordering fails before and passes after; the original
  macOS instance remains unproven. OOM-signature classification is not a claim
  of actual heap exhaustion.
- Preserve original material-head [CI 39661963812](https://github.com/Burntgogi/Gpt_Codex_HWP/actions/runs/39661963812):
  macOS/Linux passed, Windows one-shot cleanup failed at helper sampling.
  Sampling includes snapshot/open/parent/state/working-set and command completion;
  retain only those fixed operation enums through the original bounded ERROR
  reason and strict public diagnostic, without paths/PIDs/raw error text.
- Keep native C# binary, permissions, mode-1, identity, measured RSS,
  execution/capture/cleanup bounds and stress workload unchanged. The PowerShell
  operation label does not change authority, execute a query or establish cleanup.
  This preserves evidence, not the unknown original native/`pc17` cause; no native,
  RSS, cleanup, default-user or physical Mac/Claude/Hancom GUI success is implied.
- Use plugin `0.3.5+codex.20261021184753` and Claude cache
  `0.3.5-codex.20261021184753`; preserve all older immutable tags and public v0.3.1.

## [0.3.4] - 2026-10-21 (immutable unpublished candidate)

Neutral owner `58d48d0eb76914245ee2142a6f6681008c8a6f24` exactly matched normally
merged main `931f82bfe2c0babc60caf2c0f7726f05bcbad936` by tree. All PR checks in
[CI 39647945797](https://github.com/Burntgogi/Gpt_Codex_HWP/actions/runs/39647945797)
and [Security 39647945795](https://github.com/Burntgogi/Gpt_Codex_HWP/actions/runs/39647945795),
plus original [main CI 39649661879](https://github.com/Burntgogi/Gpt_Codex_HWP/actions/runs/39649661879)
and Security passed; protection was unchanged. Original
[full tag gate 39651543739](https://github.com/Burntgogi/Gpt_Codex_HWP/actions/runs/39651543739)
passed initial 10 MiB smoke, then failed node-tests with
`WINDOWS_REPOSITORY_TEST_CASE case=pc17 status=failed`. No artifacts, attestation
or release followed. Later actual instrumented full-file
[Windows diagnostic 39653661700](https://github.com/Burntgogi/Gpt_Codex_HWP/actions/runs/39653661700)
passed every replacement stage with no `historyFailures`; it is neither original
failure recovery nor historical-cause proof. Preserve this tag and its runs.

- Preserve the first bounded Windows Node failure receipt through the release
  wrapper instead of replacing it with a later coarse file receipt. Reject
  malformed/private fields; receipt observation is not cleanup authority.
- Preserve the first allowlisted benchmark supervisor error instead of masking
  it with later generic channel errors. Actual error-child before/after proof
  establishes receipt retention, not the cause of the original Windows stress
  cleanup failure or native cleanup success. Keep all original resource bounds.
- Remove the duplicated MCP tool-name list and redundant not-throw wrapper;
  validate the actual initialized server against the existing complete catalog.
- Retire source/command-copy assertions rather than pinning implementation text.
  Retain actual stage execution, failure precedence, privacy and resource bounds.
- Align the English Claude Code installation tag and cache identity with v0.3.4
  metadata rather than directing users to the unpublished v0.3.3 candidate.

## [0.3.3] - 2026-10-21 (unpublished candidate)

All four PR checks passed and the protected merge preserved the exact tree.
Original postmerge Windows runtime smoke then failed at helper sampling; the
immutable tag's full gate also failed in MCP smoke. No release assets or
attestations were produced. Preserve the tag; later passing diagnostics do not
recover the original failures or identify their historical causes.

- Share bounded immutable Git blob batches between artifact production,
  verification and platform receipts; remove per-runtime-file process fan-out.
  Preserve content, identity, privacy, framing and file/aggregate byte bounds.
- Preserve original stopped-run TAP and lifecycle evidence without turning
  passing TAP, termination settlement or a helper result into cleanup proof.
  Keep execution, grace and capture limits unchanged. Real-child before/after
  probes retain failure and independently verify group absence.
- Both variants passed both orders of the bounded Windows experiment.
  Completion times improved; the old main timeout's exact cause remains unknown.
  Retire default-only and source-regex assertions, not behavior coverage.
- Isolate mutable projection sources so privacy rejection tests cannot modify
  the checkout or interfere with real runtime verification. Synchronize real
  SIGTERM cancellation on handler readiness instead of a fixed sleep, keep
  existing test/close deadlines, and dispose the completed close timer.
- Order the Windows detached-descendant crash fixture after actual liveness
  observation instead of assuming progress arrives before a 100 ms self-kill.
  Require native Job Object mode 1, measured RSS and verified zero membership;
  reject non-ESRCH process-probe failures rather than accepting unknown cleanup.
  Keep the existing execution and cleanup deadlines.
- Include the Linux reparenting correction from the unpublished v0.3.2 candidate
  and the markdown-it 14.3.3 security fix from published v0.3.1.
- Use fresh plugin `0.3.3+codex.20261021134251` and Claude cache
  `0.3.3-codex.20261021134251`. Require its own exact-tag full gate,
  same-run attestation and original assets; preserve previous tags and releases.

## [0.3.2] - 2026-10-21 (unpublished candidate)

The immutable tag's full gate and attestation passed, but original postmerge
main Windows artifact tests timed out. No GitHub Release was published; preserve
this tag and candidate artifacts rather than retagging or replacing them.

- Preserve measured Linux RSS across normal reparenting of the same
  PID/process-group/start identity. Reject process-group or start-identity
  drift both within a sample and between bounded attempts. Reuse the existing
  stable-identity comparison; do not widen sampling or cleanup limits.
- Reproduce the rejection with actual Linux processes before the change,
  then prove real VmRSS equality and independent group cleanup afterward.
  All seven new boundary regressions fail before and pass after.
  The old CI instance's stage-only log does not identify its exact cause.
- Retire implementation/prose/default-stage and whole-output assertions rather
  than re-pin them. Retain failed-status, RSS, privacy and verified-cleanup
  requirements, with legacy retirement provenance recorded.
- Use fresh plugin `0.3.2+codex.20261021115738` and Claude cache
  `0.3.2-codex.20261021115738`. Keep published v0.3.1 unchanged;
  publication requires its own immutable-tag full gate and same-run attestation.
- Correct cache-retention guidance and remove the obsolete v0.2.2 downgrade
  instructions; recovery targets the prior patched public release.

## [0.3.1] - 2026-10-21

- Published [v0.3.1](https://github.com/Burntgogi/Gpt_Codex_HWP/releases/tag/v0.3.1)
  after [immutable-tag full gate and attestation run 39589053351](https://github.com/Burntgogi/Gpt_Codex_HWP/actions/runs/39589053351).
  Only that run's four original assets were published. All three subject
  signatures bind the exact source SHA/ref, workflow@tag and hosted run;
  GitHub asset digests match the independently verified originals.

- Update source and generated-runtime markdown-it from 14.3.1 to 14.3.3 for
  [GHSA-gfr2-rv44-r23c](https://github.com/markdown-it/markdown-it/security/advisories/GHSA-gfr2-rv44-r23c),
  [GHSA-r7fv-28h4-cvq7](https://github.com/markdown-it/markdown-it/security/advisories/GHSA-r7fv-28h4-cvq7),
  and [GHSA-vfgh-jcmw-g37q](https://github.com/markdown-it/markdown-it/security/advisories/GHSA-vfgh-jcmw-g37q).
  Keep the existing 14.x API and parser options; no new PDF or MCP surface is enabled.
- Use plugin version `0.3.1+codex.20261021043114` and Claude Code cache
  directory `0.3.1-codex.20261021043114`, distinct from v0.3.0. Reinstall,
  explicitly install the runtime, run doctor, restart the host, and verify one
  document operation before removing any older working runtime.
- Document the verified Codex marketplace pin-change sequence: remove only
  the source registration, register the new tag, and reinstall. Codex CLI
  0.162.1 on isolated Linux preserves the old cache through source re-registration,
  then removes it on `plugin add`; the old durable lock and receipt stay unchanged.
  Re-registering the old tag restores its cache and passes doctor without
  reinstalling the old runtime. This is temporary recovery, not a security fix.
- Preserve a bounded ordinal and fixed failure classification from the first
  source-test invocation in CI. Different Windows files failed initially and
  passed later diagnostics, so later success is not a recovered root cause.
  Keep the required checks, behavior tests, resource bounds and failure status.
- Retain fixed Windows Job startup/RSS/GONE/finalization failure boundaries in
  failed CI runtime-install receipts. Never print raw helper reasons or accept
  an unverified process-tree cleanup as success.
- Preserve Linux RSS history when a missing-`VmRSS` read ends with an
  exact-identity terminal process state. Live, unreadable, unknown or reused
  identities still invalidate telemetry; process-group absence remains a
  separate required proof. Sampling and termination bounds are unchanged.

## [0.3.0] - 2026-10-08

- Support Claude Code as a second host for the same plugin folder: a
  repository-root `.claude-plugin/marketplace.json` (marketplace
  `gpt-codex-hwp-local`), a generated `plugins/gpt-codex-hwp/.claude-plugin/plugin.json`
  with the same version as the Codex manifest, runtime-bootstrap detection of
  Claude Code's cache layout (a version directory with `+` replaced by `-`),
  and runtime data under `<CLAUDE_CONFIG_DIR or ~/.claude>/plugin-runtime-data`,
  separate from Codex. Verified on Windows x64 by installing into an isolated
  `CLAUDE_CONFIG_DIR`; Claude Code on macOS is not yet verified.
- Recommend the optional external companions `ai-slop-thresher` and
  `kar-plain` (and the new `korean-official-doc`) once, after an installation
  the user asked for. Nothing is installed automatically.
- Update source and generated-runtime dependencies to fast-uri 3.1.8 and
  markdown-it 14.3.1 for GHSA-hrr3-gc8f-f4qj and GHSA-253c-mchw-3w2r.
- Record runtime preparation failures and fixed, redacted process failure
  reasons in CI smoke and release diagnostics. Intermittent Windows failures
  are still under investigation; this change makes subsequent failures
  distinguishable without exposing raw process output.
- Lower the CI-verified document tier from 100 MiB to 10 MiB. Most Hangul
  documents finish around 1 MiB, so the weekly Compatibility workflow and the
  release gate now run the 10 MiB production one-shot smoke. Documents over
  10 MiB through the unchanged 512 MiB safety ceiling are theoretically
  supported but not verified size by size; `--large-detect 100` remains an
  optional local experiment.
- Reject Windows network (UNC) paths unless an allowed root names that UNC
  share, and accept `.`/`..` relative components that were wrongly rejected
  on Windows.
- Resolve the image-helper Python from a shared list of trusted absolute
  locations (also used by doctor), return `PYTHON_NOT_FOUND` when none exists,
  and pass helper failures such as `ANCHOR_NOT_FOUND` and `INVALID_IMAGE`
  through instead of `ENGINE_PROTOCOL_ERROR`. A helper report that the source
  is not a valid HWPX becomes `SOURCE_HWPX_INVALID`, and any other helper
  failure `IMAGE_INSERTION_FAILED`.
- Count only `Contents/sectionN.xml` when resolving image anchors, matching
  the Python helper, and parse `header.xml` with the DTD-rejecting XML policy.
- Scope hosted-CI pass statements to the release commit they describe, and
  give long-running source test files a larger per-file budget.
- Update @modelcontextprotocol/sdk to 1.32.1 (GHSA-6qxp-vccf-f47h) and
  override proxy-addr to 2.0.8 (GHSA-jqcg-44mw-7w3h). The plugin uses neither
  the OAuth client nor an HTTP server, but the production audit gate now
  passes again.
- Add the optional `korean-official-doc` plugin to both marketplaces: an
  offline, dependency-free linter for 공문서 Markdown drafts that checks date,
  time, and amount notation, item-symbol order, 붙임, and the 「끝」 mark with
  citations to 「행정업무의 운영 및 혁신에 관한 규정」 and its 시행규칙.
  Gpt_Codex_HWP recommends it after installation but never installs it.
- Update the optional @rhwp/core preview and parsing fallback from 0.7.17 to
  0.8.7 (MIT). The APIs this plugin calls are unchanged; the HWP fixture,
  rhwp backend, read-worker, and installed-runtime checks pass.
- Report a fixed, path-free reason with one-shot exit 2
  (`ONESHOT_INVOCATION_ERROR reason=REQUEST_INVALID` and similar).
- When a write fails after outputs were reserved, empty the files whose
  writing started through their own handles so no truncated document
  survives, and report what remains at the output paths (emptied, never
  written, complete, or possibly partial). Files are never removed by name.
  A failure after writing started returns the cause's code, or
  `OUTPUT_WRITE_FAILED` when the cause has none (previously
  `HWPX_GENERATION_ERROR` for generation); a failure before any byte was
  written keeps the original error.
- Accept Windows 8.3 short-name paths that contain no links and the macOS
  `/tmp`, `/var`, and `/etc` system aliases by rewriting them to their
  canonical form instead of rejecting them as linked paths.
- Document that macOS process supervision uses Python, and give doctor a
  macOS-specific remediation for `PYTHON_UNAVAILABLE`.
- Count the bytes a ZIP entry actually decompresses to when reading the
  protection manifest, header.xml, and sections, instead of trusting the
  size declared in the ZIP headers.
- Remove unused source (`path-policy.ts`, three test-only path helpers, and
  `scripts/verify-runtime-diff.mjs`).
- Stabilize hosted test runs: retry recursive cleanup, align ACL helper
  timeouts with the product, wait for the CIM process monitor before
  starting the helper, and give desktop CI jobs a 90-minute budget.
- Allow work-in-progress entries under Unreleased in the release identity
  test, refresh stale README statements, extend `.gitignore`, and mark the
  generated runtime as generated for GitHub.
- Split `document-child-client.ts` (3,756 lines) into Windows Job
  supervisor, POSIX telemetry, macOS identity, and shared primitive modules
  without behavior changes.
- Resolve the Python used for macOS process identity from the same trusted
  locations as the image helper, preferring Homebrew over the
  `/usr/bin/python3` stub.
- After a pre-release security audit, scan protected inline spans and HTML
  table tags for the underscore escaper in linear time (crafted Markdown made
  the previous regexes quadratic and could hold generation until its
  deadline), and make the `korean-official-doc` linter linear on long
  whitespace, zero, and digit runs.
- Release as 0.3.0 with plugin version `0.3.0+codex.20261008150000`, so the
  changed runtime cannot reuse the published v0.2.7 runtime directory. The
  minor version records the behavior changes for 0.2.x users listed in the
  release notes.
- Keep underscores inside identifiers such as `Gpt_Codex_HWP` and
  `hwp_detect_format` when generating HWPX. Kordoc treated them as emphasis
  and dropped the underscores; generation now escapes intraword underscores
  the way CommonMark reads them. Patching was unaffected and is unchanged.
- Previewing HWPX that has no Hancom layout cache, such as documents this
  plugin generates, without `reflow: true` now returns the actionable
  `PREVIEW_REFLOW_REQUIRED` instead of `ENGINE_CRASH`. Approximate synthetic
  layout stays an explicit opt-in.
- Fix issues found by an adversarial review of this branch: decide on UNC
  paths before any filesystem access (8.3 expansion could otherwise contact
  the host); keep reading documents from mapped network drives, whose realpath is a
  UNC share, while still refusing to write to that share;
  report reserved outputs accurately after a failed write; pass
  `LOCALAPPDATA` to the document child so the per-user `py.exe` is found;
  select the helper Python by the same 3.10 rule doctor uses; leave HTML
  tables that Kordoc renders, closed `$$` math, and single-backtick code spans
  unescaped; take `Preview/PrvText.txt` from a second Kordoc generation of the
  unescaped Markdown (only when an escape was added, so such documents are
  generated twice); forward the larger per-file budget to the benchmark
  runner; reject unsupported smoke sizes in their own `size` stage; and fix
  the official-document linter for itemized 붙임, compound nouns ending in 금,
  저녁/밤/새벽 times, and 저녁 12시.
- Fix issues found by a release-readiness review: give `mcp-smoke` a 240 s
  per-test limit (preparing its runtime runs a networked `npm ci`) and
  `allowed-roots` a 300 s file budget; run the Claude Code host-detection,
  runtime-installation, one-shot, and one-shot schema tests in the PR and
  release profiles (45 files); run the official-document linter tests on
  Windows, macOS, and in `npm test`; keep the Windows failure diagnostic
  running the source tests after a repository failure and map the last
  public-content case (pc63); bound the decompressed size of section XML read
  for image anchors; start the macOS process-identity Python in isolated mode
  (`-I`) from `/` with a minimal environment; skip relative `SystemRoot` and
  `LOCALAPPDATA` values when listing trusted Python locations; and tie the
  `korean-official-doc` content to its manifest version.

## [0.2.7] - 2026-09-29

- Fixed the dependency advisories reported in issue #18. Updated
  @xmldom/xmldom, sharp, fast-uri, hono, qs, and ip-address in the source
  and generated-runtime dependency graphs; both production audits now report
  zero known vulnerabilities.
- Enabled well-formed XML serialization for the HWPX font-integrity path while
  preserving valid UTF-8 XML declarations and the existing document contract.
- Fixed dependency audit reporting so it includes every advisory without
  duplicate rows across source and runtime locks.
- Assigned a new plugin build identity so this release cannot reuse the
  published v0.2.5 runtime directory.

## [0.2.6] - 2026-09-29

- Preserved this immutable tag as an unpublished candidate. Its GitHub squash
  commit did not meet the release artifact builder's author and committer
  identity requirement, so the release gate stopped before attestation.
  No GitHub Release or distribution assets were published for v0.2.6.
- The dependency and document fixes were carried into v0.2.7 without changing
  their behavior.

## [0.2.5] - 2026-08-10

- Replaced the monolithic release Node test stage with a bounded per-file runner
  over the exact 26 repository and 41 source test files. Inventory drift fails
  closed, fixed privacy-safe receipts are preserved, and no tests or coverage
  were removed.
- Reused the bounded Windows descendant-tree terminator for every isolated Node
  and SVG path and now waits for both child close and termination settlement.
- Made the synthetic Git-history mode-120000 checkout independent of the host's
  `core.symlinks` setting without weakening the committed-tree policy check.
- User runtime and tool behavior are unchanged from the v0.2.4 candidate.

## [0.2.4] - 2026-08-09

- Preserved this immutable tag as an unpublished candidate after the hosted
  Windows release gate exposed another execution-portability boundary; no GitHub Release or distribution assets were created for v0.2.4.
- Superseded the immutable, unpublished v0.2.3 candidate without publishing it.
- Made the installed-runtime failure receipt portable by validating its
  environment-dependent stderr byte count within the existing bound instead of
  requiring one exact value. User runtime and tool behavior are unchanged from
  the v0.2.3 candidate.

## [0.2.3] - 2026-08-08

- Preserved this immutable tag as an unpublished candidate after the hosted
  Windows release check exposed a portability-only assertion; no GitHub Release
  or distribution assets were created.
- Serialized repository Node test files to prevent shared runtime projection
  races and reduce peak CI process count.
- Added a bounded first-failure phase and TAP ordinal to release verification
  without exposing raw output, paths, environment variables, or document data.
- Prepared installation guidance for the candidate one-shot lifecycle and
  retained all nine internal one-shot contracts.
- Added an explicit verified runtime installer outside the Codex-managed cache
  so plugin cache rehydration does not remove production dependencies.
- Canonicalized hosted-runner temporary roots before installed-runtime work.
- Aggregated worker-only, child-only, and mixed cleanup receipts fail-closed
  and verified zero remaining supervised process trees.
- Updated source and generated-runtime locks to `fast-uri 3.1.5`, `hono 4.13.1`,
  and `ip-address 10.4.0`, with zero known production vulnerabilities.

## [0.2.2] - 2026-08-01

- Added bounded Windows x64, macOS arm64, Linux, and Security pull-request
  gates plus a scheduled/manual full compatibility workflow.
- Established 100 MiB as the CI-verified document support envelope while
  retaining 256 and 512 MiB as explicit, non-guaranteed local experiments.
- Fixed installed-runtime smoke initialization on hosted Windows and macOS by
  reusing the verified canonical temporary root instead of its runner alias.
- Added privacy-safe lifecycle diagnostics, exact process-cleanup receipts,
  stale-run cancellation, and fail-closed release preflight handling.
- Fixed valid GPG-signed commits with empty signature continuation lines being
  misclassified as malformed Git history during the public-history scan.
- Replaced default persistent MCP registration with nine internal one-shot
  contracts while retaining explicit manual MCP compatibility for all nine.

## [0.2.1] - 2026-07-22

- Published the first public 0.2 series release without changing immutable
  v0.1.0-v0.1.4 release bytes.
- Pinned the MCP SDK's transitive `@hono/node-server` adapter to security-fixed
  2.0.11 and verified zero known production vulnerabilities in source and
  compact runtime locks.
- Moved release-subject generation to the validated Windows x64 gate and
  parameterized immutable tag, exact SHA, and SemVer attestation inputs.
- Preserved `v0.2.0` as an unpublished candidate tag after the security
  advisory appeared; no GitHub Release was created for that candidate.

## [0.2.0] - 2026-07-22

- Tagged a release candidate that was withdrawn before publication after a new
  production dependency advisory appeared.
- Added SHA-pinned Windows x64, macOS arm64, and Security policy gates plus a
  non-publishing artifact attestation workflow and declarative repository policy.
- Added public-source hardening, governance controls, reproducible ZIP/SBOM/
  provenance artifacts, and an actual generated HWPX result preview.

## [0.1.4] - 2026-07-13

- Published the Windows x64 validated HWP-read-only/HWPX-write release.
- Added authenticated Kordoc 3.18.1 provenance, compact runtime dependencies,
  release privacy checks, and exact nine-tool smoke verification.

## [0.1.3] - 2026-07-13

- Prepared an immutable installation target and clarified tag-pinned installation.

## [0.1.2] - 2026-07-13

- Corrected release and installation metadata for the packaged runtime.

## [0.1.1] - 2026-07-13

- Added agent-assisted installation guidance and aligned the packaged MCP server
  version with release metadata.

## [0.1.0] - 2026-07-12

- Published the initial Windows x64 validated Gpt_Codex_HWP release.

[Unreleased]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.3.7...HEAD
[0.3.7]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.3.6...v0.3.7
[0.3.6]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.3.5...v0.3.6
[0.3.5]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.3.1...v0.3.5
[0.3.4]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.3.1...v0.3.4
[0.3.3]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.3.1...v0.3.3
[0.3.2]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.2.7...v0.3.0
[0.2.7]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.2.6...v0.2.7
[0.2.6]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.2.5...v0.2.6
[0.2.5]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.2.4...v0.2.5
[0.2.4]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.2.3...v0.2.4
[0.2.3]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/Burntgogi/Gpt_Codex_HWP/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/Burntgogi/Gpt_Codex_HWP/releases/tag/v0.2.0
[0.1.4]: https://github.com/Burntgogi/Gpt_Codex_HWP/releases/tag/v0.1.4
[0.1.3]: https://github.com/Burntgogi/Gpt_Codex_HWP/releases/tag/v0.1.3
[0.1.2]: https://github.com/Burntgogi/Gpt_Codex_HWP/releases/tag/v0.1.2
[0.1.1]: https://github.com/Burntgogi/Gpt_Codex_HWP/releases/tag/v0.1.1
[0.1.0]: https://github.com/Burntgogi/Gpt_Codex_HWP/releases/tag/v0.1.0
