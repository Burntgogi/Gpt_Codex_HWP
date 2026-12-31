"""Offline historical regression ledger. Run after building the release binary."""
from collections import Counter
import json
import os
from pathlib import Path
import random
import re
import struct
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
import zipfile
import zlib

PACKAGE = Path(__file__).resolve().parents[1]
EXE = PACKAGE / "build/native/release" / ("codex-hwp-native.exe" if os.name == "nt" else "codex-hwp-native")
SEED = 0xA08E883


def check(condition, message):
    if not condition:
        raise AssertionError(message)


def invoke(root, tool, error=None, **arguments):
    data = json.dumps(dict(schemaVersion=1, tool="hwp_" + tool, arguments=arguments),
                      ensure_ascii=False).encode()
    p = subprocess.run([EXE, "oneshot", "--root", root], input=data, capture_output=True, timeout=30)
    reply = json.loads(p.stdout)
    details = reply["structuredContent"]
    check(p.returncode == int(error is not None) and reply["isError"] is (error is not None)
          and details.get("code") == error, f"{tool}: exit {p.returncode}, code {details.get('code')}")
    return details


def generate(root, text, **options):
    invoke(root, "generate_hwpx", markdown=text, output_path="source.hwpx", **options)
    return root / "source.hwpx"


def export(root, rng):
    for n in [1, 127, 16383, 16384, 64001, rng.randrange(200, 4000)]:
        folder = root / str(n)
        folder.mkdir()
        text = rng.choice("글漢A") * n + "📚마지막"
        generate(folder, text)
        args = dict(file_path="source.hwpx", markdown_output_path="문서.md")
        receipt = invoke(folder, "read", **args)
        out = folder / "문서.md"
        expected = text + "\n"
        check(out.read_bytes() == expected.encode() and receipt["markdown"] == expected
              and receipt["markdown_bytes"] == len(expected.encode())
              and receipt["markdown_characters"] == len(expected.encode("utf-16le")) // 2,
              f"export encoding or length at {n}")
        if os.name != "nt":
            check(out.stat().st_mode & 0o777 == 0o600, "expected private export mode")
        out.write_bytes(b"prior destination")
        invoke(folder, "read", "OUTPUT_EXISTS", **args)
        check(out.read_bytes() == b"prior destination", "overwrite")


def paths(root, rng):
    invoke(root, "generate_hwpx", markdown="ok", output_path="ok.hwpx")
    for bits in rng.sample(range(16), 16):
        a, b, c, d = ["/" if bits & (1 << i) else "\\" for i in range(4)]
        name = a + b + "invalid.invalid" + c + "share" + d + "out.hwpx"
        invoke(root, "generate_hwpx", "PATH_DENIED", markdown="ok", output_path=name)
        for host in ("server", "한글", "127.0.0.1", ".", "?"):
            part = "C:" if host in (".", "?") else "share"
            invoke(root, "read", "PATH_DENIED", file_path=a+b+host+c+part+d+"a.hwpx")
    check(invoke(root, "read", file_path=str(root/"ok.hwpx"), text_only=True)["text"] == "ok\n",
          "local absolute control")
    check([p.name for p in root.iterdir()] == ["ok.hwpx"], "unexpected output")


def literals(root, rng):
    words = ["한" + "_" * rng.randint(1, 12) + "A" + str(i) for i in range(80)]
    text = " ".join(rng.choice(["{}", "`{}`", "https://example.invalid/{}", "$${}$$"]).format(w)
                    for w in words)
    generate(root, text)
    body = invoke(root, "read", file_path="source.hwpx", text_only=True)["text"]
    check(re.findall(r"한_+A[0-9]+", body) == words, "identifier changed")


    tokens = ["a_b", "한_글", "23_45", "🧭", " ", "\x60", "<x:", ">", "](", "/", "https://", "<", ")", "_"]
    # Drive every ordered pair, with guards to avoid block-level syntax.
    lines = ["prefix " + a + b + " suffix" for a in tokens for b in tokens]
    lines += ["prefix " + "".join(rng.choices(tokens, k=rng.randrange(65))) + " suffix"
              for _ in range(1000)]
    lines += ["한" + r"\_" * n + "A" for n in range(1, 13)]
    lines += ["\x60\x60\x60", "한_A", "\x60\x60\x60", "math $$한_A$$ end"]
    expected = "\n".join(lines) + "\n"
    for i in range(2):
        folder = root / str(i)
        folder.mkdir()
        generate(folder, expected[:-1] if not i else body[:-1])
        body = invoke(folder, "read", file_path="source.hwpx", text_only=True)["text"]
        check(body == expected, "protected text or authored escapes changed on pass " + str(i))


