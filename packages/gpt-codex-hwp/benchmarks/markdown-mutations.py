"""Reproduce the parser and worker mutations on an isolated copy."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

PACKAGE = Path(__file__).resolve().parents[1]
ROWS = "legacy_row_boundaries_and_trimming"
CELLS = "table_limits_apply_after_unescaping_and_count_the_header"
IMAGES = "image_and_font_limits_before_rounding"
CASES = [
    ("trim", r"s.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}')", "s.trim()", ROWS),
    ("separator", "s.len() >= 3", "s.len() >= 1", ROWS),
    ("image-width", "!(1.0..=1000.0)", "!(0.0..=9000.0)", IMAGES),
    ("cell-bytes", "cell.len() > 16384", "cell.len() > 99999", CELLS),
    ("table-cells", "* cols > 100_000", "* cols > 900_000", CELLS),
    ("alt-text", "if !alt.contains(']')", "if alt.len() <= usize::MAX", IMAGES),
    ("unicode", r"|'\u{ffff}'", "", ROWS),
    ("font", "self.font_pt, 7., 32.", "self.font_pt, 7., 33.", IMAGES),
]


def main():
    build = PACKAGE / "build"
    build.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=build) as folder:
        root = Path(folder)
        source = root / "rust"
        shutil.copytree(PACKAGE / "rust", source, ignore=shutil.ignore_patterns("target"))
        (root / "examples").mkdir()
        shutil.copyfile(PACKAGE/"examples/oneshot-tool-schemas.json",root/"examples/oneshot-tool-schemas.json")
        tests = [("markdown.rs",name,old,new,"compose::markdown::tests::"+case)
                 for name,old,new,case in CASES]
        tests += [
            ("typography.rs","margin-parent","self.owner == Owner::Table","self.owner != Owner::Table",
             "typography::padding_belongs_to_its_own_table"),
            ("edit.rs","edit-count","self.hits[i] > rule.expected","self.hits[i] > rule.expected + 1",
             "edit::tests::replacement_spans_are_disjoint_nonrecursive_and_counted"),
            ("typography.rs","dominant-tie","pair == normal","pair != normal",
             "typography::tests::dominant_run_is_independent_of_event_splits_and_ties_prefer_normal"),
            ("compose.rs","body-spacing","[0, 20, 10][paragraph]","[1, 20, 10][paragraph]",
             "typography::tests::body_typography_round_trips_for_every_supported_percentage"),
            ("formula.rs","radical",'"{sqrt "', '"sqrt "', "compose::markdown::formula::operators_remain_separate_atoms_at_every_join"),
            ("mcp.rs","handshake","self.phase != Phase::Ready","self.phase != self.phase",
             "mcp::tests::initialization_order_and_notifications_gate_all_writes"),
            ("session.rs","period-tail","data[candidate..] == data[..data.len() - candidate]","data[candidate] == data[0]",
             "session::tests::adaptive_blocks_are_lossless_even_when_samples_mislead"),
            ("session.rs","spill-accounting","self.spill_bytes += bytes.len() as u64;","self.spill_bytes += 0;",
             "session::tests::spill_boundaries_preserve_offsets_and_reject_short_reads"),
            ("media.rs","png-finish","writer.finish()?;","drop(writer);",
             "compose::media::exact_byte_and_pixel_budgets_for_every_aspect_ratio"),
        ]
        for file,name,old,new,test in [("markdown.rs","baseline",None,None,"")]+tests:
            path=source/file
            original=path.read_text(encoding="utf-8")
            if old is not None:
                if original.count(old)!=1:
                    raise RuntimeError("Update mutation anchor "+name)
                path.write_text(original.replace(old,new),encoding="utf-8")
            result = subprocess.run(["cargo", "test", "--locked", "--offline", test, "--", "--test-threads=1"],
                                    cwd=source, env=dict(os.environ, CARGO_TARGET_DIR=str(root / "out")),
                                    capture_output=True, encoding="utf-8", timeout=540)
            path.write_text(original,encoding="utf-8")
            if test:
                valid = (result.returncode == 101 and "test " + test + " ... FAILED" in result.stdout
                         and "0 passed; 1 failed" in result.stdout and "assertion" in result.stdout)
            else:
                valid = result.returncode == 0 and "0 failed" in result.stdout and "running 0 tests" not in result.stdout
            if not valid:
                raise RuntimeError((name, result.stdout[-1300:], result.stderr[-700:]))
            print(json.dumps({"case": name, "test": test, "result": "detected" if test else "pass"}), flush=True)


if __name__ == "__main__":
    main()
