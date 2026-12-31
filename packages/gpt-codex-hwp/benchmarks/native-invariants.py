"""Optional arithmetic proofs for the native codec. Requires z3-solver.

These are explicit models of the equations in composition, text decoding, ranges, search and sessions.
They are not a proof of the XML parser, filesystem policy or rendering.
"""
from z3 import And, Bools, If, Implies, Ints, Not, Or
from invariant_checks import prove

def definition(name, assumptions, claim):
    prove(name, assumptions, claim, emit=False)
    print("definition", name)


width, left_margin, right_margin, gap = Ints("width left_margin right_margin gap")
for columns in range(1, 7):
    body = width - left_margin - right_margin - (columns - 1) * gap
    col = body / columns
    prove(f"column fit {columns}", [
        width >= 14000, width <= 284000, left_margin >= 850, left_margin <= 43000, right_margin >= 850, right_margin <= 43000,
        gap >= 0, gap <= 14200, body > columns * 5000,
    ], And(col >= 5000, col * columns <= body, body - col * columns < columns))

# A 32 pt glyph on its own line. At the old u32 multiply the row could
# appear short enough to fit. A wide intermediate preserves the comparison.
lines = 4195
base = lines * 3200 * 16 // 10
before = ((base * 200) % (2**32)) // 160 + 560
after = base * 200 // 160 + 560
if not before < 20000 < after:
    raise AssertionError("lost overflow witness")
print("old height counterexample", lines, before, after)
font, tracking, ratio = Ints("font tracking ratio")
advance = (font * (If(ratio >= 100, ratio, 100) + If(tracking > 0, tracking, 0)) + 99) / 100
prove("tracked glyph width bounds", [font >= 700, font <= 3200,
      tracking >= -20, tracking <= 30, ratio >= 50, ratio <= 200], And(advance >= font, advance <= 7360,
      advance * 100 >= font * (ratio + tracking), advance * 2 < 2**32))
cell, pad, row, tracking_width = Ints("cell pad row tracking_width")
prove("cell padding leaves one measured glyph", [pad >= 0, pad <= 2000,
      tracking_width >= 700, tracking_width <= 7360, cell >= tracking_width + 2*pad],
      cell-2*pad >= tracking_width)
prove("vertical padding does not wrap", [pad >= 0, pad <= 2000,
      row >= 560, row <= 16385*3200*2+560], And(row-400+2*pad >= 160,row-400+2*pad < 2**32))
used_start, used_end, edit_start, edit_end, source_end = Ints("used_start used_end edit_start edit_end source_end")
prove("disjoint edit spans account for every byte", [used_start >= 0, used_start < used_end,
    used_end <= edit_start, edit_start < edit_end, edit_end <= source_end],
    And(edit_start-used_end >= 0, used_start+(used_end-used_start)+(edit_start-used_end)+
        (edit_end-edit_start)+(source_end-edit_end)==source_end))
line, role = Ints("line role")
prove("body and heading spacing", [line >= 110, line <= 200, role >= 0, role <= 2],
      And(line + role * 10 <= 220, line + role * 10 >= line))
height, percent = Ints("height percent")
prove("wide row scaling", [
    height >= 0, height <= 16385 * 3200 * 16 // 10, percent >= 160, percent <= 200,
], And(height * percent < 2**64, height * percent / 160 + 560 < 2**32,
       height * percent / 160 >= height))

# No candidate before stop needs input beyond the buffered UTF-8 run.
# A BMP unit consumes <=3 bytes and an astral pair consumes 4 bytes.
n, start, term, left, right = Ints("n start term left right")
stop = n - 3 * (128 + 96 + 1)
prove("excerpt context", [
    n >= 65536, start >= 0, start < stop, term > 0, term <= 128,
    left >= 0, left <= 3 * 97, right >= 0, right <= 3 * 96,
], And(start + 3 * term + right <= n, stop - 3 * 97 <= stop - left))

# Non-overlap cursor tracks the first possible next start in retained bytes.
cursor, removed = Ints("cursor removed")
remaining = If(cursor >= stop, cursor, stop) - removed
prove("retained search cursor", [
    n >= 65536, removed >= 0, removed <= stop, cursor >= 0, cursor <= n,
], And(remaining >= 0, remaining <= n - removed, remaining + removed >= cursor,
       remaining + removed >= stop))