def preview(root, rng):
    for n in [2046, 2047, 2048, 2049] + [k*16384+d for k in (1,2,3) for d in (-2,-1,0,1)]:
        text = "한_A" + rng.choice("글Aa") * (n - 3) + "📚끝"
        folder = root / str(n)
        folder.mkdir()
        with zipfile.ZipFile(generate(folder, text)) as z:
            check(z.read("Preview/PrvText.txt").decode() == (text + "\n")[:2048], f"preview at {n}")
        check(invoke(folder, "read", file_path="source.hwpx", text_only=True)["text"] == text + "\n",
              f"body at {n}")


def fonts(root, rng):
    for i in range(4):
        folder = root / str(i)
        folder.mkdir()
        names = {lang: lang + rng.choice("한字😀") + "&<" + str(i) for lang in ("HANGUL", "LATIN")}
        with zipfile.ZipFile(generate(folder, "글", layout=dict(font_name=names["HANGUL"],
                                                              latin_font_name=names["LATIN"]))) as z:
            header = ET.fromstring(z.read("Contents/header.xml"))
        slots = {s.get("lang"): {f.get("id"): f.get("face") for f in s.findall("{*}font")}
                 for s in header.iterfind(".//{*}fontface")}
        check(len(slots) == 7 and all(slots[k]["0"] == v for k, v in names.items()), "font faces")
        refs = header.findall(".//{*}fontRef")
        check(refs and all(ref.get(k.lower()) in values for ref in refs for k, values in slots.items()),
              "unresolved script reference")


    # Template regeneration is the native path for imported font references.
    key = "Contents/header.xml"
    with zipfile.ZipFile(root/"0"/"source.hwpx") as z:
        entries = {k: z.read(k) for k in z.namelist()}
    scripts = ["hangul", "latin", "hanja", "japanese", "other", "symbol", "user"]
    def references(xml):
        tree = ET.fromstring(xml)
        shapes = tree.findall(".//{*}charPr")
        result = {}
        for shape in shapes:
            ref, = shape.findall("{*}fontRef")
            for script in scripts:
                result[shape.attrib["id"], script] = ref.attrib[script]
        check(len(shapes)>1 and len(result)==7*len(shapes), "duplicate or missing character styles")
        return result
    baseline = references(entries[key])
    styles = list(dict.fromkeys(i for i, script in baseline))
    for mask in [1, 2, 4, 8, 16, 32, 64, 85, 42, 127]:
        expected = {(style, script, str(9000+i*7+j), baseline[style, script])
                    for i, style in enumerate(styles) for j, script in enumerate(scripts)
                    if mask & (1 << ((i+j) % 7))}
        cursor = iter(range(len(styles)))
        def corrupt(match):
            i = next(cursor)
            tag = match[0]
            for j, script in enumerate(scripts):
                if mask & (1 << ((i+j) % 7)):
                    tag = re.sub(fr'{script}="\d+"', f'{script}="{9000+i*7+j}"', tag)
            return tag
        bad = re.sub(r"<hh:fontRef\b[^>]*>", corrupt, entries[key].decode()).encode()
        corrupted = references(bad)
        with zipfile.ZipFile(root/"template.hwpx", "w") as z:
            for k, v in entries.items():
                z.writestr(k, bad if k == key else v)
        template = "template.hwpx"
        for pass_number in (1, 2):
            output = f"fixed-{mask}-{pass_number}.hwpx"
            invoke(root, "generate_hwpx", markdown="글", template_path=template, output_path=output)
            with zipfile.ZipFile(root/output) as z:
                xml = z.read(key)
                actual = references(xml)
                check(actual == baseline, f"regenerated font slots {mask}/{pass_number}")
                faces = {face.attrib["lang"].lower(): {f.attrib["id"] for f in face.findall("{*}font")}
                         for face in ET.fromstring(xml).iterfind(".//{*}fontface")}
                check(all(value in faces[script] for (_, script), value in actual.items()), "dangling font")
                changes = {(i, k, old, actual[i,k]) for (i,k), old in corrupted.items() if actual[i,k]!=old}
                check(changes == (expected if pass_number == 1 else set()), "wrong font changes")
                corrupted = actual
                if pass_number == 1:
                    first_header = xml
                else:
                    check(xml == first_header, "second pass changed header bytes")
            template = output


def assets(root, rng):
    from PIL import Image
    from io import BytesIO
    src = root / "한글.png"
    raw = BytesIO()
    rgb = rng.randbytes(3)
    Image.frombytes("RGB", (1, 1), rgb).save(raw, format="PNG")
    seed = raw.getvalue()
    cap = 25 * 2**20
    for size in [0, 65535, 65536, 65537, cap-1, cap, cap+1]:
        # Pad with a private ancillary chunk, keeping pixels and IEND valid.
        tag = b"paDd" + bytes(max(0, size - len(seed) - 12))
        src.write_bytes(seed[:-12] + struct.pack(">I", len(tag)-4) + tag +
                        struct.pack(">I", zlib.crc32(tag)) + seed[-12:] if size else b"")
        check(src.stat().st_size == size, "fixture length")
        target = f"{size}.hwpx"
        err = "DOCUMENT_LIMIT" if size > cap else "INVALID_IMAGE" if not size else None
        invoke(root, "generate_hwpx", err, markdown="{{image:chart}}", output_path=target,
               images=[dict(id="chart", image_path=src.name)])
        if err:
            check(not (root/target).exists(), "published invalid asset")
        else:
            with zipfile.ZipFile(root/target) as z:
                key, = [k for k in z.namelist() if k.startswith("BinData/") and k.endswith(".png")]
                with Image.open(BytesIO(z.read(key))) as img:
                    check(img.convert("RGB").tobytes() == rgb, "asset pixels")
                check(z.read("Preview/PrvText.txt").decode() == "[그림]\n", "marker preview")


