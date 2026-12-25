#!/usr/bin/env python3
"""Offline, auditable comparison of pinned Settings navigation and FE's actual registry.

Scope is deliberately narrow: a TOC glob is NOT a registered option. An
extension manifest is a declaration, not proof of FE extension API support.
No running editor, extension, user settings, network, or project files opened.
"""
import argparse, json, re, subprocess
from collections import defaultdict
from pathlib import Path

PIN = "37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d"
LAYOUT = "src/vs/workbench/contrib/preferences/browser/settingsLayout.ts"
FE = Path(__file__).resolve().parents[2]
P = argparse.ArgumentParser(description=__doc__)
P.add_argument("--upstream",type=Path,default=FE.parent/"vscode")
dest=P.add_mutually_exclusive_group()
dest.add_argument("--output",type=Path,help="Write the report instead of stdout")
dest.add_argument("--check",type=Path,help="Fail if the committed report differs from regenerated evidence")
P.add_argument("--extensions",action="store_true",help="Also read individual built-in package.json configuration declarations")
P.add_argument("--core-literals",action="store_true",help="Also inventory literal schema candidates in core registry-related TypeScript")
args=P.parse_args()
def git(*argv):
    return subprocess.check_output(["git","-C",str(args.upstream),*argv])
def blob(path):
    return git("show",f"{PIN}:{path}").decode("utf8")
def jsonc(text):
    # Strip JS comments outside strings; packaged extensions sometimes use JSONC.
    parts=[]; i=0
    while i<len(text):
        ch=text[i]
        if ch=='"':
            j=i+1
            while j<len(text):
                if text[j]=='\\': j+=2;continue
                if text[j]=='"': j+=1;break
                j+=1
            parts.append(text[i:j]);i=j
        elif text.startswith("//",i):
            j=text.find("\n",i+2);i=len(text) if j<0 else j
        elif text.startswith("/*",i):
            j=text.find("*/",i+2)
            if j<0: raise ValueError("Unclosed JSONC comment")
            parts.append(" ");i=j+2
        elif ch==",":
            # Trailing comma cleanup in a second quote-safe pass below.
            parts.append(ch);i+=1
        else: parts.append(ch);i+=1
    clean="".join(parts)
    clean=re.sub(r'"(?:\\.|[^"\\])*"|,\s*(?=[}\]])',lambda m:m[0] if m[0].startswith('"') else "",clean)
    return json.loads(clean)
layout=blob(LAYOUT)
toc=defaultdict(list)
for line in layout.splitlines():
    match=re.match(r"^(\t{3}|\t{5})id:\s*'([^']+)'",line)
    if not match:continue
    key=match[2]
    if len(match[1])==3:toc[key]
    elif "/" in key:toc[key.split("/",1)[0]].append(key)
common=re.search(r"const COMMONLY_USED_SETTINGS:[^=]+=\s*\[(.*?)\];",layout,re.S)
if not common:raise SystemExit("Pinned Commonly Used declaration not recognized")
ids=re.findall(r"'([^']+)'",common[1])
registry=re.findall(r'\bspec!\(\s*"([^"]+)"',(FE/"crates/fe-settings/src/lib.rs").read_text())
if len(registry)!=len(set(registry)) or len(toc)<4:raise SystemExit("Ambiguous registry or TOC")
report={"upstreamCommit":PIN,
        "scope":{"toc":"top-level and immediate child IDs, not individual settings",
                 "fe":"typed literal keys; runtime implementation and known caveats require their documented fixtures",
                 "common":"exact upstream order intersected with the typed FE registry"},
        "pinnedCategories":dict(toc),
        "feRegistry":sorted(registry),
        "commonlyUsed":[{"id":key,"registeredInFE":key in registry} for key in ids]}
def blobs(paths):
    if not paths: return
    batch=subprocess.run(["git","-C",str(args.upstream),"cat-file","--batch"],
        input="".join(f"{PIN}:{p}\n" for p in paths).encode(),stdout=subprocess.PIPE,check=True).stdout
    at=0
    for path in paths:
        nl=batch.index(b"\n",at);typ=batch[at:nl].split();n=int(typ[-1])
        if typ[1]!=b"blob": raise SystemExit(f"Not a blob: {path}")
        raw=batch[nl+1:nl+1+n];at=nl+n+2
        yield path,raw

# Keep TOC selectors distinct from registrations: many are wildcards or
# aliases; an empty FE intersection is not a count of unavailable settings.
sections=list(re.finditer(r"(?m)^\t(?:\t\t|\t\t\t\t)id:\s*'([^']+)'",layout))
selectors={}
for i,m in enumerate(sections):
    end=sections[i+1].start() if i+1<len(sections) else len(layout)
    block=re.search(r"\bsettings:\s*\[(.*?)\]",layout[m.end():end],re.S)
    if block:
        entries=[entry for entry in re.findall(r"'([^']+)'",block[1])]
        selectors[m[1]]=entries
