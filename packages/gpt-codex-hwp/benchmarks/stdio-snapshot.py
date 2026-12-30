"""Compare identical UTF-16 queries on fresh vs persistent Rust stdio servers.
Run from the package directory with Python 3, psutil and Pillow.
"""
import base64
import random
import zipfile
import json
import os
from pathlib import Path
import runpy
import statistics
import subprocess
import sys
import tempfile
from time import perf_counter

import psutil

ROOT = Path(__file__).resolve().parents[1]
build = runpy.run_path(str(ROOT/"benchmarks/large-documents.py"))["build"]
exe = Path(sys.argv[1]).resolve() if len(sys.argv)>1 and not sys.argv[1].startswith("--") else ROOT/"build/native/release"/("codex-hwp-native.exe" if os.name=="nt" else "codex-hwp-native")


def frame(method, params, request_id=None):
    msg=dict(jsonrpc="2.0", method=method,params=params)
    if request_id is not None:
        msg["id"]=request_id
    return (json.dumps(msg, ensure_ascii=False)+"\n").encode()


def run(path, queries, binary=exe):
    started=perf_counter()
    with subprocess.Popen([str(binary),"mcp","--input",str(path)],env=dict(os.environ,PATH=""),
                          cwd=path.parent,stdin=subprocess.PIPE,stdout=subprocess.PIPE) as proc:
        try:
            proc.stdin.write(frame("initialize",dict(protocolVersion="2025-06-18",capabilities={},
                             clientInfo=dict(name="measure",version="1")),0))
            proc.stdin.flush()
            assert json.loads(proc.stdout.readline())["id"]==0
            proc.stdin.write(frame("notifications/initialized",{}))
            samples=[]
            results=[]
            for i,q in enumerate(queries,1):
                proc.stdin.write(frame("tools/call",dict(name="hwp_read_native",arguments=q),i))
                proc.stdin.flush()
                msg=json.loads(proc.stdout.readline())
                assert msg["id"]==i and not msg["result"]["isError"]
                results.append(json.loads(msg["result"]["content"][0]["text"]))
                samples.append((perf_counter()-started)*1000)
                started=perf_counter()
            info=psutil.Process(proc.pid).memory_info()
            peak=getattr(info,"peak_wset",None)
            proc.stdin.close()
            assert proc.wait(timeout=20)==0
            return results,samples,peak
        finally:
            if proc.poll() is None:
                proc.kill()


def pinned_case(path):
    # Both modes use the same cached index. Only explicit pinning skips the
    # full current-source hash. Interleave reads to reduce order bias.
    with subprocess.Popen([exe,"mcp","--root",path.parent],cwd=path.parent,
                          stdin=subprocess.PIPE,stdout=subprocess.PIPE,env=dict(os.environ,PATH="")) as proc:
        try:
            proc.stdin.write(frame("initialize",dict(protocolVersion="2025-06-18",capabilities={},
                        clientInfo=dict(name="snapshot",version="1")),0))
            proc.stdin.write(frame("notifications/initialized",{}))
            proc.stdin.flush()
            assert json.loads(proc.stdout.readline())["id"]==0
            def read(i,filename=path.name,fail=None,**extras):
                args=dict(file_path=filename,text_only=True,reuse=True,
                          ranges=[dict(offset=500,limit=256)],**extras)
                start=perf_counter()
                proc.stdin.write(frame("tools/call",dict(name="hwp_read",arguments=args),i))
                proc.stdin.flush()
                reply=json.loads(proc.stdout.readline())
                elapsed=1000*(perf_counter()-start)
                value=reply["result"]["structuredContent"]
                assert reply["id"]==i and reply["result"]["isError"]==(fail is not None),reply
                if fail: assert value["code"]==fail,value
                return value,elapsed
            first,initial=read(1)
            key=first["source_fingerprint"]
            assert not first["reused"] and first["ranges"][0]["text"]
            sample=[[],[]]
            for i in range(12):
                pin=(i%4 in (0,3))
                row,ms=read(i+2,**({"snapshot_fingerprint":key} if pin else {}))
                assert row["ranges"]==first["ranges"] and row["reused"] and row.get("snapshot",False)==pin
                sample[int(pin)].append(ms)
            other=path.parent/"revision.hwpx"
            other.write_bytes(subprocess.run([exe,"compose-json"],input=b'{"markdown":"revision"}',
                                  capture_output=True,check=True).stdout)
            read(20,other.name,"SNAPSHOT_EXPIRED",snapshot_fingerprint=key)
            read(21,fail="INVALID_REUSE_OPTIONS",snapshot_fingerprint=key,include_styles=True)
            # This is a disposable generated fixture only.
            other.replace(path)
            old,_=read(22,snapshot_fingerprint=key)
            assert old["ranges"]==first["ranges"] and old["snapshot"]
            latest,_=read(23)
            assert not latest["reused"] and latest["source_fingerprint"]!=key
            read(24,fail="SNAPSHOT_EXPIRED",snapshot_fingerprint=key)
            proc.stdin.close()
            assert proc.wait(timeout=15)==0
            fresh,pinned=map(statistics.median,sample)
            return dict(initialMs=initial,validateMs=sample[0],pinnedMs=sample[1],
                        medianFactor=fresh/pinned,replacementVerified=True)
        finally:
            if proc.poll() is None:proc.kill()


