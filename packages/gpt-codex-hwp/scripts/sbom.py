"""Produce a dependency inventory without embedding machine paths."""
import json, os, sys
from datetime import datetime, timezone
from pathlib import Path
d=json.load(sys.stdin)
ids={p["id"]:f"SPDXRef-Package-{i}" for i,p in enumerate(d["packages"])}
root=ids[d["resolve"]["root"]]
packages=[dict(SPDXID=ids[p["id"]],name=p["name"],versionInfo=p["version"],downloadLocation="NOASSERTION",
               licenseDeclared="NOASSERTION",licenseConcluded="NOASSERTION",filesAnalyzed=False,
               copyrightText="NOASSERTION",comment=p.get("license") or "See LICENSE") for p in d["packages"]]
links=[dict(spdxElementId=ids[n["id"]],relationshipType="DEPENDS_ON",relatedSpdxElement=ids[dep])
       for n in d["resolve"]["nodes"] for dep in n["dependencies"]]
links.append(dict(spdxElementId="SPDXRef-DOCUMENT",relationshipType="DESCRIBES",relatedSpdxElement=root))
doc=dict(spdxVersion="SPDX-2.3",dataLicense="CC0-1.0",SPDXID="SPDXRef-DOCUMENT",name="codex-hwp",
         documentNamespace="https://spdx.org/spdxdocs/codex-hwp-"+os.environ["EXPECTED_RELEASE_SHA"],
         creationInfo=dict(creators=["Tool: codex-hwp-sbom"],created=datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")),
         packages=packages,relationships=links)
Path(sys.argv[1]).write_text(json.dumps(doc,indent=2),encoding="utf8")