def insertion(root, rng):
    def chunk(tag, value):
        return struct.pack(">I", len(value)) + tag + value + struct.pack(">I", zlib.crc32(tag + value))
    png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(b"\0" + rng.randbytes(3))) + chunk(b"IEND", b""))
    (root / "pixel.png").write_bytes(png)
    template = generate(root, "앵커")
    section = "Contents/section0.xml"
    with zipfile.ZipFile(template) as z:
        entries = {key: z.read(key) for key in z.namelist()}
    xml = entries[section].decode()
    prefix = len(xml.partition("앵커")[0].encode("utf-16le")) // 2
    for index, offset in enumerate([16382, 16383, 16384, 32767, 65535]):
        text = "한" * (offset - prefix) + "😀앵커끝"
        decl = ["", '<?xml version="1.0"?>', '<?xml version="1.0" encoding="UTF-8"?>'][index % 3]
        key = "Contents/header.xml"
        body = re.sub(r"^<\?xml.*?\?>\s*", "", entries[key].decode())
        if "🧭글" not in body:
            body = body.replace("<hh:head ", '<hh:head test-label="🧭글" ', 1)
        # Editing preserves imported headers verbatim, even a dangling font ID.
        body, count = re.subn(r'(<hh:fontRef\b[^>]*?hangul=")\d+"', r'\g<1>99999"', body, count=1)
        check(count == 1, "missing header mutation")
        entries[key] = (decl + body).encode()
        entries["Preview/PrvText.txt"] = ("가"*offset + "🧭끝 {{image:chart}}").encode()
        entries[section] = xml.replace("앵커", text).encode()
        source = root / "input.hwpx"
        with zipfile.ZipFile(source, "w") as z:
            for member, value in entries.items():
                z.writestr(member, value)
        before = source.read_bytes()
        output = f"edited{offset}.hwpx"
        result = invoke(root, "insert_image", file_path=source.name, image_path="pixel.png",
                        output_path=output, anchor_text="앵커")
        check(source.read_bytes() == before, "source changed")
        with zipfile.ZipFile(root / output) as z:
            check(z.read(result["image_entry"]).startswith(b"\x89PNG"), "missing PNG")
            tree = ET.fromstring(z.read(section))
            check(len(tree.findall(".//{*}pic")) == 1, "picture count")
            check("".join(n.text or "" for n in tree.iterfind(".//{*}t")) == text,
                  f"text around picture at {offset}")
            check(z.read(key) == entries[key] and "🧭글" in body, "header declaration or Unicode")
            check(z.read("Preview/PrvText.txt").decode() == text.encode()[:4096].decode(errors="ignore"),
                  "stale or split preview")
            manifest = ET.fromstring(z.read("Contents/content.hpf"))
            item, = [n for n in manifest.iterfind(".//{*}item") if n.get("href") == result["image_entry"]]
            check(tree.find(".//{*}pic//{*}img").get("binaryItemIDRef") == item.get("id"), "image link")
        # The generated marker path has a scalar cap, independent of the XML seam.
        folder = root / str(offset)
        folder.mkdir()
        marker = "가" * (offset % 1024) + "🧭끝"
        (folder/"pixel.png").write_bytes(png)
        with zipfile.ZipFile(generate(folder, marker + "\n{{image:chart}}\n" + text,
                                      images=[dict(id="chart", image_path="pixel.png")])) as z:
            check(z.read("Preview/PrvText.txt").decode() == (marker+"\n[그림]\n"+text+"\n")[:2048],
                  "marker replacement")
            check(text in z.read(section).decode(), "generated astral text")


def frame(method, params, ident=None):
    obj = dict(jsonrpc="2.0", method=method, params=params)
    if ident is not None:
        obj["id"] = ident
    return json.dumps(obj, ensure_ascii=False).encode() + b"\r\n"


def server(root, data, *args):
    p = subprocess.run([EXE, "mcp", *args], input=data, cwd=root, capture_output=True, timeout=30)
    check(p.returncode == 0, "stdio exit")
    return [json.loads(line) for line in p.stdout.splitlines()]


INIT = frame("initialize", dict(protocolVersion="2025-06-18", capabilities={},
                                clientInfo=dict(name="ledger", version="1")), 0)
READY = frame("notifications/initialized", {})


