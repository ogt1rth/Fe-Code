"use strict";
// Offline extractor for pinned Code-OSS stable API and DebugProtocol declarations.
// Reads declaration files as data; never loads workspace modules or plugins.
// TypeScript must be an independently trusted compiler selected by operator.
const fs = require("node:fs");
const path = require("node:path");
const crypto = require("node:crypto");
const COMMIT = "37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d";
const INPUTS = {
    dap: { path: "src/vs/workbench/contrib/debug/common/debugProtocol.d.ts", sha: "15aca63e5868ad7afe462682112cd01acc16b43b539abb0d6c65981b9f997b6d" },
    ext: { path: "src/vscode-dts/vscode.d.ts", sha: "2ed839b15a70a248cea4f01e88310a9d819f8a58ad6a07a1b5b33c09d8310d59" },
};
function need(ok,msg) { if (!ok) throw Error(msg); }
function digest(v) { return crypto.createHash("sha256").update(v).digest("hex"); }
function run(argv) {
    need(argv.length === 3, "usage: node inventory.cjs /trusted/typescript.cjs /pinned/debugProtocol.d.ts /pinned/vscode.d.ts");
    need(argv.every(a=>path.isAbsolute(a)), "pass absolute paths");
    need(digest(fs.readFileSync(argv[0])) === "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39", "unexpected TypeScript compiler bytes");
    const ts = require(argv[0]);
    need(ts.version === "6.0.3", "compiler version differs from pinned 6.0.3");
    const read = (key,index) => {
        const raw = fs.readFileSync(argv[index]);
        need(digest(raw)===INPUTS[key].sha, "unexpected source version: "+key);
        const s = ts.createSourceFile(INPUTS[key].path,raw.toString("utf8"),ts.ScriptTarget.Latest,true,ts.ScriptKind.TS);
        need(s.parseDiagnostics.length===0, "invalid declaration source: "+key);
        return s;
    };
    const dap=read("dap",1), ext=read("ext",2);
    const line=(source,node)=>source.getLineAndCharacterOfPosition(node.getStart(source)).line+1;
    const sort=(a,b)=>a<b?-1:a>b?1:0;
    const droot=dap.statements.find(n=>ts.isModuleDeclaration(n)&&n.name.text==="DebugProtocol");
    const eroot=ext.statements.find(n=>ts.isModuleDeclaration(n)&&n.name.text==="vscode");
    need(droot?.body?.statements && eroot?.body?.statements, "expected ambient roots");
    const prot=[]; const extRows=[];
    for(const i of droot.body.statements) {
        if(!ts.isInterfaceDeclaration(i)) continue;
        const base=i.heritageClauses?.flatMap(x=>x.types.map(y=>y.expression.getText(dap)))||[];
        if(base.includes("Request") || base.includes("Event")) {
            const isReq=base.includes("Request");
            // Pinned generated declarations keep wire literals in comments.
            const match=i.getText(dap).match(isReq?/\/\/\s*command:\s*'([^']+)'/:/\/\/\s*event:\s*'([^']+)'/);
            need(match, "missing DAP wire name: "+i.name.text);
            prot.push({kind:isReq?"request":"event",name:match[1],type:i.name.text,line:line(dap,i)});
        } else if(i.name.text==="Capabilities") {
            for (const m of i.members) prot.push({kind:"adapterCapabilityField",name:m.name.getText(dap),line:line(dap,m)});
        } else if(i.name.text==="InitializeRequestArguments") {
            for (const m of i.members) if(m.name?.text?.startsWith("supports")) prot.push({kind:"clientCapabilityField",name:m.name.text,line:line(dap,m)});
        }
    }
    const byId=new Map();
    const record=(category, qualifiedName, node, symbolKind)=>{
        const k=category+":"+qualifiedName+":"+symbolKind;
        let r=byId.get(k);
        if(!r) {
            r={category,qualifiedName,symbolKind,lines:[]};
            byId.set(k,r);extRows.push(r);
        }
        r.lines.push(line(ext,node));
    };
    const anon=new Map([[ts.SyntaxKind.Constructor,"<constructor>"],[ts.SyntaxKind.IndexSignature,"<index>"],
                        [ts.SyntaxKind.CallSignature,"<call>"],[ts.SyntaxKind.ConstructSignature,"<construct>"]]);
    function walk(stmts,owner) {
        for(const s of stmts) {
            if(ts.isModuleDeclaration(s)){
                const q=owner+"."+s.name.text;record("namespace",q,s,"namespace");
                need(ts.isModuleBlock(s.body),"unexpected nested module shape");walk(s.body.statements,q);
            } else if(ts.isVariableStatement(s)){
                for(const v of s.declarationList.declarations){
                    need(ts.isIdentifier(v.name),"unexpected binding");
                    record("value",owner+"."+v.name.text,v,"variable");
                }
            } else if(ts.isFunctionDeclaration(s) || ts.isTypeAliasDeclaration(s) || ts.isInterfaceDeclaration(s) ||
                      ts.isClassDeclaration(s) || ts.isEnumDeclaration(s)) {
                const q=owner+"."+s.name.text;
                const kind=ts.SyntaxKind[s.kind];
                record(ts.isInterfaceDeclaration(s)||ts.isTypeAliasDeclaration(s)?"type":"value",q,s,kind);
                for(const m of s.members||[]) {
                    const name=m.name?.getText(ext)||anon.get(m.kind);
                    need(name,"unknown declaration member type: "+ts.SyntaxKind[m.kind]);
                    record("declared-member",q+"."+name,m,ts.SyntaxKind[m.kind]);
                }
            } else { throw Error("unhandled top-level declaration "+ts.SyntaxKind[s.kind]); }
        }
    }
    walk(eroot.body.statements,"vscode");
    prot.sort((a,b)=>sort(a.kind+":"+a.name,b.kind+":"+b.name));
    need(new Set(prot.map(x=>x.kind+":"+x.name)).size===prot.length,"duplicate DAP wire entry");
    extRows.sort((a,b)=>sort(a.qualifiedName+":"+a.symbolKind,b.qualifiedName+":"+b.symbolKind));
    const counts=(xs,key)=>Object.fromEntries([...new Set(xs.map(x=>x[key]))].sort().map(k=>[k,xs.filter(x=>x[key]===k).length]));
    console.log(JSON.stringify({version:1,commit:COMMIT,compiler:ts.version,inputs:INPUTS,
        note:"Targets only, not implementation claims. Direct declarations; overload locations retained; excludes anonymous shapes, inherited expansion, proposed API, wire argument subfields, contribution schemas and behavior.",
        counts:{dap:counts(prot,"kind"),extension:counts(extRows,"category")},dap:prot,extension:extRows},null,2));
}
try {run(process.argv.slice(2));} catch(e) {console.error("inventory failed: "+e.message);process.exitCode=1;}
