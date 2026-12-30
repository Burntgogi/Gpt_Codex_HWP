"""Isolated historical properties. No legacy modules are shipped or installed."""
import io
import json
import subprocess
import tempfile
import zipfile
from pathlib import Path

BASE = "686b4b2ca91fe71408b90d3585f51ee4de7be47b"
ROOT = Path(__file__).resolve().parents[1]


def replay():
    package = "packages/gpt-codex-hwp"
    data = subprocess.check_output(["git", "archive", "--format=zip", BASE, "scripts",
        "plugins/gpt-codex-hwp/examples", "package.json", package+"/src/shared", package+"/release-scripts", package+"/package.json",
        package+"/tests/font-integrity.test.ts"], cwd=ROOT.parents[1])
    with tempfile.TemporaryDirectory(dir=ROOT/"build") as work, zipfile.ZipFile(io.BytesIO(data)) as z:
        z.extractall(work)
        path = Path(work)
        fixture = path/package/"tests/font-integrity.test.ts"
        with fixture.open("a", encoding="utf8") as f:
            f.write("\nexport {fontFixture, typographySnapshot, unchangedEntrySnapshot};\n")
        runner = path/"replay.mjs"
        runner.write_text(PROPERTIES, encoding="utf8")
        log = subprocess.run(["node", "--import", "tsx", runner], cwd=path, capture_output=True,
                             encoding="utf8", errors="replace", timeout=150)
        if log.returncode:
            raise RuntimeError((log.stderr[-1800:],log.stdout[-750:]))
        return dict(commit=BASE, counts=json.loads((path/"counts.json").read_text()))


PROPERTIES = r'''
import assert from "node:assert/strict";
import {writeFile, stat, unlink} from "node:fs/promises";
import {resolve} from "node:path";
import JSZip from "jszip";
import {fontFixture, typographySnapshot, unchangedEntrySnapshot} from "./packages/gpt-codex-hwp/tests/font-integrity.test.ts";
import {normalizeGeneratedFontReferences as repair} from "./packages/gpt-codex-hwp/src/shared/hwpx-font-integrity.ts";
import {writeFilesExclusively} from "./packages/gpt-codex-hwp/src/shared/output.ts";
import {runInstalledLargeDocumentSmoke as large, runInstalledRuntimeSmoke as smoke} from "./scripts/installed-runtime-smoke.mjs";

import {isWindowsNetworkPath} from "./packages/gpt-codex-hwp/src/shared/paths.ts";
const counts = {};
for(let bits=0;bits<16;bits++)for(const host of ["server","서버","127.0.0.1"]){
  const [a,b,c,d]=[1,2,4,8].map(bit=>bits&bit?"/":"\\");
  assert.equal(isWindowsNetworkPath(a+b+host+c+"share"+d+"file.hwpx"),true);
  assert.equal(isWindowsNetworkPath(a+host+c+"share"+d+"file.hwpx"),false);
  pass("UNC paths");
}
function pass(key) {counts[key]=(counts[key]??0)+1}
const scripts=["hangul","latin","hanja","japanese","other","symbol","user"];
for(let mask=0; mask<128; ++mask){
  const refs=Object.fromEntries(scripts.map((s,i)=>[s,mask&(1<<i)?"99999":i<2?"2":"0"]));
  const input=await fontFixture({refs,ratios:["95","91"]});
  const result=await repair(input);
  const expected=["7","8"].flatMap(char_pr_id=>scripts.filter(s=>refs[s]==="99999")
    .map(script=>({char_pr_id,script,from:"99999",to:"0"})));
  assert.deepEqual(result.changes,expected);
  assert.equal(result.changed_reference_count,expected.length);
  assert.deepEqual(await typographySnapshot(result.bytes),await typographySnapshot(input));
  assert.deepEqual(await unchangedEntrySnapshot(result.bytes),await unchangedEntrySnapshot(input));
  assert.equal((await repair(result.bytes)).changed,false);
  pass("font repairs");
}
for(const decl of ['<?xml version="1.0" encoding="UTF-8"?>',"<?xml version='1.0' encoding='utf-8'?>",""]){
  for(const name of ["한글","한글😀","가&앰프","한글"]){
    const z=await JSZip.loadAsync(await fontFixture({uniformRef:"99999"}));
    const key="Contents/header.xml",escaped=name.replaceAll("&","&amp;");
    const header=(await z.file(key).async("string")).replace(/^<\?xml.*?\?>/,decl).replace(/face="[^"]*"/,'face="'+escaped+'"');
    assert.ok(header.includes(escaped));
    z.file(key,header);
    const result=await repair(await z.generateAsync({type:"uint8array"}));
    const text=await (await JSZip.loadAsync(result.bytes)).file(key).async("string");
    assert.equal(result.changed_reference_count,7);
    assert.ok(text.includes(escaped) && !text.includes("99999"));
    assert.equal((text.match(/<\?xml/g)??[]).length,decl?1:0);
    if(decl) assert.ok(text.startsWith('<?xml version="1.0" encoding="UTF-8"?>\n'));
    assert.equal((await repair(result.bytes)).changed,false);
    pass("font header Unicode");
  }
}
for(let n=1;n<=4;n++)for(let fail=0;fail<n;fail++){
  const files=Array.from({length:n},(_,i)=>({path:resolve("out"+i),data:"한글"+i}));
  const fault=Object.assign(new Error("fault"),{code:"ENOSPC"});
  await assert.rejects(writeFilesExclusively(files,{unitTestBeforeWrite(_,i){if(i===fail)throw fault}}),error=>{
    if(!fail)assert.equal(error,fault);
    else {assert.equal(error.code,"ENOSPC");assert.deepEqual(error.release,{emptied:fail,neverWritten:n-fail,possiblyPartial:0,complete:0})}
    return true;
  });
  for(const file of files){assert.equal((await stat(file.path)).size,0);await unlink(file.path)}
  pass("writer handle accounting");
}
for(const sizeMiB of [undefined,null,10,100,0,-1,9,11,99,101,10.5,"10","100",NaN,Infinity,300,512]){
  let calls=0,output="";
  const ok=await large({sizeMiB,async prepareRuntime(){calls++;throw Error("stop")},stdout:{write(s){output+=s}},setExitCode(){}});
  const valid=[10,100].includes(sizeMiB??10);
  assert.equal(ok,false);assert.equal(calls,Number(valid));
  assert.equal(output.includes("stage=size"),!valid);
  pass("production size tiers");
}
for(const length of [0,1,255,65535,65536,65537,98304])for(const split of new Set([0,1,length>>1,length].filter(i=>i<=length))){
  let output="",called=0;
  const ok=await smoke({runtimeRoot:resolve("plugins/gpt-codex-hwp"),async createRuntimeSession(_,observer){
    called++;observer.onInitializeBoundary("process-spawned");
    const data=Buffer.alloc(length,120);
    observer.onStderr(data.subarray(0,split));observer.onStderr(data.subarray(split));
    throw Error("private");
  },stdout:{write(s){output+=s}},setExitCode(){}});
  assert.equal(called,1);assert.equal(ok,false);
  assert.equal(output,"RUNTIME_SMOKE status=failed stage=initialize boundary=process-spawned stderrBytes="+Math.min(length,65537)+"\n");
  pass("smoke redaction");
}
await writeFile("counts.json",JSON.stringify(counts));
'''

if __name__ == "__main__":
    print(json.dumps(replay()))