def identity(root, rng):
    version = re.search(r'^version = "([^"]+)"', (PACKAGE / "rust/Cargo.toml").read_text("utf8"), re.M)[1]
    reply, = server(root, INIT, "--root", root)
    manifests=[json.loads((PACKAGE.parents[1]/"plugins/gpt-codex-hwp"/k/"plugin.json").read_bytes())
               for k in [".codex-plugin",".claude-plugin"]]
    check(len({(m["name"],m["version"]) for m in manifests})==1,"plugin identity mismatch")
    check(manifests[0]["name"]=="gpt-codex-hwp","plugin name")
    lock=(PACKAGE/"rust/Cargo.lock").read_text("utf8")
    check(f'name = "codex-hwp-native"\nversion = "{version}"' in lock,"native lock")
    check(reply["result"]["serverInfo"] == dict(name="codex-hwp-native", version=version), "crate identity")


    import tomllib
    packages = tomllib.loads(lock)["package"]
    pins = {(p["name"], p["version"]): p for p in packages}
    check(len(pins) == len(packages), "duplicate pin")
    visited = set()
    todo = [("codex-hwp-native", version)]
    while todo:
        pin = todo.pop()
        if pin in visited:
            continue
        visited.add(pin)
        pkg = pins[pin]
        if pin[0] != "codex-hwp-native":
            check(pkg["source"] == "registry+https://github.com/rust-lang/crates.io-index"
                  and re.fullmatch("[0-9a-f]{64}", pkg["checksum"]), "non-registry or missing checksum")
        for dep in pkg.get("dependencies", []):
            name, *ver = dep.split()
            target, = [k for k in pins if k[0] == name and (not ver or k[1] == ver[0])]
            todo.append(target)
    check(visited == pins.keys(), "orphan lock entry")


def framing(root, rng):
    cap = 25 * 1024 * 1024
    ident = "".join(rng.choices("한😀글📚", k=12))
    ping = frame("ping", {}, ident)
    exact = ping[:-2] + b" " * (cap - len(ping)) + ping[-2:]
    rows = server(root, exact[:-3] + b"\r\n" + exact + b" " + exact + ping, "--root", root)
    check(len(rows) == 4 and rows[2]["error"]["message"] == "REQUEST_LIMIT"
          and all(rows[i]["id"] == ident and rows[i]["result"] == {} for i in [0, 1, 3]),
          "MCP byte boundary or recovery")


def ranges(root, rng):
    text = "".join(rng.choices("글a😀🧭", k=300))
    source = generate(root, text)
    units = (text + "\n").encode("utf-16le")
    spans = [dict(offset=rng.randrange(500), limit=rng.randint(2, 40)) for _ in range(50)]
    spans += spans[:10]
    rng.shuffle(spans)
    def request(i, items):
        return frame("tools/call", dict(name="hwp_read_native", arguments=dict(ranges=items)), i)
    data = INIT + READY + request(1, [dict(offset=0, limit=64001)]) + request(2, spans)
    init, failed, passed = server(root, data, "--input", source)
    check([row["id"] for row in [init, failed, passed]] == [0, 1, 2] and
          ("error" in failed or failed["result"]["isError"]), "oversize was accepted")
    results = json.loads(passed["result"]["content"][0]["text"])["ranges"]
    check(len(results) == len(spans), "range count")
    for i, (item, got) in enumerate(zip(spans, results)):
        start = item["offset"]
        if start * 2 < len(units) and 0xdc <= units[2 * start + 1] <= 0xdf:
            start -= 1
        expected = units[start*2:(start+item["limit"])*2].decode("utf-16le", errors="ignore")
        check(got["offset"] == start and got["text"] == expected, f"range {i}")


def groups(root, rng):
    # Mix cache hits, misses, UTF-16 windows, duplicate terms and outlines
    # from distinct documents in one MCP process. A per-path cache would
    # silently return another revision after replacement.
    import psutil
    docs={}
    for i in range(3):
        name=f"doc{i}.hwpx"
        text=f"기록{i}😀"+rng.choice("갑을병")*500
        invoke(root,"generate_hwpx",markdown=text,output_path=name)
        docs[name]=text
    with subprocess.Popen([EXE,"mcp","--root",root],stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE,cwd=root) as proc:
        try:
            proc.stdin.write(INIT+READY)
            proc.stdin.flush()
            check(json.loads(proc.stdout.readline())["id"]==0,"init")
            handle=psutil.Process(proc.pid)
            count=handle.num_handles if os.name=="nt" else handle.num_fds
            previous=None
            for i in range(180):
                name=rng.choice(list(docs))
                if i in [55,120]:
                    name=previous
                    text="새기록"+str(i)+"😀"
                    invoke(root,"generate_hwpx",markdown=text,output_path="next.hwpx")
                    (root/"next.hwpx").replace(root/name)
                    docs[name]=text
                    previous=None
                text=docs[name]
                terms=[text[:3],"없음",text[:3]]
                rng.shuffle(terms)
                args=dict(file_path=name,text_only=True,reuse=True,queries=terms,
                          ranges=[dict(offset=0,limit=18)],structure=True)
                proc.stdin.write(frame("tools/call",dict(name="hwp_read",arguments=args),i+1))
                proc.stdin.flush()
                reply=json.loads(proc.stdout.readline())
                check(reply["id"]==i+1 and not reply["result"]["isError"],"session error")
                result=reply["result"]["structuredContent"]
                check(result["reused"]==(previous==name),"cache key")
                check([a["match_count"] for a in result["results"]]==[text.count(t) for t in terms],"query permutation")
                check(result["ranges"][0]["text"]==(text+"\n").encode("utf-16le")[:36].decode("utf-16le"),"stale range")
                if i==15: warm=count()
                if i>15:check(count()<=warm+8,"handle growth")
                previous=name
            proc.stdin.close()
            check(proc.wait(timeout=20)==0,"session shutdown")
        finally:
            if proc.poll() is None:proc.kill()


