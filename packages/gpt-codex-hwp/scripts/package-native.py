"""Build a self-contained Rust plugin for the host. Python is a release tool only."""
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import zipfile

ROOT=Path(__file__).resolve().parents[1]
REPO=ROOT.parents[1]
PLUGIN=REPO/"plugins/gpt-codex-hwp"
OUTPUT=REPO/"benchmark-output"
TARGET=ROOT/"build/native"
WORKER="codex-hwp-native"+(".exe" if os.name=="nt" else "")
ENV=dict(os.environ,CARGO_TARGET_DIR=str(TARGET))
_REMAPS=[]
_CARGO_HOME=Path(os.environ["CARGO_HOME"]) if os.environ.get("CARGO_HOME") else Path.home()/".cargo"
for _src,_dst in ((_CARGO_HOME,"/cargo"),(Path.home(),"/builder"),(REPO,"/src")):
    _s=str(_src)
    if _s:
        _REMAPS.extend(["--remap-path-prefix",f"{_s}={_dst}"])
_EXISTING=os.environ.get("CARGO_ENCODED_RUSTFLAGS","")
if _EXISTING:
    ENV["CARGO_ENCODED_RUSTFLAGS"]=_EXISTING+"\x1f"+"\x1f".join(_REMAPS)
else:
    ENV["CARGO_ENCODED_RUSTFLAGS"]="\x1f".join(_REMAPS)

def run(*args):
    return subprocess.run(args,check=True,stdout=subprocess.PIPE,cwd=ROOT,env=ENV).stdout.decode("utf8")

def sha(b):
    return hashlib.sha256(b).hexdigest()

def package():
    manifest=["--locked","--manifest-path","rust/Cargo.toml"]
    run("cargo","build","--release",*manifest)
    host=re.search(r"host: (\S+)",run("rustc","-vV"))[1]
    meta=json.loads(run("cargo","metadata","--offline",*manifest,"--format-version","1","--filter-platform",host))
    parts={}
    def include(k,data):
        if k in parts or any(t in ("",".","..") or "\\" in t or ":" in t for t in k.split("/")):
            raise ValueError(k)
        parts[k]=data
    include("bin/"+WORKER,(TARGET/"release"/WORKER).read_bytes())
    notices=[]
    for dep in sorted(meta["packages"],key=lambda d:d["id"]):
        if dep["id"]==meta["resolve"]["root"]: continue
        if not (dep["source"] or "").startswith("registry+") or not dep.get("license"):raise ValueError(dep["name"])
        files=sorted(p for p in Path(dep["manifest_path"]).parent.iterdir() if p.is_file() and
                     re.fullmatch(r"(license|copying|notice|unlicense)([-.][a-z0-9.-]+)?",p.name,re.I))
        if not files:raise ValueError(dep["name"])
        notices.append(dep["name"]+" "+dep["version"]+" ("+dep["license"]+")")
        notices.extend(p.name+"\n"+p.read_text(encoding="utf8") for p in files)
    include("RUST-NOTICES.txt","\n\n".join(notices).encode())
    for k in ["LICENSE","NOTICE","THIRD_PARTY_NOTICES.md",".codex-plugin/plugin.json",".claude-plugin/plugin.json",
              "assets/gpt-codex-hwp-icon-64.png","assets/gpt-codex-hwp-icon.png","skills/gpt-codex-hwp/SKILL.md",
              "skills/gpt-codex-hwp/agents/openai.yaml","skills/gpt-codex-hwp/assets/gpt-codex-hwp-icon.png",
              "skills/gpt-codex-hwp/assets/gpt-codex-hwp-icon-64.png"]:
        include(k,(PLUGIN/k).read_bytes())
    if os.name=="nt":include("bin/hancom-preview.ps1",(ROOT/"scripts/hancom-preview.ps1").read_bytes())
    include("START.md",(REPO/"docs/native-engine.md").read_bytes())
    include("SHA256SUMS","".join(sha(data)+"  "+k+"\n" for k,data in parts.items()).encode())
    stream=io.BytesIO()
    with zipfile.ZipFile(stream,"w") as z:
        for k,data in parts.items():
            entry=zipfile.ZipInfo(k,(2000,1,1,0,0,0))
            entry.create_system=3
            entry.external_attr=(0o100755 if k.startswith("bin/") else 0o100644)<<16
            z.writestr(entry,data,compress_type=zipfile.ZIP_DEFLATED,compresslevel=6)
    payload=stream.getvalue()
    OUTPUT.mkdir(exist_ok=True)
    path=OUTPUT/f"codex-hwp-{host}-{sha(payload)[:12]}.zip"
    try:
        with path.open("xb") as f:f.write(payload)
    except FileExistsError:
        if path.read_bytes()!=payload:raise
    return dict(path=str(path),bytes=len(payload),sha256=sha(payload),host=host,entries=len(parts))

if __name__=="__main__":
    print(json.dumps(package()))
