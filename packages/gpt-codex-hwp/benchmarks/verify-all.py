"""One local verification entry point, one persistent report and one Hancom document.

Requires Cargo, Clippy, Python with
psutil, Pillow, z3-solver, and (only for --hancom) pywin32 and Hancom HWP.
"""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import traceback
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REPO = ROOT.parents[1]
EXE = ROOT / "build/native/release" / ("codex-hwp-native.exe" if os.name == "nt" else "codex-hwp-native")
ENV = dict(os.environ, CARGO_TARGET_DIR=str(ROOT/"build/native"), PYTHONUTF8="1")


def command(*cmd, cwd=ROOT, env=ENV, timeout=1200, **kwargs):
    result = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, timeout=timeout, **kwargs)
    if result.returncode:
        lines = (result.stdout + result.stderr).decode("utf8", "replace")
        failed = re.findall(r"not ok .*?(?=\n# Subtest:|\Z)", lines, re.S)
        raise RuntimeError((str(cmd[0]), result.returncode, [s[:1800] for s in failed], lines[-4000:]))
    return result.stdout


def python(name, *args):
    return command(sys.executable, "-B", "benchmarks/"+name+".py", *args).decode("utf8")


def digest(path):
    return dict(name=path.name, bytes=path.stat().st_size,
                sha256=hashlib.sha256(path.read_bytes()).hexdigest())


def bundle():
    archive=json.loads(command(sys.executable,"-B","scripts/package-native.py"))
    log=command("cargo","test","--locked","--release","--manifest-path","rust/Cargo.toml","--","--include-ignored").decode()
    rust=re.search(r"test result: ok\. (\d+) passed; 0 failed; 0 ignored",log)
    assert rust and int(rust[1])>=54
    assert digest(Path(archive["path"]))["sha256"]==archive["sha256"]
    from PIL import Image
    with tempfile.TemporaryDirectory(dir=ROOT/"build") as tmp, zipfile.ZipFile(archive["path"]) as z:
        skill="skills/gpt-codex-hwp/"
        assert z.read(skill+"SKILL.md")== (REPO/"plugins/gpt-codex-hwp"/skill/"SKILL.md").read_bytes()
        for icon in ("assets/gpt-codex-hwp-icon-64.png","assets/gpt-codex-hwp-icon.png"):
            assert z.read(icon) == z.read(skill+icon)
            with z.open(icon) as stream, Image.open(stream) as img:
                assert img.format=="PNG" and img.width==img.height and img.width>=64
                if "-64." in icon: assert img.width==64
                img.verify()
        assert z.testzip() is None
        assert not any(p.endswith((".ts",".mjs",".js","package.json")) for p in z.namelist())
        for line in z.read("SHA256SUMS").decode().splitlines():
            sha,key=line.split("  ",1)
            assert hashlib.sha256(z.read(key)).hexdigest()==sha
        exe=Path(tmp)/EXE.name
        exe.write_bytes(z.read("bin/"+EXE.name))
        exe.chmod(0o700)
        assert digest(exe)==digest(EXE)
        src="원본.hwpx"
        calls=[
          ("hwp_create_svg_asset",dict(prompt_or_spec='<svg width="32" height="12"><rect width="32" height="12" fill="red"/></svg>',output_svg_path="그림.svg",output_png_path="그림.png")),
          ("hwp_generate_hwpx",dict(markdown="안내문\n변경 전",output_path=src)),
          ("hwp_detect_format",dict(file_path=src)),
          ("hwp_validate",dict(file_path=src,layout_check=True)),
          ("hwp_read",dict(file_path=src,markdown_output_path="원본.md")),
          ("hwp_read",dict(file_path=src,queries=["안내문"],reuse=True)),
          ("hwp_read",dict(file_path=src,queries=["안내문"],reuse=True)),
          ("hwp_render_preview",dict(file_path=src,output_svg_path="확인.svg")),
          ("hwp_insert_image",dict(file_path=src,image_path="그림.png",output_path="삽입.hwpx",anchor_text="안내문")),
          ("hwp_patch_document",dict(file_path=src,output_path="교정.hwpx",edited_markdown="안내문\n변경 후")),
          ("hwp_generate_hwpx",dict(markdown="# 제목\n## 소제목\n{{field:부서|소속 입력}}\n|성명|( )|\n|---|---|\n|기타|( )|",output_path="신청.hwpx")),
          ("hwp_fill_form",dict(file_path="신청.hwpx",output_path="작성.hwpx",fields={"부서":"연구팀","성명":"김가람"})),
          ("hwp_read",dict(file_path="작성.hwpx",text_only=True,include_styles=True)),
          ("hwp_read",dict(file_path="교정.hwpx")),
          ("hwp_read",dict(file_path="삽입.hwpx",extract_images=True)),
          ("hwp_read",dict(file_path="../금지.hwpx")),
          ("hwp_generate_hwpx",dict(markdown="덮어쓰기",output_path=src)),
          ("hwp_read",dict(file_path=src,rogue=True)),
          ("hwp_generate_hwpx",dict(markdown="{{table:x}}",tables={"x":{"rows":[[{"text":"bad","row_span":2}]]}},output_path="오류.hwpx"))]
        def frame(i,method,params):
            obj=dict(jsonrpc="2.0",method=method,params=params)
            if i is not None:obj["id"]=i
            return json.dumps(obj,ensure_ascii=False)+"\n"
        data=frame(1,"initialize",dict(protocolVersion="2025-06-18",capabilities={},clientInfo=dict(name="test",version="1")))+frame(None,"notifications/initialized",{})+frame(2,"tools/list",{})
        data+="".join(frame(i+10,"tools/call",dict(name=name,arguments=a)) for i,(name,a) in enumerate(calls))
        env={"PATH":"","SystemRoot":os.environ.get("SystemRoot","")}
        rows=[json.loads(s) for s in command(exe,"mcp","--root",tmp,cwd=tmp,env=env,input=data.encode()).splitlines()]
        tools=sorted(t["name"] for t in rows[1]["result"]["tools"])
        assert tools==sorted(set(name for name,_ in calls)) and len(tools)==9
        results=[]
        assert len(rows)==len(calls)+2
        for i,r in enumerate(rows[2:]):
            assert r["id"]==i+10 and r["result"]["isError"]==(i>=15),(i,r)
            result=r["result"]
            assert json.loads(result["content"][1]["text"])==result["structuredContent"]
            results.append(result["structuredContent"])
        assert results[2]["format"]=="hwpx" and results[3]["ok"] and "layout" in results[3]
        assert results[4]["markdown"]==(Path(tmp)/"원본.md").read_text(encoding="utf8")
        assert not results[5]["reused"] and results[6]["reused"]
        assert all(s in results[12]["text"] for s in ("연구팀","김가람")),results[12]
        assert len(results[12]["styles"]["roles"])==2
        assert "변경 후" in results[13]["markdown"] and len(results[14]["assets"])==1
        assert not (Path(tmp)/"오류.hwpx").exists()
        with zipfile.ZipFile(Path(tmp)/"신청.hwpx") as a, zipfile.ZipFile(Path(tmp)/"작성.hwpx") as b:
            assert a.read("Contents/header.xml")==b.read("Contents/header.xml")
            assert b"fieldBegin" in b.read("Contents/section0.xml")
        request=dict(schemaVersion=1,tool="hwp_validate",arguments=dict(file_path=src))
        (Path(tmp)/"in.json").write_text(json.dumps(request),encoding="utf8")
        command(exe,"oneshot","--root",tmp,"--request","in.json","--response","out.json",cwd=tmp,env=env)
        assert json.loads((Path(tmp)/"out.json").read_bytes())["structuredContent"]["ok"]
        hancom_script_checked=False
        if os.name=="nt":
            ps_bytes=z.read("bin/hancom-preview.ps1")
            assert ps_bytes==(ROOT/"scripts/hancom-preview.ps1").read_bytes()
            ps_path=Path(tmp)/"hancom-preview.ps1"
            ps_path.write_bytes(ps_bytes)
            # Parse-only AST validation (0 syntax errors) without touching Hancom COM.
            parse_cmd=(
                f"$e=$null; [void][System.Management.Automation.Language.Parser]::ParseFile("
                f"'{ps_path}',[ref]$null,[ref]$e); if($e.Count -gt 0){{throw ($e|Out-String)}}"
            )
            command("powershell.exe","-NoProfile","-Command",parse_cmd,cwd=tmp)
            # Negative-input guards must fail BEFORE New-Object HWPFrame.HwpObject is ever reached.
            bad_txt=Path(tmp)/"bad.txt"
            bad_txt.write_text("not hwpx",encoding="utf8")
            existing_svg=Path(tmp)/"existing.svg"
            existing_svg.write_text("keep",encoding="utf8")
            for bad_args in (
                ["-InputPath",str(bad_txt),"-OutputPath",str(Path(tmp)/"out1.svg")],
                ["-InputPath",str(Path(tmp)/src),"-OutputPath",str(Path(tmp)/"out2.png")],
                ["-InputPath",str(Path(tmp)/src),"-OutputPath",str(existing_svg)],
                ["-InputPath",str(Path(tmp)/src),"-OutputPath",r"\\invalid\share\out3.svg"],
            ):
                neg=subprocess.run(
                    ["powershell.exe","-NoProfile","-File",str(ps_path),*bad_args],
                    cwd=tmp,capture_output=True,timeout=30,
                )
                assert neg.returncode!=0, bad_args
            assert existing_svg.read_text(encoding="utf8")=="keep"
            assert not (Path(tmp)/"out1.svg").exists()
            hancom_script_checked=True
    return dict(rust=int(rust[1]),passedTests=re.findall(r"^test (\S+) \.\.\. ok",log,re.M),package=archive,standaloneTools=tools,isolatedCalls=len(calls),binary=digest(EXE),hancomScriptChecked=hancom_script_checked)