report["pinnedTocSelectors"]=selectors
if args.core_literals:
    # Evidence only: some declarations are conditional. Dynamic computed keys,
    # registrations added through object spreads, and runtime inputs are not
    # inferred from arbitrary string occurrences or treated as absent.
    choices=["-e","registerConfiguration","-e","IConfigurationNode","-e","IConfigurationPropertySchema","-e","editorOptionsRegistry"]
    result=subprocess.run(["git","-C",str(args.upstream),"grep","-l","-F",*choices,PIN,"--","src/vs/**/*.ts"],
        stdout=subprocess.PIPE,check=True)
    files=sorted({line.split(":",1)[-1] for line in result.stdout.decode().splitlines()
        if "/test/" not in line and not line.endswith(".test.ts") and not line.endswith(".d.ts")})
    values={}; opt="src/vs/editor/common/config/editorOptions.ts"
    # Exact direct indentation prevents accidentally associating a child
    # property's type with its parent. Keep explicit schema fields rather
    # than matching every dotted identifier in the source.
    literal=re.compile(r"""(?m)^(?P<ind>[ \t]*)['"](?P<key>[a-zA-Z][\w-]*(?:\.[\w-]+)+)['"]\s*:\s*\{""")
    direct=re.compile(r"""register\(new Editor(?:Boolean|Int|Float|String|StringEnum|Enum)Option\(\s*EditorOption\.\w+\s*,\s*'([^']+)'""")
    for path,raw in blobs(files):
        code=raw.decode("utf8"); rows=[]
        for m in literal.finditer(code):
            end=re.search(r"(?m)^"+re.escape(m["ind"])+r"\}\s*[,;]?",code[m.end():m.end()+30000])
            if not end:continue
            body=code[m.end():m.end()+end.start()]
            field=r"""(?m)^"""+re.escape(m["ind"])+r"""(?:\t| {2}| {4})['"]?(?:type|enum|anyOf|oneOf|allOf|\$ref)['"]?\s*:"""
            if re.search(field,body):
                rows.append({"id":m["key"],"line":code.count("\n",0,m.start())+1,"evidence":"literal-schema-object"})
        if path==opt:
            for m in direct.finditer(code):
                rows.append({"id":"editor."+m[1],"line":code.count("\n",0,m.start())+1,"evidence":"registered-editor-option"})
        if rows:values[path]=rows
    seen={row["id"] for rows in values.values() for row in rows}
    report["coreLiteralScope"]={"examined":len(files),"withCandidates":len(values),"uniqueCandidateIds":len(seen),
        "excluded":"Computed keys, inherited/object-spread schemas, runtime registrations and conditional availability are not resolved. A literal schema object is evidence, not a guarantee that it is active on every product/platform.",
        "feKeysWithEvidence":sorted(set(registry)&seen),"feKeysWithoutThisEvidence":sorted(set(registry)-seen)}
    report["coreLiteralEvidence"]=values
    # Named, audited registrations omitted by the literal matcher above.
    # Keep these separate instead of turning arbitrary references into options.
    exceptions={}
    def refs(path, needles):
        lines=blob(path).splitlines();out=[]
        for needle in needles:
            hits=[i for i,line in enumerate(lines,1) if needle in line]
            if len(hits)!=1:raise ValueError(f"Unresolved explicit provenance: {path}: {needle}")
            out.append({"file":path,"line":hits[0]})
        return out
    for name,cls in [("fontSize","EditorFontSize"),("fontWeight","EditorFontWeight"),("lineHeight","EditorLineHeight"),("lineNumbers","EditorRenderLineNumbersOption")]:
        exceptions["editor."+name]=refs(opt,[f"EditorOption.{name}, '{name}',",f"{name}: register(new {cls}())"])
    exceptions["workbench.colorTheme"]=refs("src/vs/workbench/services/themes/common/workbenchThemeService.ts",["COLOR_THEME = 'workbench.colorTheme'"])+refs("src/vs/workbench/services/themes/common/themeConfiguration.ts",["[ThemeSettings.COLOR_THEME]: colorThemeSettingSchema,"])
    report["feAdditionalVerifiedRegistrations"]=exceptions
if args.extensions:
    # Top-level built-in extension packages only. Test fixtures, adjacent tools,
    # external marketplace packages and generated extension settings are excluded.
    paths=git("ls-tree","-r","--name-only",PIN,"--","extensions").decode().splitlines()
    paths=sorted(p for p in paths if re.fullmatch(r"extensions/[^/]+/package\.json",p))
    # One Git process, one sequential batch; never check out or execute the source.
    values={};count=0;invalid=[]
    for path,raw in blobs(paths):
        try:data=jsonc(raw.decode("utf-8-sig"))
        except (UnicodeError,ValueError) as exc:
            invalid.append({"file":path,"reason":str(exc)}); continue
        c=data.get("contributes",{}).get("configuration",[])
        nodes=[c] if isinstance(c,dict) else c
        if not isinstance(nodes,list):invalid.append({"file":path,"reason":"nonstandard configuration"});continue
        keys=sorted({key for node in nodes if isinstance(node,dict) for key in node.get("properties",{})})
        if keys:
            values[path]=keys;count+=len(keys)
    report["builtInManifestScope"]={"examined":len(paths),"declaring":len(values),"declarations":count,
        "uniqueSettingIds":len(set(k for keys in values.values() for k in keys)),
        "excluded":"core TS registrations, dynamic or computed settings, language defaults, extension configurationDefaults, nested tests/tools, runtime installs",
        "unreadable":invalid}
    report["builtInManifestDeclarations"]=values
encoded=json.dumps(report,ensure_ascii=False,indent=2)+"\n"
if args.output:args.output.write_text(encoded)
elif args.check:
    if args.check.read_text()!=encoded:raise SystemExit("Settings inventory differs: regenerate the report and review source/registry changes")
    print(f"Verified {args.check}: {len(registry)} FE keys, {len(toc)} upstream root categories")
else:print(encoded,end="")
