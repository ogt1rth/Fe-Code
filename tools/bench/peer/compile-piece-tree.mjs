// Read exact MIT Code-OSS Git blobs and transpile their actual static JS module
// closure. No npm install, browser, Electron, profile or workspace execution.
import fs from 'node:fs';
import path from 'node:path';
import {execFileSync} from 'node:child_process';
import {createRequire} from 'node:module';
import {createHash} from 'node:crypto';
const require=createRequire(import.meta.url);
const [repo,typescript,out]=process.argv.slice(2);
if(!repo||!typescript||!out||process.argv.length!==5) throw Error('usage: compile-piece-tree.mjs REFERENCE_GIT_DIR TRUSTED_TYPESCRIPT_JS NEW_OUTPUT_DIR');
const ts=require(path.resolve(typescript));
const revision='37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d';
fs.mkdirSync(out,{mode:0o700});
fs.writeFileSync(path.join(out,'package.json'),'{"type":"module"}\n');
const wanted=['src/vs/editor/common/model/pieceTreeTextBuffer/pieceTreeTextBufferBuilder.ts'];
const seen=new Map();
let source_bytes=0;
const external=new Set();
while(wanted.length){
 const name=wanted.shift();
 if(seen.has(name)) continue;
 if(seen.size>=256||!name.startsWith('src/vs/')||!name.endsWith('.ts')) throw Error('unsupported dependency path/limit '+name);
 const source=execFileSync('git',['-C',repo,'show',revision+':'+name],{maxBuffer:2*1024*1024});
 source_bytes+=source.length;
 if(source_bytes>8*1024*1024) throw Error('source budget');
 seen.set(name,createHash('sha256').update(source).digest('hex'));
 const got=ts.transpileModule(source.toString('utf8'),{
  fileName:name,reportDiagnostics:true,
  compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ESNext,experimentalDecorators:true,importHelpers:false,verbatimModuleSyntax:false}
 });
 if(got.diagnostics?.some(d=>d.category===ts.DiagnosticCategory.Error))throw Error('transpile error '+name+' '+JSON.stringify(got.diagnostics.map(x=>x.code)));
 const js=got.outputText;
 const emitted=name.replace(/\.ts$/,'.js');
 const dest=path.join(out,emitted);
 fs.mkdirSync(path.dirname(dest),{recursive:true});fs.writeFileSync(dest,js);
 const ast=ts.createSourceFile(emitted,js,ts.ScriptTarget.ESNext,true,ts.ScriptKind.JS);
 for(const n of ast.statements){
  if((ts.isImportDeclaration(n)||ts.isExportDeclaration(n))&&n.moduleSpecifier&&ts.isStringLiteral(n.moduleSpecifier)){
   const spec=n.moduleSpecifier.text;
   if(spec.startsWith('.'))wanted.push(path.posix.normalize(path.posix.join(path.posix.dirname(name),spec)).replace(/\.js$/,'.ts'));
   else external.add(spec);
  }
 }
 // This bounded comparator's closure must have no dynamically imported code.
 const visit=n=>{
  if(ts.isCallExpression(n)&&n.expression.kind===ts.SyntaxKind.ImportKeyword) throw Error('dynamic import requires review: '+name);
  ts.forEachChild(n,visit);
 };
 visit(ast);
}
if(external.size)throw Error('external static dependencies require separate review: '+[...external].join(','));
const manifest={revision,typescript:ts.version,node:process.version,modules:seen.size,source_bytes,external_static_imports:[],blob_sha256:Object.fromEntries([...seen].sort())};
fs.writeFileSync(path.join(out,'closure.json'),JSON.stringify(manifest,null,2)+'\n');
console.log(JSON.stringify({revision,typescript:ts.version,modules:seen.size,source_bytes}));