def publication(root,rng):
    # Fail either destination and then retry with the very same names.
    # Published files must be closed, readable and removable immediately.
    for i in range(8):
        name=f"{i}.hwpx"
        svg=f"{i}.svg"
        keep=rng.randbytes(i+1)
        occupied = root / (name if i % 2 else svg)
        occupied.write_bytes(keep)
        before=set(root.iterdir())
        invoke(root,"generate_hwpx","OUTPUT_EXISTS",markdown="원본 보존",output_path=name,preview_svg_path=svg)
        check(set(root.iterdir())==before and occupied.read_bytes()==keep,"partial output")
        occupied.unlink()
        invoke(root,"generate_hwpx",markdown="원본 보존",output_path=name,preview_svg_path=svg)
        check(set(root.iterdir()) == {root/name,root/svg}, "unreported staged file")
        check(ET.parse(root/svg).getroot().tag.endswith("svg"), "invalid companion")
        with zipfile.ZipFile(root/name) as z:
            check(z.testzip() is None, "corrupt primary")
        (root/name).unlink()
        (root/svg).unlink()


def zip_sizes(root, rng):
    source = generate(root, "".join(rng.choices("ab글😀", k=30000)))
    invoke(root, "validate", file_path=source.name)
    name = b"Contents/section0.xml"
    with zipfile.ZipFile(source) as z:
        info = z.getinfo(name.decode())
        data = bytearray(source.read_bytes())
        central = data.index(name, z.start_dir) - 46
    check(data[central:central+4] == b"PK\x01\x02", "central directory")
    for size in [8191, 8192, 8193, 65535, 65536, 65537, info.file_size - 1, info.file_size + 1]:
        for pos in (info.header_offset + 22, central + 24):
            struct.pack_into("<I", data, pos, size)
        (root / "size.hwpx").write_bytes(data)
        invoke(root, "read", "INVALID_DOCUMENT", file_path="size.hwpx", text_only=True)


    # A syntactically valid manifest at the actual 4 MiB metadata cap.
    # Vary the compression path separately from declared-size mutations.
    with zipfile.ZipFile(source) as z:
        entries = {k: z.read(k) for k in z.namelist()}
    key = "Contents/content.hpf"
    cap = 4 * 2**20
    for method in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED):
        for delta in (-1, 0, 1):
            content = entries[key].ljust(cap+delta)
            with zipfile.ZipFile(root/"limit.hwpx", "w", compression=method, compresslevel=1) as z:
                for k, v in entries.items():
                    z.writestr(k, content if k == key else v)
            result = invoke(root, "read", "INVALID_DOCUMENT" if delta > 0 else None,
                            file_path="limit.hwpx", text_only=True)
            if delta <= 0:
                check(result["text"] == invoke(root, "read", file_path=source.name,
                                               text_only=True)["text"], "metadata boundary")


def tiers(root, rng):
    # Native inputs use a continuous byte limit. Do not claim the old
    # installer accepted arbitrary sizes. Exercise its former tiers too.
    path = root/"tier.hwpx"
    for mib in (9, 10, 11, 99, 100, 101, 300, 512):
        for delta in (-1, 0, 1):
            size = mib * 2**20 + delta
            with path.open("wb") as f:
                f.truncate(size)
            err = "DOCUMENT_LIMIT" if size > 512 * 2**20 else None
            result = invoke(root, "detect_format", err, file_path=path.name)
            if not err:
                check(result["format"] == "unknown" and result["details"]["file_size_bytes"] == size,
                      "size gate or mistaken format")
            check(list(root.iterdir()) == [path], "unexpected setup")


