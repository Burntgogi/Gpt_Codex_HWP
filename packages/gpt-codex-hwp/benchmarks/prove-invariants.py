"""Optional developer checks. Requires z3-solver. No input documents or network."""
from z3 import And, If, Ints, Not, Solver, sat
from invariant_checks import prove


# literal-search.ts. A successful match starts at a scalar boundary. For
# well-formed text a cut inside a surrogate pair moves one code unit left.
n, at, length, left, right = Ints("n at length left right")
lo = If(at < 96, 0, at - 96)
hi = If(at + length + 96 > n, n, at + length + 96)
match = [0 <= at, 1 <= length, length <= 128, at + length <= n, n <= 256 * 1024**2]
cuts = [left >= 0, left <= 1, right >= 0, right <= 1,
        left <= lo, right <= hi - at - length]
prove("search advances and terminates", match, And(0 <= n - (at + length), n - (at + length) < n - at))
prove("first excerpt contains the match", match + cuts,
      And(0 <= lo - left, lo - left <= at, at + length <= hi - right, hi - right <= n))
# Up to nine decimal offset digits, brackets and a space.
prove("batch quote budget", match + cuts, (hi - right - lo + left + 12) * 180 <= 64_000)

# generated-tables.ts. Integer HWPUNIT model after measuring wrapping.
base, pitch, height, lines, top, bottom, other = Ints("base pitch height lines top bottom other")
body = (lines - 1) * pitch + height
metrics = [base > 0, pitch > 0, height > 0, lines >= 1, top >= 0, bottom >= 0, other >= 0]
old = If(base >= body, base, body)
example = Solver()
example.add(*metrics, base == 1500, pitch == 1600, height == 1000, lines == 2,
            top == 141, bottom == 141, old < top + body + bottom)
if example.check() != sat:
    raise AssertionError("missing old layout counterexample")
print("old row counterexample", example.model().eval(old), "<", example.model().eval(top + body + bottom))
required = top + body + bottom
current = If(base >= required, base, required)
row = If(other >= current, other, current)
prove("row max preserves old height and every measured cell margin", metrics,
      And(row >= old, row >= other, row - top - body >= bottom))

# generated-images.ts. Unique picture and instance IDs within one generated group.
i, j, a, b = Ints("i j a b")
prove("distinct picture and instance IDs",
      [1 <= i, i <= 16, 1 <= j, j <= 16, 0 <= a, a <= 1, 0 <= b, b <= 1],
      (100_000_000 + 2*i + a == 100_000_000 + 2*j + b) == And(i == j, a == b))
used, size, remaining = Ints("used size remaining")
budget = 8 * 1024**2
prove("aggregate image budget induction",
      [used >= 0, used + remaining == budget, size > 0, size <= remaining],
      And(used + size <= budget, remaining - size >= 0, used + size + remaining - size == budget))

# literal_search.rs: trie node, term, queue and UTF-16 transport bounds.
terms, added, before, length = Ints("terms added before length")
prove("one more term fits trie and BFS queue",
      [0 <= terms, terms < 180, 0 <= before, before <= terms * 128,
       1 <= length, length <= 128, 0 <= added, added <= length],
      And(before + added < 180 * 128 + 1, before + added < 65536, before + added + 1 <= 32768))
# An automaton self-loop emits a contiguous range of candidate start
# positions. The first accepted start cannot overlap the previous hit.
lo, hi, end = Ints("lo hi end")
start = If(lo >= end, lo, end)
for width in range(1, 129):
    more = (hi - start) / width
    last = start + more * width
    next_start = last + width
    prove(("non-overlap count", width),
          [lo >= 0, end >= 0, start <= hi, hi + width <= 256 * 1024**2],
          And(start >= end, start >= lo, more >= 0,
              last <= hi, next_start > hi, next_start <= 256 * 1024**2,
              (more + 1) * width <= 256 * 1024**2), emit=False)
print("proved bulk count and next unmatched position for all 128 widths")

# For snapshots committed after an asynchronous parse, clearing the session
# increments its generation and invalidates all outstanding completion tokens.
gen, clears, now, created = Ints("gen clears now created")
can_commit = gen == gen + clears
can_reuse = And(can_commit, now < created + 30_000)
prove("expired or cleared entries cannot hit",
      [gen >= 0, clears >= 0, now >= created, (clears > 0) | (now >= created + 30_000)],
      Not(can_reuse))