# Assuming validated UTF-16 and a lower-bound correction of at most one
# unit at either edge, the minimum legal request always advances at least
# one unit from the corrected offset when a complete limit is available.
offset, size, lead, trail = Ints("offset size lead trail")
corrected = offset - lead
next_offset = corrected + size - trail
prove("pagination progress", [
    offset >= 0, offset <= 2**31 - 1, size >= 2, size <= 64000,
    lead >= 0, lead <= 1, lead <= offset, trail >= 0, trail <= 1,
], And(next_offset > corrected, next_offset <= offset + size, next_offset < 2**32))

# If we moved a low surrogate back to its high surrogate, the first
# two units must form a complete scalar. The end cannot cut that pair.
prove("pagination advances beyond original request", [
    offset >= 0, size >= 2, size <= 64000, lead >= 0, lead <= 1,
    trail >= 0, trail <= 1, If(And(lead == 1, size == 2), trail == 0, True),
], next_offset > offset)

capacity, used, requested, written = Ints("capacity used requested written")
prove("section byte conservation including short writes", [
    capacity == 96 * 2**20, used >= 0, used <= capacity,
    requested >= 0, requested <= capacity - used, written >= 0, written <= requested,
], And(capacity - used - written >= 0, used + written <= capacity,
       capacity - used - written + used + written == capacity))

start, length, copied, chunk = Ints("start length copied chunk")
prove("safe integer file positions", [
    start >= 0, length >= 0, start + length <= 2**53 - 1, copied >= 0,
    copied < length, chunk >= 1, chunk <= length - copied, chunk <= 2**20,
], And(start + copied + chunk <= 2**53 - 1, length - copied - chunk >= 0,
       length - copied - chunk < length - copied))

waiting, accepted, count, limit = Ints("waiting accepted count limit")
prove("first valid request always fits an empty group", [
    waiting > 0, waiting <= 256, limit >= 1, count > 0, count <= limit,
    accepted == If(count <= limit, 1, 0),
], And(waiting - accepted >= 0, waiting - accepted < waiting))

# One branch of aspect fit. Rotating both rectangles exchanges the branches.
# numerator = target width * original height, denominator = original width.
# Euclidean quotient and remainder model the division without floating point.
numerator, denominator, side, q, r, half = Ints("numerator denominator side q r half")
fit_assumptions = [
    denominator >= 1, denominator <= 100000, numerator >= 1, side >= 1, side <= 284000,
    numerator <= side * denominator, 2 * half <= denominator, denominator < 2 * half + 2,
    q >= 0, r >= 0, r < denominator, numerator + half == q * denominator + r,
]
scaled = If(q == 0, 1, q)
prove("image fit within limiting rectangle", fit_assumptions,
      And(scaled >= 1, scaled <= side, numerator + half < 2**64))
prove("nearest image unit before minimum-size clamp", fit_assumptions,
      And(2 * (q * denominator - numerator) <= denominator,
          2 * (numerator - q * denominator) < denominator))
prove("half unit ties round up", fit_assumptions + [2 * numerator == (2 * side - 1) * denominator],
      q == side)

# Cell widths use the floor quotient except for the last cell.
cols, cw, leftover = Ints("cols cw leftover")
last = width - (cols - 1) * cw
prove("table width conservation", [
    width > 0, width <= 284000, cols >= 1, cols <= 64, cw >= 1300,
    width == cols * cw + leftover, leftover >= 0, leftover < cols,
], And(last >= cw, last < cw + cols, last + (cols - 1) * cw == width))

# Both input and normalized PNG streams consume a separate byte allowance.
spent, frame, remaining = Ints("spent frame remaining")
prove("image stream never exceeds aggregate budget", [
    spent >= 0, remaining == 384 * 2**20 - spent,
    frame >= 24, frame <= 25 * 2**20, frame <= remaining,
], And(remaining - frame >= 0, spent + frame <= 384 * 2**20, frame - 24 < 2**32))

# An outstanding window either starts later or crosses the current boundary.
# next is the minimum outstanding position. A reused UTF-16 end is a scalar
# boundary: correcting a low surrogate cannot reach into a skipped block.
position, end, next_unit, start, tail = Ints("position end next_unit start tail")
prove("skip cannot remove an outstanding scalar", [
    position >= 0, position < end, end <= next_unit, next_unit <= start,
    tail >= 0, tail <= 1, If(start == end, tail == 0, True),
], And(start - tail >= end, position < start - tail))

# If a previously opened window still extends past position, next == position.
definition("a crossing window forces the next block to be visited", [
    position >= 0, end > position, next_unit == position,
], next_unit < end)