def snapshot(root, rng):
    text = "원본" + "".join(rng.choices("가😀글",k=40))
    source = generate(root,text)
    other=root/"other"
    other.mkdir()
    replacement=generate(other,"교체본")
    query=frame("tools/call",dict(name="hwp_read_native",arguments=dict(
        ranges=[dict(offset=0,limit=100)])),1)
    with subprocess.Popen([EXE,"mcp","--input",source],stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE,cwd=root) as proc:
        try:
            proc.stdin.write(INIT+READY+query)
            proc.stdin.flush()
            check(json.loads(proc.stdout.readline())["id"]==0,"initialize")
            first=json.loads(proc.stdout.readline())
            replacement.replace(source)
            out,_=proc.communicate(query*4,timeout=20)
            check(proc.returncode==0 and [json.loads(v) for v in out.splitlines()]==[first]*4,
                  "snapshot changed")
            check(text in json.loads(first["result"]["content"][0]["text"])["ranges"][0]["text"],"initial")
        finally:
            if proc.poll() is None: proc.kill()
    new=server(root,INIT+READY+query,"--input",source)[-1]
    check("교체본" in json.loads(new["result"]["content"][0]["text"])["ranges"][0]["text"],"reopen")


def backpressure(root, rng):
    # Nine responses exceed ordinary anonymous pipe capacity. The entire
    # request stream fits a 4 KiB pipe even before reading replies.
    text = "".join(rng.choices("한글😀A", k=45000))
    source = generate(root, text)
    spans = [dict(offset=i*31,limit=32000) for i in range(9)]
    rng.shuffle(spans)
    wire=INIT+READY+b"".join(frame("tools/call",dict(name="hwp_read_native",
                            arguments=dict(ranges=[span])),i+1) for i,span in enumerate(spans))
    check(len(wire)<4096,"test input capacity")
    with subprocess.Popen([EXE,"mcp","--input",source],stdin=subprocess.PIPE,stdout=subprocess.PIPE,
                          cwd=root) as proc:
        try:
            proc.stdin.write(wire)
            proc.stdin.flush()
            head=proc.stdout.read(19)
            import time
            time.sleep(0.08)
            check(proc.poll() is None,"premature close")
            proc.stdin.close()
            tail=proc.stdout.read()
            proc.wait(timeout=30)
        finally:
            if proc.poll() is None: proc.kill()
    replies=[json.loads(x) for x in (head+tail).splitlines()]
    check(proc.returncode==0 and [row["id"] for row in replies]==list(range(10)), "stdio order")
    units=text.encode("utf-16le")
    for item,row in zip(spans,replies[1:]):
        offset=item["offset"]
        if 0xdc<=units[offset*2+1]<=0xdf: offset-=1
        expect=units[offset*2:(offset+item["limit"])*2].decode("utf-16le",errors="ignore")
        result=json.loads(row["result"]["content"][0]["text"])["ranges"][0]
        check(result["offset"]==offset and result["text"]==expect,"backpressure truncated a range")