def entropy_case(folder, seed):
    """300 MiB of real section data. Exceeds 64 MiB even after Deflate."""
    rng=random.Random(34)
    path=folder/"overflow.hwpx"
    with zipfile.ZipFile(seed) as source, zipfile.ZipFile(path,"x") as z:
        for name in source.namelist():
            data=source.read(name)
            if name!="Contents/section0.xml":
                z.writestr(name,data)
                continue
            start,end=data.split(b"</hs:sec>")
            with z.open(name,"w") as xml:
                xml.write(start)
                for i in range(4800):
                    xml.write(b"<hp:p><hp:run><hp:t>")
                    xml.write(base64.b64encode(rng.randbytes(49152)))
                    xml.write(b"</hp:t></hp:run></hp:p>")
                xml.write("<hp:p><hp:run><hp:t>끝😀확인</hp:t></hp:run></hp:p></hs:sec>".encode()+end)
    queries=[dict(queries=["끝😀확인"]),dict(ranges=[dict(offset=314577000,limit=1024)]),
             dict(queries=["끝😀확인","고유시작"])]
    pages,times,peak=run(path,queries)
    assert pages[0]["results"][0]["match_count"]==1 and pages[2]["results"][0]==pages[0]["results"][0]
    assert pages[2]["results"][1]["match_count"]==1
    assert pages[1]["ranges"][0]["text"].rstrip().endswith("끝😀확인")
    report=dict(bytes=path.stat().st_size,units=pages[0]["units"],peakWorkingSet=peak,
                queriesMs=times,tailVerified=True)
    if "--baseline" in sys.argv:
        previous=Path(sys.argv[sys.argv.index("--baseline")+1]).resolve()
        # Counterbalance cache warmth and process startup. Keep the first
        # observation, then measure three pairs in each order.
        series={"candidate":[],"previous":[]}
        for i in range(6):
            order=["previous","candidate"] if i%2==0 else ["candidate","previous"]
            for key in order:
                batch,ms,memory=run(path,queries,previous if key=="previous" else exe)
                assert batch==pages, "baseline and candidate returned different pages"
                series[key].append(dict(ms=ms,peak=memory))
        def median(key):
            rows=series[key]
            return [statistics.median(v) for v in zip(*(row["ms"] for row in rows))],max(
                (row["peak"] for row in rows if row["peak"] is not None),default=None)
        elapsed,rss=median("previous")
        times,peak=median("candidate")
        # Expose sustained regressions to release checks, without making
        # sub-millisecond noise a CI failure.
        report["regressionWarnings"]=[]
        if sum(times)>sum(elapsed)*1.15:
            report["regressionWarnings"].append("total query time exceeds baseline by >15%")
        if peak and rss and peak>rss*1.15:
            report["regressionWarnings"].append("peak working set exceeds baseline by >15%")
        report.update(firstObservedMs=report["queriesMs"],queriesMs=times,peakWorkingSet=peak,
                      orderBalanced=series,equal=True,baselineMs=elapsed,baselinePeakWorkingSet=rss,
                      totalFactor=sum(elapsed)/sum(times),queryFactors=[a/b for a,b in zip(elapsed,times)])
    report["workspace"]=pinned_case(path)
    print(json.dumps(report),flush=True)


if __name__=="__main__":
    if not __debug__:
        raise RuntimeError("Enable assertions")
    with tempfile.TemporaryDirectory(dir=ROOT/"build") as folder:
        seed=Path(folder)/"seed.hwpx"
        seed.write_bytes(subprocess.run([str(exe),"compose-json"],input='{"markdown":"고유시작"}'.encode(),
                         capture_output=True,check=True,timeout=30).stdout)
        if "--entropy" in sys.argv:
            entropy_case(Path(folder),seed)
            sys.exit(0)
        source,rows=build(Path(folder),300,seed)
        if "--style" in sys.argv:
            started=perf_counter()
            with source.open("rb") as stream:
                profile=json.loads(subprocess.run([exe,"style-json"],stdin=stream,capture_output=True,
                                                  timeout=120,check=True).stdout)
            elapsed=perf_counter()-started
            assert profile["characters"]==len("고유시작")+rows*24*len("신문장문자료가나다라마1234567890")+len("마지막확인항목")
            assert profile["layout"]["font_pt"]==10 and profile["layout"]["line_spacing"]==160
            print(json.dumps(dict(bytes=source.stat().st_size,paragraphs=rows+2,seconds=elapsed,
                                  profile=profile),ensure_ascii=False),flush=True)
            sys.exit(0)
        queries=[dict(ranges=[dict(offset=i*15000000,limit=2048)]) for i in range(8)]
        queries[0]["queries"]=["마지막 확인 항목"]
        pages,times,peak=run(source,queries)
        assert pages[0]["results"][0]["match_count"]==1
        fresh=[]
        for i,query in enumerate(queries):
            ref,elapsed,_=run(source,[query])
            assert ref[0]==pages[i] and ref[0]["ranges"][0]["text"]
            fresh.extend(elapsed)
        print(json.dumps(dict(bytes=source.stat().st_size,paragraphsAdded=rows+1,peakWorkingSet=peak,
              requests=len(queries),equal=True,coldMs=fresh,sessionMs=times,
              totalFactor=sum(fresh)/sum(times),
              followupFactor=statistics.median(fresh[1:])/statistics.median(times[1:]))))