# A scalar has at most four bytes; when none fits there are at most three
# bytes of slack. Each nonfinal block therefore makes bounded progress.
pending, scalar, stored, size = Ints("pending scalar stored size")
prove("UTF-8 block sealing makes progress", [
    pending >= 0, pending <= 65536, scalar >= 1, scalar <= 4,
    pending + scalar > 65536,
], And(pending >= 65533, scalar <= 65536, pending > 0))
prove("compressed index payload bound", [
    stored >= 0, stored <= 64 * 2**20, size >= 1,
    size <= 65536, size <= 64 * 2**20 - stored,
], And(stored + size > stored, stored + size <= 64 * 2**20))

# Cardinality after keeping requested hits and inserting distinct misses.
old, hits, missing = Ints("old hits missing")
remaining = If(old + missing > 180, hits, old)
prove("query cache remains bounded after eviction", [
    old >= 0, old <= 180, hits >= 0, hits <= old,
    missing >= 0, hits + missing <= 180,
], And(remaining + missing <= 180, remaining >= hits))

# UTF-16 supplementary-plane encoding for the consecutive pair consumed
# by the HWP 5 paragraph decoder. Controls cannot be low surrogates.
high, low = Ints("high low")
scalar = 65536 + (high - 0xd800) * 1024 + low - 0xdc00
prove("adjacent UTF-16 pair decodes to one reversible scalar", [
    high >= 0xd800, high <= 0xdbff, low >= 0xdc00, low <= 0xdfff,
], And(scalar >= 65536, scalar <= 0x10ffff,
       (scalar - 65536) / 1024 + 0xd800 == high,
       (scalar - 65536) % 1024 + 0xdc00 == low))

# The decoder consumes a 2-byte tag plus seven payload words for each
# extended control. The tab emitted by tag 9 uses a single output byte.
size, pos = Ints("record_size control_pos")
prove("extended HWP control advances by eight words", [
    size >= 16, size <= 8 * 2**20, pos >= 0, pos % 2 == 0,
    size - pos >= 16,
], And(pos + 16 <= size, (pos + 16) % 2 == 0, size - (pos + 16) < size - pos))

# An annotation already counted the bytes before 'mark'. Flushing must
# preserve exactly the suffix of that prefix, even after a multibyte split.
used, cut, units_before, units_after = Ints("used_bytes cut_bytes units_before units_after")
prove("annotation cursor survives a UTF-8 flush", [
    used >= 65536, cut >= 1, cut <= used, used - cut <= 4,
    units_before >= 0, units_after >= 1, units_after <= used - cut,
], And(used - cut >= units_after, used - cut < 65536,
       (units_before + units_after) - units_after == units_before))

budget, header, body, previous = Ints("column_budget header_height row_height preceding_height")
carry = If(budget - previous < header + body, 0, previous)
prove("first row and header fit after column reset", [
    header > 0, body > 0, header + body <= budget, previous >= 0, previous <= budget,
], And(carry + header + body <= budget, carry >= 0, carry <= previous))

limit, row, total = Ints("remaining_column row_to_append rows_used")
prove("admitted row cannot overflow the remaining column", [
    limit >= 0, limit <= 284000, total >= 1, row >= 1, row <= 284000,
    total <= limit, total + row <= limit,
], And(total + row < 2**32, limit - (total + row) < limit - total, limit - total - row >= 0))

at, skipped, scalar = Ints("query_from cursor_before scalar_width")
prove("search cursor rounds forward by at most one UTF-16 unit", [
    at > 0, skipped >= 0, skipped < at, scalar >= 1, scalar <= 2, skipped + scalar >= at,
], And(skipped + scalar <= at + 1, skipped + scalar > skipped))

taken, local, all_bytes, available = Ints("script_take local_script all_scripts available_bytes")
prove("equation script per-item and aggregate byte bounds", [
    local >= 0, local <= 2048, all_bytes >= local, all_bytes <= 16384,
    available >= 0, taken >= 0, taken <= available, taken <= 2048 - local, taken <= 16384 - all_bytes,
], And(local + taken <= 2048, all_bytes + taken <= 16384, local + taken <= all_bytes + taken))

dim, scale, span = Ints("equation_dim equation_scale usable_span")
prove("equation scaling stays inside both XML and integer limits", [
    dim >= 1, dim <= 284000, scale >= 700, scale <= 3200, span >= 1,
    dim * scale <= span * 1200,
], And(dim * scale < 2**32, (dim * scale) / 1200 <= span))