def diagnostics(root, rng):
    for size in [0, 1, 1018, 1019, 1020, 65535, 65536, 65537, 98304]:
        marker="PRIVATE_"+str(rng.getrandbits(64))
        payload = ("secret" * ((size+5)//6))[:size]
        data=frame("tools/call",dict(name=marker,arguments={"value":payload}),1)
        raw=subprocess.run([EXE,"mcp","--root",root],input=INIT+READY+data,
                           capture_output=True,timeout=20)
        check(raw.returncode==0 and not raw.stderr and len(raw.stdout)<4096 and
              marker.encode() not in raw.stdout+raw.stderr, "unbounded or echoed diagnostic")
        failure=json.loads(raw.stdout.splitlines()[-1])
        check(failure == dict(error=dict(code=-32602, message="Unknown tool"), id=1, jsonrpc="2.0"),
              "unexpected diagnostic")
        missing = frame("tools/call", dict(name="hwp_read", arguments=dict(file_path=marker+".hwpx")), 2)
        wire = INIT+READY+missing+data+frame("ping", {}, 3)
        start = len(INIT+READY+missing) + (data.index(payload.encode()) if payload else 0)
        for offset in sorted({0, size//2}):
            with subprocess.Popen([EXE, "mcp", "--root", root], cwd=root, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
                split = start + offset
                child.stdin.write(wire[:split])
                child.stdin.flush()
                out, err = child.communicate(wire[split:], timeout=20)
            check(child.returncode == 0 and not err and marker.encode() not in out and len(out)<4096,
                  "private or oversized failure")
            _, first, later, pong = map(json.loads, out.splitlines())
            check(first["id"] == 2 and first["result"]["structuredContent"] == {"code":"INPUT_NOT_FOUND"}
                  and later == failure and pong["id"] == 3 and pong["result"] == {}, "lost first error")
            if not size:
                reference = out
            check(out == reference, "diagnostics depend on private payload")


# Evidence is collected only from completed stages in this verification run.
# Standalone execution retains gaps instead of assuming external suites passed.
EXTERNAL = {
    "annotated tag traversal": ("policy","annotated tag chains are memoized"),
    "pinned blob exception": ("policy","document exception requires the allowlisted bytes"),
    "temporary parent aliases": ("policy","canonicalize an injected aliased temp parent"),
    "GitHub identities": ("policy","allows only exact owner alias and GitHub identities"),
    "UNC paths": ("rust","unc_paths_rejected_before_filesystem_access"),
    "writer handle accounting": ("rust","mid_write_failure_releases_staged_files_and_allows_retry"),
    "send backpressure": ("rust","fragmented_frames_stop_at_failed_output"),
    "runtime assets": ("rust","exact_byte_and_pixel_budgets_for_every_aspect_ratio"),
    "MCP framing": ("rust","fragmented_frames_stop_at_failed_output"),
    "release icons and skill": ("package","icon dimensions and skill equality"),
    "production size tiers": ("large","300 MiB read, search, style and session equivalence"),
}


# One row per archived property in source order, followed by the policy
# reference from the former ledger. Blank links were unlabelled in the suite.
# The preview link comes from git log -S PrvText.txt. The v0.2.7 tag has
# the same tree as squash 191ab16. Other links follow the original labels.
# References describe provenance, never a claim to cover an entire commit.
CASES = [
    ("advisory matrix", "b762fb8", "superseded", None, "npm audit collector retired"),
    ("annotated tag traversal", "9b137d5", "uncovered", None, "separate public-content policy suite"),
    ("pinned blob exception", "9b137d5", "uncovered", None, "separate public-content policy suite"),
    ("PID ancestry", "88ff30f", "superseded", None, "Node benchmark supervisor retired"),
    ("UNC paths", "a08e883", "partial", paths, "all separator combinations, hosts and local control; native policy also denies device paths"),
    ("protected Markdown", "a08e883", "covered", literals, "all 196 token pairs and 1000 seeded lines survive two native round trips verbatim"),
    ("writer handle accounting", "a08e883", "partial", publication, "primary and companion collisions, clean retry, immediate removal; no four-handle release counters"),
    ("group permutations", "", "covered", groups, "180 shuffled requests across three documents and two same-path replacements"),
    ("concurrent cancellation", "", "superseded", None, "no asynchronous JS batch dispatcher"),
    ("first TAP failure", "931f82b 80a968b", "superseded", None, "TAP supervisor retired"),
    ("oversized read recovery", "", "covered", ranges, "invalid range followed by valid batch"),
    ("font repairs", "191ab16", "partial", fonts, "10 masks, exact observed charPr/script/from/to deltas to native baseline, resolved faces and stable second header; no repair receipts"),
    ("release identity and locks", "356eb97 489c2a5 f1e5c61 7417d7f", "covered", identity,
     "MCP vs crate, complete Cargo lock graph and checksum syntax, cross-plugin identity; npm retired"),
    ("RSS evidence", "", "superseded", None, "Node sampler retired"),
    ("send backpressure", "", "partial", backpressure, "slow pipe reader with ordered large responses"),
    ("snapshot isolation", "", "covered", snapshot, "old session immutable and fresh reader sees replacement"),
    ("installer diagnostics", "553f657", "superseded", None, "npm installation retired"),
    ("runtime assets", "8e1ce2a", "covered", assets, "empty, 64 KiB and 25 MiB PNG boundaries with exact pixel recovery"),
    ("MCP framing", "", "partial", framing, "UTF-8 CRLF limit and recovery, OS controls packet splits"),
    ("preview text", "08590d5", "covered", preview, "exact scalar prefix and full body across 16/32/48 Ki UTF-16 seams; native preview capped at 2048"),
    ("PID reuse", "633421e 88ff30f", "superseded", None, "Node sampler retired"),
    ("ZIP output limit", "08590d5", "covered", zip_sizes, "stored and deflated manifest at cap +/-1, false lengths at chunk seams"),
    ("image insertion", "", "covered", insertion, "astral XML seams, picture manifest, exact regenerated preview and marker substitution"),
    ("Markdown export", "7fa35d7", "covered", export, "UTF-8 and no overwrite, POSIX permissions on Unix"),
    ("font header Unicode", "c735af8", "partial", insertion, "three declarations, Unicode and invalid hangul=99999 byte-preserved on edit; no legacy repair or declaration normalization"),
    ("process group receipts", "8aefe5f", "superseded", None, "Node benchmark supervisor retired"),
    ("termination listeners", "56b2feb f595620", "superseded", None, "Node listeners retired"),
    ("Kordoc entry points", "9b9da7c", "superseded", None, "Kordoc retired"),
    ("release icons and skill", "b4ff80c", "uncovered", None, "packaging not exercised"),
    ("Wasm geometry", "", "superseded", None, "Wasm backend retired"),
    ("npm dependency floors", "2139001 633421e 489c2a5 f1e5c61", "superseded", None, "npm runtime retired"),
    ("SDK floors", "2b53402 df6b207 5787dff", "superseded", None, "JS SDK retired"),
    ("bounded failure evidence", "608235a", "covered", diagnostics, "first error survives hostile later failures and ping, exact bounded native replies"),
    ("temporary parent aliases", "39fd3af", "uncovered", None, "separate public-content policy suite"),
    ("smoke redaction", "5fdd9e5 3c21f5f", "partial", diagnostics, "exact private byte lengths 0..98304 at zero/half splits, identical MCP failures and empty stderr; no installer stderr counter"),
    ("production size tiers", "55fb7fd c5ba93c", "partial", tiers, "9/10/11/99/100/101/300/512 MiB +/-1 byte continuous file gate; no installer 10/100/default allowlist or setup hook"),
    ("runner receipts", "4f2888f", "superseded", None, "Node isolated runner retired"),
    ("explicit reflow", "a08e883 08590d5", "superseded", None, "native SVG preview replaces old layout engine"),
    ("trusted interpreter", "a08e883 08590d5", "superseded", None, "no interpreter launched by native plugin"),
    ("GitHub identities", "ec55c59", "uncovered", None, "separate public-content policy suite"),
]


def history():
    def git(*args):
        return subprocess.check_output(["git", "--no-replace-objects", *args], cwd=PACKAGE,
                                       stderr=subprocess.PIPE, timeout=30).decode("utf8").strip()
    try:
        if git("rev-parse", "--is-shallow-repository") != "false":
            return dict(available=False, reason="shallow"), {}
        head = git("rev-parse", "HEAD")
        log = git("log", "-z", "--format=%H %s%n%b", head).rstrip("\0").split("\0")
    except (OSError, subprocess.SubprocessError, UnicodeError):
        return dict(available=False, reason="git history unavailable"), {}
    links = {}
    flagged = []
    for entry in log:
        title, _, body = entry.partition("\n")
        sha, subject = title.split(" ", 1)
        prefix = sha[:7]
        links[prefix] = None if prefix in links else sha
        if (re.search(r"\b(fix(es|ed|ing)?|bugs?|remediat\w*|regress\w*|security)\b", subject, re.I)
                or re.search(r"\b(fix(es|ed|ing)?|bugs?|remediat\w*|failure|crash)\b", body, re.I)):
            flagged.append(sha)
    return dict(available=True, head=head, commits=len(log), repairSignals=flagged), links


def main():
    hist, links = history()
    evidence = json.load(sys.stdin) if "--evidence" in sys.argv else {}
    tests = {}
    replay = {}
    if "--replay" in sys.argv:
        import runpy
        replay = runpy.run_path(str(PACKAGE/"benchmarks/history-replay.py"))["replay"]()
    for _, _, _, fn, _ in CASES:
        if fn is None or fn.__name__ in tests:
            continue
        try:
            with tempfile.TemporaryDirectory(dir=PACKAGE / "build") as folder:
                fn(Path(folder), random.Random(SEED))
            tests[fn.__name__] = dict(passed=True)
        except Exception as exc:
            tests[fn.__name__] = dict(passed=False, error=type(exc).__name__,
                                      detail=str(exc)[:200] if isinstance(exc, AssertionError) else "")
    rows = []
    for name, refs, status, fn, scope in CASES:
        test = fn.__name__ if fn else None
        passed = tests[test]["passed"] if test else None
        external_passed = False
        if name in EXTERNAL:
            kind, key = EXTERNAL[name]
            if any(key in t for t in evidence.get(kind, [])) and passed is not False:
                external_passed = True
                if kind == "policy" or name in ("release icons and skill", "MCP framing", "send backpressure", "UNC paths"):
                    status = "covered"
                scope = key if test is None else scope + " + " + key
                if test is None:
                    test = kind + "/" + key
                    tests[test] = dict(passed=True)
                    passed = True
        count = replay.get("counts", {}).get(name, 0)
        if count and passed:
            scope += f" | archived implementation: {count} generated cases"
            if name not in ("UNC paths", "writer handle accounting") or external_passed:
                status = "covered"
        # The old lockstep test grouped three npm updates with the MCP version fix.
        targets = ["356eb97"] if fn is identity else refs.split()
        rows.append(dict(case=name, references=refs.split(), test=test, passed=passed,
                         testedReferences=targets if passed else [],
                         status=status if passed is not False else "uncovered", scope=scope))
    if hist["available"]:
        refs = {ref for row in rows for ref in row["references"]}
        hist["resolved"] = {ref: links.get(ref) for ref in sorted(refs)}
        hist["unresolved"] = sorted(ref for ref in refs if not links.get(ref))
        linked = {links.get(ref) for row in rows for ref in row["testedReferences"]}
        hist["signalsWithoutPassingReference"] = [sha for sha in hist["repairSignals"] if sha not in linked]
    counts = Counter(row["status"] for row in rows)
    failed = sum(not t["passed"] for t in tests.values())
    report = dict(ok=failed == 0, seed=SEED, archivedReplay=replay, history=hist, tests=tests, cases=rows,
                  summary=dict(testsRun=len(tests), testsPassed=len(tests)-failed, testsFailed=failed,
                               cases=len(rows), **{k: counts[k] for k in
                                                  ("covered", "superseded", "partial", "uncovered")}))
    print(json.dumps(report, separators=(",", ":")))
    return int(not report["ok"])


if __name__ == "__main__":
    sys.exit(main())