def regressions():
    # Replaces the old reflow-overlap fixture using the actual shipped API.
    import xml.etree.ElementTree as ET
    def invoke(folder,tool,**args):
        raw=json.dumps(dict(schemaVersion=1,tool=tool,arguments=args),ensure_ascii=False).encode()
        res=json.loads(command(EXE,"oneshot","--root",folder,input=raw,env=dict(ENV,PATH="")))
        assert not res["isError"],res
        return res["structuredContent"]
    source=ROOT/"tests/fixtures/rhwp"
    hwp=invoke(source,"hwp_read",file_path="re-01-hangul-only-hancom.hwp",include_styles=True)
    assert hwp["hwp5"]["char_shapes"] and hwp["hwp5"]["styles"] and hwp["markdown"]
    with tempfile.TemporaryDirectory(dir=ROOT/"build") as name:
        folder=Path(name)
        invoke(folder,"hwp_create_svg_asset",prompt_or_spec='<svg width="80" height="60"><rect width="80" height="60" fill="green"/></svg>',
               output_svg_path="test.svg",output_png_path="test.png")
        for repeat in (1,4,8,16):
            source=f"source{repeat}.hwpx"
            output=f"mixed{repeat}.hwpx"
            svg=f"mixed{repeat}.svg"
            text="셀 안의 여러 줄 본문과 아래 테두리가 겹치지 않아야 합니다. "*repeat
            md=f"# 표와 그림 겹침 재현\n표 앞의 한국어 본문입니다.\n| 구분 | 여러 줄 한국어 내용 |\n| --- | --- |\n| 첫 행 | {text} |\n| 다음 행 | 다음 행의 한국어 본문입니다. |\nAFTERTABLEMARKER\nIMAGEANCHOR\nAFTERIMAGEMARKER"
            invoke(folder,"hwp_generate_hwpx",markdown=md,output_path=source)
            invoke(folder,"hwp_insert_image",file_path=source,image_path="test.png",anchor_text="IMAGEANCHOR",output_path=output)
            res=invoke(folder,"hwp_render_preview",file_path=output,output_svg_path=svg)
            assert res["stats"]["tables"]==1 and res["stats"]["embedded_pictures"]==1,res
            nodes=list(ET.parse(folder/svg).getroot().iter())
            pic=next(n for n in nodes if n.tag.endswith("}image"))
            def pos(marker):
                return next(float(n.attrib["y"]) for n in nodes if n.tag.endswith("}text") and marker in "".join(n.itertext()))
            assert pos("AFTERTABLEMARKER")<pos("IMAGEANCHOR")<=float(pic.attrib["y"])
            assert pos("AFTERIMAGEMARKER")>=float(pic.attrib["y"])+float(pic.attrib["height"])
            with zipfile.ZipFile(folder/output) as sourcezip,zipfile.ZipFile(folder/"broken.hwpx","w") as broken:
                for key in sourcezip.namelist():
                    data=sourcezip.read(key)
                    if key=="Contents/section0.xml":
                        data=data.replace(b'binaryItemIDRef="',b'binaryItemIDRef="missing-')
                    broken.writestr(key,data)
            invalid=invoke(folder,"hwp_validate",file_path="broken.hwpx")
            assert not invalid["ok"] and invalid["issues"][0]["code"]=="BROKEN_IMAGE_REFERENCE", invalid
            valid=invoke(folder,"hwp_validate",file_path=output,layout_check=True)
            assert valid["ok"] and "output_svg_path" not in valid["layout"] and not (folder/"check.svg").exists()
        return dict(hwpStyles=len(hwp["hwp5"]["styles"]),reflowCases=4,brokenImageRefs=4)