# Per-connection payload, excluding process overhead and temporary buffers.
for slots in range(1, 5):
    stored, incoming = Ints("stored incoming")
    quota = 64 * 1024 * 1024 // slots
    prove(f"{slots} session payload quotas fit the shared limit", [
        stored >= 0, stored <= quota, incoming >= 0, incoming <= quota - stored,
    ], And(stored + incoming <= quota,
           (slots - 1) * quota + stored + incoming <= 64 * 1024 * 1024))

# Inductive step of ole::decode. Each input element is one UTF-16 unit,
# a surrogate pair, a suppressed control or an eight-word extended control.
raw, hidden, consumed, emitted = Ints("raw hidden consumed emitted")
prove("HWP control anchor cannot underflow and advances by visible units", [
    raw >= 0, hidden >= 0, hidden <= raw,
    Or(And(consumed == 1, Or(emitted == 0, emitted == 1)),
       And(consumed == 2, emitted == 2),
       And(consumed == 8, Or(emitted == 0, emitted == 1))),
], And(raw + consumed >= hidden + consumed - emitted,
       raw + consumed - (hidden + consumed - emitted) == raw - hidden + emitted,
       hidden + consumed - emitted >= hidden))

queued, payload, size = Ints("queued_blocks queued_bytes transferred_bytes")
prove("one accepted index block keeps queued plaintext within 256 KiB", [
    queued >= 0, queued < 4, payload >= 0, payload <= queued * 65536,
    size > 0, size <= 65536,
], And(payload + size <= (queued + 1) * 65536, payload + size <= 262144))

sent, received = Ints("sent_blocks received_blocks")
put, take = Ints("accepted_block consumed_block")
prove("FIFO transfers preserve conservation, capacity and drain accounting", [
    sent >= 0, received >= 0, received <= sent, queued == sent - received,
    queued >= 0, queued <= 4, put >= 0, put <= 1, take >= 0, take <= 1,
    take <= queued, put <= 4 - queued,
], And(sent + put - (received + take) == queued + put - take,
       sent + put - (received + take) <= 4, sent + put >= received + take,
       Or(queued + put - take != 0, sent + put == received + take)))

# Writer protocol and bounded Markdown parser. Prove local transition
# properties, including the preconditions at the first and last slot.
from z3 import BitVec, BitVecVal, LShR, ULT

slot, other = BitVec("slot",64), BitVec("other",64)
bits, one = BitVec("seen",64), BitVecVal(1,64)
mark = bits | (one << slot)
prove("an image reference sets its slot and no other slot", [
    ULT(slot,64), ULT(other,64), slot != other
], And((LShR(mark,slot)&one)==one, (LShR(mark,other)&one)==(LShR(bits,other)&one)))
prove("repeated image placements are idempotent", [ULT(slot,64)],
      (mark | (one << slot)) == mark)
# Induction on the number of allowed positions. For a bit count equal
# to the number of slots, every prefix must also have full population.
slots, prefix, last = Ints("slots prefix last")
prove("complete binding population implies every slot was seen", [
    slots >= 1, slots <= 64, prefix >= 0, prefix < slots,
    last >= 0, last <= 1, prefix + last == slots,
], And(prefix == slots - 1,last == 1))

n, cols, row, i = Ints("block_count columns rows row_index")
prove("block insertion cannot wrap the object ID or receipt", [
    n >= 0, n < 200000,
], And(n+1 <= 200000, 2000000001+n < 2**31,100000000+2*(n+1)+1 < 2**31))
prove("table row admission is safe on 32-bit targets", [
    cols >= 1, cols <= 64, row >= 1, row * cols <= 100000,
], And((row+1)*cols <= 100064, (row+1)*cols < 2**32))
start, end, length = Ints("cell_start cell_end row_bytes")
prove("unescaped delimiter advances within the source", [
    start >= 0, end >= start, end < length, length <= 24*2**20,
], And(end+1>start, end+1<=length, length-(end+1)<length-start))
escaped, raw = Ints("escaped_pipes raw_bytes")
prove("escaped pipes cannot conceal a valid oversized raw cell", [
    raw > 32768, escaped >= 0, 2*escaped <= raw,
], raw-escaped > 16384)
seen, chunk = Ints("wire_seen wire_chunk")
take = If(seen >= 8, 0, If(chunk < 8-seen,chunk,8-seen))
prior = If(seen < 8,0,seen-8)
prove("receipt splitting preserves all ZIP bytes at arbitrary chunk seams", [
    seen>=0, chunk>0, seen+chunk<=96*2**20+8,
], And(take>=0,take<=chunk,If(seen<8,seen,8)+take<=8,
       prior+chunk-take==If(seen+chunk<8,0,seen+chunk-8),
       prior+chunk-take<=96*2**20))