def workflow_cases():
    import random
    rng=random.Random(44)
    with tempfile.TemporaryDirectory(dir=ROOT/"build") as name:
        folder=Path(name)
        def invoke(tool,fail=False,**args):
            data=json.dumps(dict(schemaVersion=1,tool="hwp_"+tool,arguments=args),ensure_ascii=False).encode()
            reply=subprocess.run([EXE,"oneshot","--root",folder],input=data,capture_output=True,
                                 env=dict(ENV,PATH=""),timeout=45)
            obj=json.loads(reply.stdout)
            assert obj["isError"]==fail and reply.returncode==int(fail),str(obj)[:400]
            return obj["structuredContent"]
        kinds=["official","minutes","report","plan","notice","exam","newspaper","form"]
        for i,kind in enumerate(kinds):
            dest=f"{i}.hwpx"
            opts=dict(preset=kind) if i<5 else dict(layout=dict(columns=2))
            rows=120 if kind=="report" else 4
            text="# 학교 운영 안내\n{{keep}} 다음 표를 확인하세요.\n|번호|한글 자료|\n|---|---|\n"
            text+="".join(f"|{j}|한글 자료 {j}|\n" for j in range(rows))
            text+="마지막😀문단\n{{field:성명|이름 입력}}" if kind=="form" else "마지막😀문단"
            invoke("generate_hwpx",markdown=text,output_path=dest,**opts)
            result=invoke("validate",file_path=dest,layout_check=True)
            assert result["ok"] and result["layout"]["stats"]["tables"]>=1
            if kind=="report": assert result["layout"]["page_count"]>=2
            raw=invoke("read",file_path=dest,text_only=True)["text"]
            outline=invoke("read",file_path=dest,text_only=True,structure=True)
            assert "text" not in outline and "ranges" not in outline and outline["structure"]["counts"]["tables"]>=1
            units=raw.encode("utf-16le")
            spans=[dict(offset=rng.randint(0,len(units)//2-2),limit=rng.randint(2,30)) for _ in range(35)]
            result=invoke("read",file_path=dest,text_only=True,ranges=spans,queries=["마지막"],structure=True)
            assert result["structure"]==outline["structure"] and result["results"][0]["match_count"]==1
            for r,q in zip(result["ranges"],spans,strict=True):
                start=q["offset"]
                if 0xdc<=units[start*2+1]<=0xdf:start-=1
                assert r["text"]==units[start*2:(start+q["limit"])*2].decode("utf-16le",errors="ignore")
            if kind=="form":
                invoke("fill_form",file_path=dest,output_path="filled.hwpx",fields={"성명":"박하늘"})
                assert "박하늘" in invoke("read",file_path="filled.hwpx",text_only=True)["text"]
        for n in range(40):
            bad=bytearray((folder/"0.hwpx").read_bytes())
            del bad[-rng.randint(1,len(bad)-1):]
            (folder/"bad.hwpx").write_bytes(bad)
            assert not invoke("validate",file_path="bad.hwpx")["ok"]
        return dict(synthetic=kinds,truncatedPackages=40,checkedRanges=len(kinds)*len(spans))


def large_write():
    import random
    from PIL import Image
    import psutil
    with tempfile.TemporaryDirectory(dir=ROOT/"build") as name:
        folder=Path(name)
        rng=random.Random(44)
        ids=[f"photo{i}" for i in range(16)]
        for key in ids:
            with Image.frombytes("RGBA",(2250,2200),rng.randbytes(2250*2200*4)) as img:
                img.save(folder/(key+".png"),compress_level=0)
        dest=folder/"large.hwpx"
        args=dict(images=[dict(id=k,image_path=k+".png",width_mm=80) for k in ids],
                  markdown="\n".join("{{image:"+k+"}}" for k in ids)+"\n완료",output_path=dest.name)
        def generate(opt):
            data=json.dumps(dict(schemaVersion=1,tool="hwp_generate_hwpx",
                                 arguments=dict(args,large_images=opt))).encode()
            started=time.monotonic()
            with subprocess.Popen([EXE,"oneshot","--root",folder],stdin=subprocess.PIPE,stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE,env=dict(ENV,PATH="")) as proc:
                mem=psutil.Process(proc.pid)
                proc.stdin.write(data)
                proc.stdin.close()
                peak=0
                while proc.poll() is None:
                    try: peak=max(peak,mem.memory_info().rss)
                    except psutil.NoSuchProcess: break
                    if time.monotonic()-started>300:
                        proc.kill()
                        raise TimeoutError("large write")
                    time.sleep(.015)
                reply=json.loads(proc.stdout.read())
                assert reply["isError"]!=opt and proc.returncode==int(not opt),str(reply)[:300]
                assert dest.exists()==opt
                if not opt:assert reply["structuredContent"]["code"]=="IMAGE_TOO_LARGE",reply
                return dict(seconds=time.monotonic()-started,sampledPeakRSS=peak)
        generate(False)
        measurements=generate(True)
        (folder/"out").mkdir()
        request=dict(schemaVersion=1,tool="hwp_read",arguments=dict(file_path=dest.name,output_dir="out",
                     extract_images=True,large_images=True))
        result=json.loads(command(EXE,"oneshot","--root",folder,input=json.dumps(request).encode()))
        assert len(result["structuredContent"]["assets"])==len(ids)
        with zipfile.ZipFile(dest) as z:
            assert z.testzip() is None and dest.stat().st_size>=300*2**20
            assert len([k for k in z.namelist() if k.startswith("BinData/")])==len(ids)
            for i,k in enumerate(ids,1):
                with Image.open(folder/"out"/f"image{i}.png") as img,Image.open(folder/(k+".png")) as src:
                    assert img.tobytes()==src.tobytes()
        with dest.open("rb") as f: assert "완료" in command(EXE,"read",stdin=f).decode()
        return dict(measurements,bytes=dest.stat().st_size,pixelExact=len(ids),defaultLimitRejected=True)


def lint():

    env = ENV.copy()
    if os.environ.get("HWP_LINT_HOME"):
        env.update(RUSTUP_HOME=os.environ["HWP_LINT_HOME"], RUSTUP_TOOLCHAIN="1.93.1",
                   CARGO_TARGET_DIR=str(ROOT/"build/native"))
    command("cargo","fmt","--manifest-path","rust/Cargo.toml","--","--check",env=env)
    command("cargo", "clippy", "--locked", "--offline", "--manifest-path", "rust/Cargo.toml",
            "--all-targets", "--", "-D", "warnings", env=env)
    return dict(format=True, warnings=0)


def policy():
    log=command("node","--test","--test-reporter=tap","tests/public-content-policy.test.mjs",
                "tests/github-policy.test.mjs",cwd=REPO).decode()
    names=re.findall(r"^ok \d+ - (.+)$",log,re.M)
    assert names and not re.search(r"^not ok",log,re.M)
    return dict(passed=[s for s in names if "# SKIP" not in s and "# TODO" not in s])


def history(results, replay=False):
    def stage(name):
        return results.get(name,{}).get("result",{})
    evidence=dict(rust=stage("buildTestsPackages").get("passedTests",[]),
                  policy=stage("policy").get("passed",[]))
    if stage("buildTestsPackages").get("package"):
        evidence["package"]=["icon dimensions and skill equality"]
    if all(stage(name).get("bytes",0)>=299*2**20 for name in
           ("style300MiB","search300MiB","sameRequests300MiB")):
        evidence["large"]=["300 MiB read, search, style and session equivalence"]
    return json.loads(command(sys.executable,"-B","benchmarks/history-ledger.py","--evidence",
                              *(["--replay"] if replay else []), input=json.dumps(evidence).encode()))


def cross(targets):
    env=ENV.copy()
    if os.environ.get("HWP_LINT_HOME"):
        env.update(RUSTUP_HOME=os.environ["HWP_LINT_HOME"],RUSTUP_TOOLCHAIN="1.93.1")
    for target in targets:
        command("cargo","check","--locked","--all-targets","--target",target,
                "--manifest-path","rust/Cargo.toml",env=env)
    return dict(checked=targets,executed=False)


def entropy(compare, recent=False, latest=False):
    if not compare and not recent and not latest:
        return json.loads(python("stdio-snapshot","--entropy"))
    expected="4b24762e311ca6020fa14c1cca311cdf02ffcbeeb14d8b472ad988fbab9a0f38"
    if recent: expected="519258a9ac1073272bc95e41fcf78a5a87b18114ad777e899c2d6f08b56de57d"
    if latest: expected="54795be0830951299a15408be25c140785749b1713e18303dd7ed916db4683be"
    archive=REPO/"benchmark-output"/("codex-hwp-x86_64-pc-windows-msvc-"+expected[:12]+".zip")
    assert os.name=="nt" and digest(archive)["sha256"]==expected
    with tempfile.TemporaryDirectory(dir=ROOT/"build") as tmp, zipfile.ZipFile(archive) as z:
        old=Path(tmp)/EXE.name
        old.write_bytes(z.read("bin/"+EXE.name))
        result=json.loads(python("stdio-snapshot","--entropy","--baseline",str(old)))
        return dict(result,baselineSha256=expected)


def models():
    lines = (python("native-invariants") + python("prove-invariants")).splitlines()
    return dict(proved=[s[7:] for s in lines if s.startswith("proved ")],
                definitions=[s for s in lines if s.startswith("definition ")],
                counterexamples=[s for s in lines if "counterexample" in s])


def mutations():
    rows = [json.loads(line) for line in python("markdown-mutations").splitlines()]
    assert rows[0]["result"] == "pass" and all(r["result"] == "detected" for r in rows[1:])
    return rows[1:]


def pixel_delta(svg, page, layout, reference):
    import io
    import resvg_py
    from PIL import Image,ImageChops,ImageFilter
    rendered=Image.open(io.BytesIO(resvg_py.svg_to_bytes(svg_string=svg))).convert("RGB")
    w,h=layout["page_width"],layout["page_height"]
    y=page*(h+20)
    assert y+h<=rendered.height and w<=rendered.width
    actual=rendered.crop((0,y,w,y+h))
    if actual.size!=reference.size:
        actual=actual.resize(reference.size,Image.Resampling.LANCZOS)
    delta=ImageChops.difference(actual,reference)
    channels=delta.split()
    worst=ImageChops.lighter(channels[0],ImageChops.lighter(channels[1],channels[2]))
    area=reference.width*reference.height
    def ink(image):
        return image.convert("L").point(lambda v:255 if v<200 else 0)
    a,b=ink(reference),ink(actual)
    a_box,b_box=a.getbbox(),b.getbbox()
    intersection=ImageChops.darker(a,b).histogram()[255]
    union=ImageChops.lighter(a,b).histogram()[255]
    def coverage_f1(ra, rb, ra_d, rb_d):
        ra_cnt, rb_cnt = ra.histogram()[255], rb.histogram()[255]
        if ra_cnt == 0 and rb_cnt == 0:
            return 1.0, 1.0, 1.0
        if ra_cnt == 0 or rb_cnt == 0:
            return 0.0, 0.0, 0.0
        rcov = ImageChops.darker(ra, rb_d).histogram()[255] / ra_cnt
        acov = ImageChops.darker(rb, ra_d).histogram()[255] / rb_cnt
        f1 = (2 * rcov * acov / (rcov + acov)) if (rcov + acov) > 0 else 0.0
        return rcov, acov, f1
    tolerance={}
    a_dil2=b_dil2=None
    for radius in (1,2,4):
        size=2*radius+1
        a_d,b_d=a.filter(ImageFilter.MaxFilter(size)),b.filter(ImageFilter.MaxFilter(size))
        if radius==2:
            a_dil2,b_dil2=a_d,b_d
        ref_cov,act_cov,f1=coverage_f1(a,b,a_d,b_d)
        tolerance[f"{radius}px"]=dict(refCovered=round(ref_cov,4),previewCovered=round(act_cov,4),f1=round(f1,4))
    miss_ref=ImageChops.subtract(a,b_dil2)
    miss_act=ImageChops.subtract(b,a_dil2)
    miss_box=ImageChops.lighter(miss_ref,miss_act).getbbox()
    first_div_y=miss_box[1] if miss_box else None
    cols=max(1,int(layout.get("columns",1)))
    col_w=reference.width/cols
    band_h=160
    regions=[]
    for col in range(cols):
        x0,x1=int(round(col*col_w)),int(round((col+1)*col_w))
        for y0 in range(0,reference.height,band_h):
            y1=min(reference.height,y0+band_h)
            box=(x0,y0,x1,y1)
            ra,rb=a.crop(box),b.crop(box)
            ru=ImageChops.lighter(ra,rb).histogram()[255]
            if not ru:
                continue
            ri=ImageChops.darker(ra,rb).histogram()[255]
            rc= (x1-x0)*(y1-y0) - worst.crop(box).histogram()[0]
            _,_,rf1=coverage_f1(ra,rb,a_dil2.crop(box),b_dil2.crop(box))
            regions.append(dict(col=col,y=[y0,y1],changedPixels=rc,inkIoU=round(ri/ru,4),f1_2px=round(rf1,4)))
    worst_region=max(regions,key=lambda r:r["changedPixels"]) if regions else None
    bounds_delta=[b_box[i]-a_box[i] for i in range(4)] if (a_box and b_box) else None
    iou=(intersection/union) if union else 1.0
    return dict(exact=not delta.getbbox(),changedPixels=area-worst.histogram()[0],
                inkIntersectionOverUnion=iou,previewInkBounds=b_box,
                referenceInkBounds=a_box,inkBoundsDelta=bounds_delta,resized=(w,h)!=reference.size,
                toleranceInk=tolerance,firstDivergenceY=first_div_y,worstRegion=worst_region,regions=regions)


def corpus(directory):
    from PIL import Image
    directory=directory.resolve(strict=True)
    rows=[]
    with tempfile.TemporaryDirectory(dir=ROOT/"build") as tmp:
        import shutil
        for i,path in enumerate(sorted(directory.iterdir())):
            if path.suffix.lower() not in (".hwp",".hwpx") or not path.is_file() or path.is_symlink():continue
            if path.stat().st_size>512*2**20:raise ValueError("oversized corpus document")
            name=f"case{i}"+path.suffix
            src=Path(tmp)/name
            shutil.copyfile(path,src)
            def invoke(tool,**extra):
                req=dict(schemaVersion=1,tool="hwp_"+tool,arguments=dict(file_path=name,**extra))
                reply=json.loads(command(EXE,"oneshot","--root",tmp,input=json.dumps(req).encode()))
                assert not reply["isError"], (i,tool)
                return reply["structuredContent"]
            info=invoke("read",text_only=True,structure=True)
            row=dict(index=i,format=path.suffix,units=info["units"],counts=info["structure"]["counts"])
            if path.suffix.lower()==".hwpx":
                assert invoke("validate")["ok"]
                svg=Path(tmp)/f"case{i}.svg"
                preview=invoke("render_preview",output_svg_path=svg.name)
                row["stats"]=preview["stats"]
                row["pages"]=preview["page_count"]
                reference=path.with_name(path.name+".png")
                if reference.is_file() and not reference.is_symlink():
                    with Image.open(reference) as im:
                        row["firstPageReference"]=pixel_delta(svg.read_text("utf8"),0,preview["layout"],im.convert("RGB"))
                svg.unlink()
            src.unlink()
            rows.append(row)
    assert rows
    return rows


def sample(folder, hancom):
    def invoke(name, arguments):
        envelope = dict(schemaVersion=1,tool=name,arguments=arguments)
        reply = json.loads(command(EXE, "oneshot","--root",folder,env=dict(ENV,PATH=""),
                                   input=json.dumps(envelope,ensure_ascii=False).encode()))
        assert not reply["isError"], reply
        return reply["structuredContent"]
    layout = dict(preset="exam", margins_mm=[18,16,20,18], gap_mm=9,
                  font_name="맑은 고딕", latin_font_name="Arial", font_pt=11.5,
                  letter_spacing=-3, char_width=96, line_spacing=155, indent_pt=9,
                  align="LEFT", before_pt=2, after_pt=4, cell_padding_pt=[4,3])
    table = "| 월 | 대출 권수 | 전월 대비 |\n|---|---|---|\n| 1월 | 1,200 | — |\n| 2월 | 1,350 | 150 |\n| 3월 | 1,560 | 210 |"
    content = "\n".join([
        "# 도서관을 읽는 수학", "자료 해석   /   1학기 탐구 활동", "학급 __________   이름 ______________",
        "## 01   기록 살펴보기", "새봄도서관의 올해 첫 세 달 대출 기록이다. 막대 길이와 표의 수를 비교해 보자.",
        "{{image:loans:95mm}}", table, "세 달 동안 빌린 책은 모두 몇 권일까? 풀이 과정을 함께 쓰자.",
        "답  ____________________________ 권", "{{column}}",
        "## 02   증가율 구하기", "1월 대출량을 a, 3월 대출량을 b라고 할 때 증가율은 다음과 같다.",
        r"$$\frac{b-a}{a}\times 100$$", "위 식에 알맞은 값을 대입하고 단위를 적어 보자.",
        "풀이  ______________________________", "____________________________________",
        "답  ______________________________ %", "## 03   기사 제목 고르기",
        "① 1월보다 3월에 책을 30% 더 빌렸다.", "② 3월 대출량은 1월의 두 배였다.",
        "두 제목 중 자료에 맞는 쪽을 고르고 근거를 한 문장으로 설명해 보자.",
        "{{page}}", "# 새봄도서관 소식", "학교 신문   /   독서와 생활", "## 봄이 오며 늘어난 대출",
        "새봄도서관에서 3월에 빌린 책은 1,560권이었다. 1월보다 360권 많은 수치다. 세 달을 합하면 4,110권에 이른다.",
        "{{image:loans:95mm}}", "한 달 전과 비교해 보면 2월에는 150권, 3월에는 210권이 늘었다.",
        "{{column}}", "## 숫자 뒤에 남은 질문", "책을 빌리는 사람이 늘었을까? 한 사람이 빌리는 책의 수가 늘었을까? 월별 대출 권수만으로는 두 경우를 구별하기 어렵다.",
        "다음 호에서는 월별 이용자 수와 개관 일수도 함께 살펴본다.",
        "## 풀이와 해설", "01   1,200 + 1,350 + 1,560 = 4,110권",
        "02   360을 1,200으로 나누면 0.3이므로 증가율은 30%다.",
        "03   정답은 ①이다. 두 배가 되려면 3월 대출량이 2,400권이어야 한다."])
    content=content.replace("{{page}}","{{section}}").replace("## 01   기록 살펴보기","## 01   기록 살펴보기\n{{keep}} 자료와 표를 함께 읽으세요.").replace("## 풀이와 해설","## 풀이와 해설\n{{list:1}} 대출량 계산")
    content=content.replace("다음 호에서는 월별 이용자 수와 개관 일수도 함께 살펴본다.","다음 호에서는 월별 이용자 수와 개관 일수도 함께 살펴본다.{{footnote:수치는 학습용 예시입니다.}}\n{{table:extra}}").replace("학급 __________   이름 ______________","{{field:학급|학급과 이름을 적으세요}}")
    path = folder/"통합검증.hwpx"
    with tempfile.TemporaryDirectory(dir=folder) as tmp:
        template = Path(tmp)/"template.hwpx"
        chart=Path(tmp)/"loans.png"
        invoke("hwp_create_svg_asset",dict(prompt_or_spec=(ROOT/"examples/loans.svg").read_text(encoding="utf8"),
              output_svg_path=str(Path(tmp)/"loans.svg"),output_png_path=str(chart)))
        invoke("hwp_generate_hwpx",dict(markdown="# 제목\n## 단원\n양식에서 본문 서식과 쪽 모양을 읽습니다.\n"+table,
               layout=layout,output_path=str(template)))
        invoke("hwp_generate_hwpx",dict(markdown=content,layout=dict(inherit_page=True),
               template_path=str(template),output_path=str(path),
               sections=[dict(header="수학 탐구",hide_first=True),dict(header="독서 신문",page_number=True,start_page=1)],
               tables={"extra":dict(header_rows=2,widths=[2,1,1],caption="이용 현황",
                       rows=[[dict(text="분류",row_span=2),dict(text="누적",col_span=2)],["월","권"],["대출","3","4,110"]])},
               images=[dict(id="loans",width_mm=95,align="CENTER",caption="월별 대출",image_path=str(chart))]))
        preview=invoke("hwp_render_preview",dict(file_path=str(path),output_svg_path=str(Path(tmp)/"지면.svg")))
        if hancom: svg_text=(Path(tmp)/"지면.svg").read_text("utf8")
        assert preview["stats"]["embedded_pictures"]==2,preview
        verify=invoke("hwp_validate",dict(file_path=str(path)))
        assert verify["ok"]
        assert preview["stats"]["merged_cells"]>=2,preview
        assert preview["stats"]["measured_glyphs"]+preview["stats"]["unmeasured_glyphs"]>0,preview
    data=path.read_bytes()
    with path.open("rb") as stream:
        profile = json.loads(command(EXE, "style-json", stdin=stream))
    for field in ("font_name","latin_font_name","line_spacing","font_pt","letter_spacing","char_width",
                  "before_pt","after_pt","indent_pt","align","cell_padding_pt"):
        assert profile["layout"].get(field) == layout[field], (field, profile)
    assert profile["page"]["columns"] == 2
    with zipfile.ZipFile(path) as z:
        assert z.testzip() is None
        assert [key for key in z.namelist() if key.startswith("BinData/")]==["BinData/image1.png"]
        body = z.read("Contents/section0.xml")+z.read("Contents/section1.xml")
        for tag in [b"hp:caption ",b"hp:fieldBegin ",b"hp:footNote ",b"hp:header ",b"hp:pageNum ",b'rowSpan="2"',b'colSpan="2"']:
            assert tag in body,tag
        assert b'keepWithNext="1"' in z.read("Contents/header.xml")
        assert body.count(b"<hp:pic ") == 2 and body.count(b"<hp:equation ") == 1
        assert body.count(b"<hp:tc ") == 19
    info = dict(document=digest(path), profile=profile, preview=preview["stats"],hancom="skipped")
    info["previewPages"]=preview["page_count"]
    previous=REPO/"benchmark-output/native-review-lhpflmm4/verification.json"
    if not hancom and previous.is_file():
        baseline=json.loads(previous.read_bytes())["document"]["result"]
        if baseline["document"]["sha256"]==digest(path)["sha256"]:
            actual=baseline["hancom"]
            assert actual["pages"]==preview["page_count"]
            size=[preview["layout"]["page_width"],preview["layout"]["page_height"]]
            assert all(p["size"]==size for p in actual["rendered"])
            info["previousHancomComparison"]=dict(sameBytes=True,pageSize=size,pages=actual["pages"],newRender=False)
    if hancom:
        from PIL import Image,ImageChops
        from win32com.client import DispatchEx
        hwp = DispatchEx("HWPFrame.HwpObject")
        try:
            print("Hancom",path,flush=True)
            assert hwp.Open(str(path), "HWPX", "")
            assert hwp.PageCount == 2, hwp.PageCount
            binary = base64.b64decode(hwp.GetTextFile("HWP", ""))
            with tempfile.TemporaryFile(dir=ROOT/"build") as stream:
                stream.write(binary)
                stream.seek(0)
                plain = command(EXE, "read", stdin=stream).decode()
            for marker in ("도서관을 읽는 수학","전월 대비","새봄도서관 소식","4,110","2,400"):
                assert marker in plain, marker
            import ctypes
            dpi = None
            try:
                dpi = int(ctypes.windll.user32.GetDpiForSystem())
            except Exception:
                pass
            info["hancom"] = dict(
                version=hwp.Version,
                pages=hwp.PageCount,
                hwp5ReadBack=True,
                host=dict(
                    name="Python",
                    pythonVersion=sys.version.split()[0],
                    is64Bit=sys.maxsize > 2**32,
                    systemDpi=dpi,
                ),
            )
            with tempfile.TemporaryDirectory(dir=folder) as tmp:
                pages=[]
                for i,marker in enumerate(("도서관을 읽는 수학","새봄도서관 소식")):
                    text=hwp.GetPageText(i,0)
                    assert "".join(marker.split()) in "".join(text.split()), (i,marker)
                    # Keep only measurements. The HWPX embeds its chart as PNG.
                    raster=Path(tmp)/f"page{i}.bmp"
                    hwp.CreatePageImage(str(raster),i,96,24,"bmp")
                    with Image.open(raster) as im:
                        rgb=im.convert("RGB")
                        assert rgb.width>600 and rgb.height>600, rgb.size
                        ink=rgb.convert("L").point(lambda p:255 if p<200 else 0)
                        bbox=ink.getbbox()
                        assert bbox and ink.histogram()[255]>3000
                        r,g,b=rgb.split()
                        color=ImageChops.difference(r,b).point(lambda v:255 if v>35 else 0)
                        pixels=color.histogram()[255]
                        assert pixels>100, (i,pixels)
                        pages.append(dict(page=i+1,size=im.size,inkBounds=bbox,colorPixels=pixels,
                                          comparison=pixel_delta(svg_text,i,preview["layout"],rgb),
                                          titlePresent=True,sha256=hashlib.sha256(rgb.tobytes()).hexdigest()))
                assert pages[0]["sha256"]!=pages[1]["sha256"]
                info["hancom"]["rendered"]=pages
                info["hancom"]["previewPages"]=preview["page_count"]
                legacy=Path(tmp)/"converted.hwp"
                legacy.write_bytes(binary)
                reply=invoke("hwp_read",dict(file_path=str(legacy),extract_images=True,output_dir=tmp,include_styles=True))
                meta=reply["hwp5"]
                assert meta["styles"] and meta["char_shapes"] and meta["picture_count"]>=2,meta.keys()
                assert reply["assets"] and all((Path(tmp)/a).stat().st_size for a in reply["assets"]),meta["pictures"]
                info["hancom"].update(styles=len(meta["styles"]),pictures=meta["picture_count"],assets=reply["assets"])
        finally:
            hwp.Clear(1)
            hwp.Quit()
    return info


def compare_saved_print(folder, source, baseline):
    """Compare independent SVGs to the same archived, unscaled Hancom RGB pages."""
    import io
    import shutil
    import xml.etree.ElementTree as ET
    from PIL import Image
    previous=json.loads((source/"verification.json").read_text("utf8"))["document"]["result"]
    original=source/"통합검증.hwpx"
    assert digest(original)==previous["document"]
    shutil.copyfile(original,folder/original.name)
    output=folder/"독립미리보기.svg"
    request=dict(schemaVersion=1,tool="hwp_render_preview",
                 arguments=dict(file_path=original.name,output_svg_path=output.name))
    response=json.loads(command(EXE,"oneshot","--root",folder,input=json.dumps(request).encode()))
    assert not response["isError"]
    meta=response["structuredContent"]
    layout=meta["layout"]
    saved=previous["windowsPowerShell"]
    reference=ET.parse(source/"한글인쇄.svg").getroot()
    assert len(reference)==len(saved["pages"])==meta["page_count"]==2
    old,new=baseline.read_text("utf8"),output.read_text("utf8")
    for svg in (old,new):
        root=ET.fromstring(svg)
        assert all(root.get(k)==reference.get(k) for k in ("width","height"))
    assert meta["stats"]["embedded_pictures"]==2 and meta["stats"]["tables"]==2
    assert meta["stats"]["typeset_equations"]==1 and not meta["stats"]["overflow"]
    plain="".join(ET.fromstring(new).itertext())
    assert "수학 탐구" not in plain and "독서 신문" in plain and "그림 2" in plain and "표 2" in plain
    pages=[]
    for i,(node,record) in enumerate(zip(reference,saved["pages"])):
        assert int(node.attrib["y"])==i*(layout["page_height"]+20)
        data=base64.b64decode(node.attrib["href"].split(",",1)[1],validate=True)
        with Image.open(io.BytesIO(data)) as im:
            rgb=im.convert("RGB")
        assert list(rgb.size)==record["size"]
        assert hashlib.sha256(rgb.tobytes()).hexdigest()==record["sha256"]
        before,after=[pixel_delta(svg,i,layout,rgb) for svg in (old,new)]
        assert not before["resized"] and not after["resized"]
        pages.append(dict(page=i+1,referenceRGB=record["sha256"],before=before,after=after))
    before_total=sum(p["before"]["changedPixels"] for p in pages)
    after_total=sum(p["after"]["changedPixels"] for p in pages)
    assert after_total<=before_total, (after_total, before_total)
    for row in pages:
        assert row["after"]["toleranceInk"]["2px"]["f1"]>=row["before"]["toleranceInk"]["2px"]["f1"], row
    return dict(document=digest(original),baseline=digest(baseline),independent=digest(output),
                reference="Hancom via Windows PowerShell, 96 dpi",pages=pages,
                exact=all(row["after"]["exact"] for row in pages),stats=meta["stats"])


def main():
    if not __debug__:
        raise RuntimeError("Assertions must be enabled")
    parser=argparse.ArgumentParser()
    parser.add_argument("--hancom",action="store_true")
    parser.add_argument("--policy",action="store_true")
    parser.add_argument("--compare-44",action="store_true")
    parser.add_argument("--corpus",type=Path)
    parser.add_argument("--compare-39",action="store_true")
    parser.add_argument("--large-write",action="store_true")
    parser.add_argument("--compare-38",action="store_true")
    parser.add_argument("--cross-check",action="append",default=[])
    parser.add_argument("--focus-print-history",nargs=2,type=Path,metavar=("HANCOM_REPORT_DIR","BASELINE_SVG"))
    args=parser.parse_args()
    (ROOT/"build").mkdir(exist_ok=True)
    base=REPO/"benchmark-output"
    base.mkdir(exist_ok=True)
    folder=Path(tempfile.mkdtemp(prefix="native-review-",dir=base))
    report=folder/"verification.json"
    print(report,flush=True)
    results={}
    stages=[("buildTestsPackages",bundle),("lint",lint),("models",models),("regressions",regressions),
            *([("cross",lambda:cross(args.cross_check))] if args.cross_check else []),
            *([("policy",policy)] if args.policy else []),
            ("workflowCases",workflow_cases),
            *([("corpus",lambda:corpus(args.corpus))] if args.corpus else []),
            *([("write300MiB",large_write)] if args.large_write else []),
            ("style300MiB",lambda:json.loads(python("stdio-snapshot","--style"))),
            ("search300MiB",lambda:entropy(args.compare_38,args.compare_39,args.compare_44)),
            ("sameRequests300MiB",lambda:json.loads(python("stdio-snapshot"))),
            ("history",lambda:history(results)),("mutations",mutations),
            ("document",lambda:sample(folder,args.hancom))]
    if args.focus_print_history:
        def six():
            report=history(results,replay=True)
            counts=report["archivedReplay"]["counts"]
            assert len(counts)==6 and sum(counts.values())>=238
            assert len([row for row in report["cases"] if row["case"] in counts and row["passed"]
                        and row["status"]=="covered"])==6
            return report
        stages=[("buildTestsPackages",bundle),("lint",lint),("models",models),("regressions",regressions),
                ("policy",policy),("workflowCases",workflow_cases),("history",six),
                ("independentPreview",lambda:compare_saved_print(folder,*args.focus_print_history))]
    for name,stage in stages:
        print("Running",name,flush=True)
        start=time.monotonic()
        try:
            result=stage()
            row=dict(success=True,result=result)
        except Exception:
            row=dict(success=False,error=traceback.format_exc()[-8000:])
            print(row["error"],flush=True)
        row["seconds"]=round(time.monotonic()-start,3)
        results[name]=row
        report.write_text(json.dumps(results,ensure_ascii=False,indent=2),encoding="utf8")
        print(name,row["success"],row["seconds"],flush=True)
        if name=="buildTestsPackages" and not row["success"]:
            break
    return int(len(results)!=len(stages) or not all(r["success"] for r in results.values()))


if __name__=="__main__":
    sys.exit(main())