x,y = BitVec("wasm_x",64),BitVec("wasm_y",64)
packed = (x << 32) | y
# A signed i64 result crosses into JS as a BigInt. asUintN(64) maps it
# back to the same bit pattern even when the top bit was set.
prove("host decodes both dimensions exactly from the Wasm result", [
    ULT(x,2**32),ULT(y,2**32)
], And(LShR(packed,32)==x,(packed & 0xffffffff)==y))
# Use the signed bridge as integer arithmetic instead of a costly general
# bitvector-to-integer conversion in the solver.
raw_size, signed_size = Ints("raw_size signed_size")
prove("signed Wasm i64 to unsigned BigInt transport", [
    raw_size>=0, raw_size<2**64, signed_size==If(raw_size>=2**63,raw_size-2**64,raw_size)
], signed_size % (2**64)==raw_size)
mm, px, py, target = Ints("mm px py target")
prove("public image dimensions fit the Wasm and JS numeric boundaries", [
    mm>=1, mm<=150, px>=1, px<=10000, py>=1, py<=10000,
    target==(mm*36000+63)/127
], And(target>=283,target<=42520, target*py<2**32,56000*px<2**32,
       target*2**32+56000<2**63))
glyphs, font, spacing = Ints("cell_glyphs font_size line_spacing")
base = glyphs*font*16/10
prove("every permitted cell fits native row arithmetic", [
    glyphs>=1,glyphs<=16384,font>=700,font<=3200,spacing>=160,spacing<=200,
], And(glyphs*font*16<2**32,base+560<2**32,base*spacing<2**64,
       (base*spacing)/160+560<2**32))

# Standalone media admission and byte accounting. Bounds are in bytes or pixels.
w,h,left,total = Ints("source_w source_h pixels_remaining pixels_already_decoded")
prove("rotation preserves pixel count and 32-bit dimensions cannot overflow", [
    w>=1,w<=10000,h>=1,h<=10000
], And(w*h==h*w,w*h*8<2**32))
prove("checked pixel debit preserves the document-wide cap", [
    w>=1,h>=1,w*h<=40000000,left>=w*h,total>=0,left+total==100000000
], And(left-w*h>=0,total+w*h<=100000000,(w*h)*4<=160000000))
asset,prev,cap,remaining=Ints("asset_bytes previously_stored budget_cap budget_left")
prove("normalized media cannot overspend the package budget", [
    prev>=0,prev<=64*2**20,cap==If(64*2**20-prev<25*2**20,64*2**20-prev,25*2**20),
    remaining>=0,remaining<=cap,asset==cap-remaining
], And(prev+asset<=64*2**20,asset<=25*2**20,asset>=0))
limit,n=Ints("json_limit actual_length")
probe=If(n<limit+1,n,limit+1)
prove("one-byte lookahead never accepts a truncated JSON prefix", [
    Or(limit==192*1024,limit==24*2**20),n>=0,
], And((probe<=limit)==(n<=limit),probe<=limit+1,Or(probe>limit,probe==n)))
digits,commands=Ints("formula_digits formula_commands")
# Each consumed source byte adds at most 1500 width units and 1550
# height units above the initial box. Groups consume their own delimiters.
prove("display formula reference metrics fit unsigned intermediates", [
    digits>=0,commands>=0,digits+commands<=2048,
], And((1500*(digits+commands)+600)*3<2**32,(1550*(digits+commands+1))*2<2**32))

# The production transition is single-threaded. These are inductive steps,
# complemented by a Rust test of all length-five protocol traces.
negotiated, ready, published, init, notify, call, valid, stored = Bools(
    "negotiated ready published init notify call valid stored")
one_event = And(Not(And(init,notify)), Not(And(init,call)), Not(And(call,notify)))
new_ready = Or(ready, And(negotiated,notify))
commit = And(call,ready,Not(published),valid,stored)
definition("stdio readiness requires an earlier handshake", [
    Implies(ready,negotiated), one_event
], Implies(new_ready,negotiated))
definition("stdio publication is monotone and single use", [
    one_event, Implies(ready,negotiated), Implies(published,ready)
], And(Implies(commit,And(negotiated,ready,Not(notify),Not(init))),
       Implies(published,Not(commit)),Implies(Or(published,commit),new_ready)))
blocks, quota, used = Ints("build_blocks budget_per_session compressed_used")
failed, consumed, built = Bools("failed consumed built")
definition("failed first parse cannot expose a partially filled cache", [
    consumed, Not(built), failed == And(consumed,Not(built)),
    blocks>=0,blocks<=32768,used>=0,used<=quota,
], Not(And(consumed,Not(failed),blocks>0)))

# Copying a prefix of a repeated seed doubles the represented length until
# the final partial copy. For byte equality the encoder checks every offset.
size,period,have,at=Ints("block_size period_length reconstructed index_in_copy")
take=If(have<=size-have,have,size-have)
prove("period reconstruction progresses, stays within its initialized prefix and terminates",[
    size<=65536,period>=1,have>=period,have<size,at>=0,at<take
], And(take>0,at<have,have+take<=size,size-(have+take)<size-have))
prove("a byte copied at the next period has an earlier source within the block",[
    period>=1,at>=period,at<size,size<=65536
], And(at-period>=0,at-period<at,at-period<size))
ram,disk,n=Ints("payload anonymous_bytes next_block")
fits=ram+n<=64*2**20
cold=And(ram>=8*2**20,disk+n<=512*2**20)
on_disk=Or(Not(fits),cold)
prove("adaptive placement respects both hard limits and charges each stored byte once",[
    ram>=0,ram<=64*2**20,disk>=0,disk<=512*2**20,n>0,n<=65536,
    Or(fits,disk+n<=512*2**20)
],And(ram+If(on_disk,0,n)<=64*2**20,disk+If(on_disk,n,0)<=512*2**20,
       If(on_disk,0,n)+If(on_disk,n,0)==n))
left,right,width,gutter=Ints("float_left float_right column_width float_width")
prove("larger-side wrapping cannot cross the picture or column edge",[
    left>=0,right>=0,gutter>0,width==left+right+gutter,Or(left>=72,right>=72)
], If(right>left,And(left+gutter+8+right-8==width,right-8>=64),
                  And(left-8>=64,left-8<left,left<=width-gutter)))

w,h,credit,used,encoded,remaining=Ints("local_width local_height pixel_credit pixel_use encoded_png remaining_bytes")
prove("local PNG charging never exceeds byte or pixel credit",[
    w>=1,h>=1,w<=10000,h<=10000,w*h<=40000000,credit>=w*h,used>=0,used+credit==100000000,
    encoded>=24,encoded<=25*2**20,remaining>=encoded,remaining<=384*2**20
],And(w*h<2**32,used+w*h<=100000000,credit-w*h>=0,remaining-encoded>=0,
      384*2**20-remaining+encoded<=384*2**20))

# An edge computed by integer division has a remainder strictly below
# the total weight. Adjacent weighted edges must leave room for padding.
den,rem,delta,span,rem2=Ints("den left_rem scaled_width edge_diff right_rem")
prove("adjacent weighted table edges retain a positive content width",[
    den>0,rem>=0,rem<den,delta>=18*den,rem2>=0,rem2<den,
    rem+delta==span*den+rem2
],And(span>=18,span-12>=6))
room,natural,needed,head=Ints("room natural required repeated_heading")
line=If(natural<=room-12,natural,room-12)
prove("oversized row can always advance one line with padding",[
    room>=24,natural>=1,needed==If(line+12>=24,line+12,24),
    head>=0,head+needed<=room
],And(line>=1,line<=natural,head+line+12<=room))
cursor,later,steps,nlines=Ints("cursor later steps nlines")
prove("continuation consumes an exact prefix without duplicate lines",[
    cursor>=0,cursor<nlines,steps>=1,steps<=nlines-cursor,later==cursor+steps
],And(later>cursor,later<=nlines,nlines-later<nlines-cursor,later-steps==cursor))
same_path,same_key,live,plain,reuse,style,pin=Bools("same_path same_key live plain reuse style pin")
can_pin=And(pin,live,plain,reuse,Not(style),same_path,same_key)
prove("explicit immutable reads reject other paths, revisions and mixed live styles",[
    pin,Or(Not(same_path),Not(same_key),Not(live),style)
],Not(can_pin))
