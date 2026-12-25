// Development-only, static inventory. Never loads code from the inspected project.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { createRequire } from 'node:module';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

export const PIN = '37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d';
export const TREE = 'e0f755e2aee336196145225f756bd031fcbe97b7';
const require = createRequire(import.meta.url);
const kinds = ['command', 'keybinding', 'menuItem', 'view', 'viewContainer', 'setting'];
const cmp = (a,b) => a < b ? -1 : a > b ? 1 : 0;
const pinnedBlob = (b) => crypto.createHash('sha1').update('blob '+b.length+'\0').update(b).digest('hex');
export function included(p) {
  return /^extensions\/[^/]+\/package\.json$/.test(p) ||
    (/^src\/vs\/(?:workbench|platform|editor)\//.test(p) && p.endsWith('.ts') &&
    !p.endsWith('.d.ts') && !/\.(?:test|spec)\.ts$/.test(p) &&
    !/(?:^|\/)(?:test|tests|fixtures|testUtils|node_modules)(?:\/|$)/.test(p));
}
export function loadTS(input) {
  if (!input || !path.isAbsolute(input)) throw Error('--typescript must point to the trusted absolute compiler JS file (6.0.3)');
  const ts = require(input);
  if (ts.version !== '6.0.3') throw Error('requires TypeScript 6.0.3, saw '+ts.version);
  return ts;
}
export function scan(ts, filename, source, unhandled) {
  const json = filename.endsWith('.json');
  const sf = json ? ts.parseJsonText(filename,source) : ts.createSourceFile(filename,source,ts.ScriptTarget.Latest,false,ts.ScriptKind.TS);
  if (sf.parseDiagnostics?.length) throw Error('parse error '+filename+': '+ts.flattenDiagnosticMessageText(sf.parseDiagnostics[0].messageText,' '));
  const rows=[];
  const literal=n=>n&&(ts.isStringLiteral(n)||ts.isNoSubstitutionTemplateLiteral(n)) ? n.text : null;
  const unwrap=n=> {
    while(n && (ts.isParenthesizedExpression(n)||ts.isAsExpression(n)||ts.isSatisfiesExpression(n)||ts.isTypeAssertionExpression(n)))n=n.expression;
    return n;
  };
  const name=n=>!n?null:ts.isIdentifier(n)||ts.isStringLiteral(n)?n.text:ts.isComputedPropertyName(n)?literal(n.expression):null;
  const ob=n=>n&&ts.isObjectLiteralExpression(unwrap(n))?unwrap(n):null;
  // A later spread or computed key can override an apparently literal property.
  const field=(o,k)=>{
    o=ob(o);if(!o)return undefined;
    let found;
    for(const p of o.properties){
      if(ts.isSpreadAssignment(p)||name(p.name)===null)found=undefined;
      else if(name(p.name)===k)found=ts.isPropertyAssignment(p)?p.initializer:p;
    }
    return found;
  };
  const keys=n=>{const o=ob(n);return o?Array.from(o.properties):[]};
  const fields=(n,k)=>!!ob(n)?.properties.some(p=>name(p.name)===k);
  const short=n=>n?.getText(sf).replace(/\s+/g,' ').slice(0,140);
  const loc=n=>{const z=sf.getLineAndCharacterOfPosition(n.getStart(sf));return [z.line+1,z.character+1]};
  const missing=(kind,n,via,reason)=>{const [line,column]=loc(n);rows.push({kind,identification:'unresolved',id:null,via,line,column,reason})};
  const add=(kind,id,site,via,why='nonliteral ID',detail)=>{
    const candidate=typeof id==='string'?id:literal(unwrap(id));
    if(candidate===null||candidate===undefined||!candidate||candidate.length>1024){missing(kind,site,via,why);return}
    const [line,column]=loc(site);const row={kind,identification:'literal',id:candidate,via,line,column};if(detail)row.detail=detail;rows.push(row);
  };
  const array=(n,each,other)=>{n=unwrap(n);if(n&&ts.isArrayLiteralExpression(n)){for(const e of n.elements){if(ts.isSpreadElement(e))other(e);else each(e)}}else if(n)other(n)};
  const oneOrArray=(n,each,other)=>{if(!n)return;if(ts.isArrayLiteralExpression(unwrap(n)))array(n,each,other);else if(ob(n))each(n);else other(n)};
  const config=(node,via)=>{
    const o=ob(node);if(!o){missing('setting',node,via,'computed configuration');return}
    const properties=field(o,'properties');
    if(properties){
      if(!ob(properties))missing('setting',properties,via,'computed setting properties');
      else for(const p of keys(properties)){
        const k=name(p.name);
        if(k===null)missing('setting',p,via,'computed name or spread');
        else add('setting',k,p,via);
      }
    }
    if(!properties&&fields(o,'properties'))missing('setting',o,via,'properties overridden or computed');
    const all=field(o,'allOf');
    if(all)array(all,n=>config(n,via),n=>missing('setting',n,via,'computed allOf'));
    for(const p of keys(o))if(ts.isSpreadAssignment(p))missing('setting',p,via,'spread configuration may contribute settings');
  };
  if(json){
    const root=sf.statements[0]?.expression, c=field(root,'contributes');
    if(!c)return rows;
    array(field(c,'commands'), x=>add('command',field(x,'command'),x,'contributes.commands'),x=>missing('command',x,'contributes.commands','not an array'));
    oneOrArray(field(c,'keybindings'), x=>add('keybinding',field(x,'command'),x,'contributes.keybindings','nonliteral command',{
      key:literal(field(x,'key')),mac:literal(field(x,'mac')),linux:literal(field(x,'linux')),win:literal(field(x,'win')),when:literal(field(x,'when'))}),
      x=>missing('keybinding',x,'contributes.keybindings','not an array'));
    for(const [section,kind,prop] of [['menus','menuItem','command'],['views','view','id'],['viewsContainers','viewContainer','id']]){
      for(const p of keys(field(c,section))){
        const context=name(p.name), via='contributes.'+section;
        if(!ts.isPropertyAssignment(p)){missing(kind,p,via,'computed location');continue}
        array(p.initializer,x=>{
          const sub=section==='menus'?field(x,'submenu'):undefined;
          add(kind,field(x,prop)??sub,x,via,'nonliteral contribution identity',{context,targetType:sub?'submenu':prop,when:literal(field(x,'when'))});
        },x=>missing(kind,x,via,'not an array'));
      }
    }
    oneOrArray(field(c,'configuration'),x=>config(x,'contributes.configuration'),x=>missing('setting',x,'contributes.configuration','computed configuration'));
    return rows;
  }
  // No type checker/global evaluation: do not infer IDs from imports, mutable
  // symbols, runtime factories, or computed expressions. Record recognized holes.
  const action=(arg,site,via)=>{
    if(!arg||!ts.isClassExpression(arg)){missing('command',site,via,'named/imported/factory action');return}
    const ctor=arg.members.find(ts.isConstructorDeclaration);
    const supers=(ctor?.body?.statements??[]).filter(ts.isExpressionStatement).map(s=>s.expression)
      .filter(e=>ts.isCallExpression(e)&&e.expression.kind===ts.SyntaxKind.SuperKeyword);
    const d=supers.length===1?ob(supers[0].arguments[0]):null;
    if(!d){missing('command',site,via,'no direct literal super descriptor');return}
    const id=field(d,'id');
    add('command',id,d,via);
    if(fields(d,'keybinding'))oneOrArray(field(d,'keybinding'),kb=>add('keybinding',id,kb,via+'.keybinding','nonliteral command',{
      primary:short(field(kb,'primary'))??null,when:short(field(kb,'when'))??null}),
      kb=>missing('keybinding',kb,via+'.keybinding','computed keybinding descriptor'));
    if(fields(d,'menu'))oneOrArray(field(d,'menu'),m=>add('menuItem',id,m,via+'.menu','nonliteral command',{context:short(field(m,'id'))??null}),
      m=>missing('menuItem',m,via+'.menu','computed menu descriptor'));
  };
  const menu=(ctx,d,via)=>{
    if(!d)return;
    const c=field(d,'command'), sub=field(d,'submenu');
    add('menuItem',field(c,'id')??sub,d,via,'nonliteral menu target',{context:short(ctx)??null,targetType:sub?'submenu':'command'});
  };
  const walk=n=>{
    if(ts.isCallExpression(n)){
      const e=n.expression, method=ts.isPropertyAccessExpression(e)?e.name.text:undefined;
      const sym=ts.isIdentifier(e)?e.text:null;
      const receiver=method&&ts.isIdentifier(e.expression)?e.expression.text:null;
      const [a,b]=n.arguments;
      if(sym==='registerAction2')action(a,n,sym);
      else if(sym==='registerEditorAction')action(a,n,sym);
      else if(receiver==='CommandsRegistry'&&method==='registerCommand')add('command',ob(a)?field(a,'id'):a,n,receiver+'.'+method);
      else if(receiver==='CommandsRegistry'&&method==='registerCommandAlias')add('command',a,n,receiver+'.'+method,'nonliteral alias',{aliasOf:literal(b)});
      else if(receiver==='KeybindingsRegistry'&&(method==='registerCommandAndKeybindingRule'||method==='registerKeybindingRule')){
        const id=field(a,'id'), via=receiver+'.'+method;
        if(method==='registerCommandAndKeybindingRule')add('command',id,n,via);
        add('keybinding',id,n,via,'nonliteral command',{primary:short(field(a,'primary'))??null,when:short(field(a,'when'))??null});
      }else if(receiver==='MenuRegistry'&&method==='appendMenuItem')menu(a,b,receiver+'.'+method);
      else if(receiver==='MenuRegistry'&&method==='appendMenuItems')array(a,x=>menu(field(x,'id'),field(x,'item')??x,receiver+'.'+method),x=>missing('menuItem',x,receiver+'.'+method,'computed menu list'));
      else if(method==='registerViews')array(a,x=>add('view',field(x,'id'),x,'*.registerViews'),x=>missing('view',x,'*.registerViews','computed view list'));
      else if(method==='registerViewContainer')add('viewContainer',field(a,'id'),n,'*.registerViewContainer');
      else if(method==='registerConfiguration'&&a)config(a,'*.registerConfiguration');
      else if(method==='registerConfigurations')array(a,x=>config(x,'*.registerConfigurations'),x=>missing('setting',x,'*.registerConfigurations','computed configuration list'));
      else if(unhandled){const token=method??sym;if(token&&/^(?:register|append|add).*(?:Command|Action|View|Menu|Keybinding|Configuration)/i.test(token)){const [line,column]=loc(n);unhandled.push({name:token,line,column})}}
    }
    ts.forEachChild(n,walk);
  };
  walk(sf);return rows;
}
// Validate every listed tree object bottom-up. A truncated or edited manifest
// cannot pass by retaining just the upstream SHA in its JSON header.
export function verifyTree(manifest, expected=TREE){
 if(manifest.truncated!==false||manifest.sha!==expected||!Array.isArray(manifest.tree))throw Error('wrong or truncated tree');
 const groups=new Map([['',[]]]), byPath=new Map(), validModes={tree:['040000'],blob:['100644','100755','120000'],commit:['160000']};
 for(const e of manifest.tree){
  if(typeof e.path!=='string'||e.path.split('/').some(s=>!s||s==='.'||s==='..'||s.includes('\0'))||byPath.has(e.path)||!validModes[e.type]?.includes(e.mode)||!/^[a-f0-9]{40}$/.test(e.sha))throw Error('invalid or duplicate source tree entry');
  const split=e.path.lastIndexOf('/'), parent=e.path.slice(0,Math.max(0,split)), name=e.path.slice(split+1);
  byPath.set(e.path,e);
  if(!groups.has(parent))groups.set(parent,[]);
  groups.get(parent).push([Buffer.from(name+(e.type==='tree'?'/':'')),Buffer.from(e.mode.replace(/^0/,'')+' '+name+'\0'),Buffer.from(e.sha,'hex')]);
  if(e.type==='tree'&&!groups.has(e.path))groups.set(e.path,[]);
 }
 for(const [p,items] of groups){
  const want=p?byPath.get(p):null;
  if(p&&want?.type!=='tree')throw Error('missing tree parent: '+p);
  const content=Buffer.concat(items.sort((a,b)=>Buffer.compare(a[0],b[0])).flatMap(x=>x.slice(1)));
  const actual=crypto.createHash('sha1').update('tree '+content.length+'\0').update(content).digest('hex');
  if(actual!==(p?want.sha:expected))throw Error('Git tree identity mismatch: '+(p||'/'));
 }
}
const modes=new Set(['100644','100755']);
const env={...process.env,GIT_OPTIONAL_LOCKS:'0',GIT_NO_REPLACE_OBJECTS:'1',GIT_TERMINAL_PROMPT:'0',GIT_NO_LAZY_FETCH:'1'};
function git(repo,args,input,max=32*1024*1024){return execFileSync('git',['--no-pager','-C',repo,...args],{input,maxBuffer:max,env,stdio:['pipe','pipe','pipe']})}
export function sourceInputs(args, targetPin=PIN, targetTree=TREE){
 if(args.git){
   if(args.root||args.tree)throw Error('choose --git or --root plus --tree');
   if(git(args.git,['rev-parse',targetPin+'^{tree}']).toString().trim()!==targetTree)throw Error('wrong Git tree');
   const raw=git(args.git,['ls-tree','-r','-z','--full-tree',targetPin,'--','src/vs','extensions']);
   const records=raw.toString().split('\0').filter(Boolean).map(x=>{const at=x.indexOf('\t'),[mode,type,sha]=x.slice(0,at).split(' ');return {path:x.slice(at+1),mode,type,sha}}).filter(x=>modes.has(x.mode)&&x.type==='blob'&&included(x.path));
   records.sort((a,b)=>cmp(a.path,b.path));
   return function*(){for(let i=0;i<records.length;i+=40){
     const batch=records.slice(i,i+40), b=git(args.git,['cat-file','--batch'],batch.map(x=>x.sha).join('\n')+'\n');let at=0;
     for(const entry of batch){
       const end=b.indexOf(10,at);if(end<0)throw Error('truncated object header');
       const [sha,type,size]=b.subarray(at,end).toString().split(' '),len=Number(size);
       if(sha!==entry.sha||type!=='blob'||!Number.isSafeInteger(len)||len<0||len>12e6)throw Error('unexpected object: '+entry.path);
       const d=b.subarray(end+1,end+1+len);at=end+1+len;
       if(b[at++]!==10||pinnedBlob(d)!==entry.sha)throw Error('blob mismatch '+entry.path);
       yield [entry.path,entry.sha,d];
     }
     if(at!==b.length)throw Error('unexpected extra objects');
   }};
 }
 if(!args.tree||!args.root)throw Error('supply --git or --root and official --tree manifest');
 const manifest=JSON.parse(fs.readFileSync(args.tree));
 verifyTree(manifest,targetTree);
 const entries=manifest.tree.filter(x=>x.type==='blob'&&modes.has(x.mode)&&included(x.path)).sort((a,b)=>cmp(a.path,b.path));
 if(!entries.length)throw Error('empty matching manifest');
 return function*(){for(const e of entries){
   if(e.path.split('/').some(x=>x==='.'||x==='..'||!x))throw Error('invalid path');
   const d=fs.readFileSync(path.join(args.root,e.path));if(d.length!==e.size||pinnedBlob(d)!==e.sha)throw Error('blob mismatch '+e.path);
   yield [e.path,e.sha,d];
 }};
}
export function run(ts,inputs){
 const byKind=Object.fromEntries(kinds.map(k=>[k,{literalSites:0,unresolvedSites:0,uniqueLiteralIds:0}]));
 const ids=Object.fromEntries(kinds.map(k=>[k,new Set()]));const files=[],buckets=new Map(),unhandledApi=new Map(),hash=crypto.createHash('sha256');
 let scanned=0,byteCount=0;
 for(const [p,sha,b] of inputs()){
   scanned++;byteCount+=b.length;hash.update(p+'\0'+sha+'\n');
   const unresolvedForms=[],sites=scan(ts,p,b.toString('utf8'),unresolvedForms);
   for(const h of unresolvedForms){const u=unhandledApi.get(h.name)??{occurrences:0,examples:[]};u.occurrences++;if(u.examples.length<3)u.examples.push({path:p,blob:sha,line:h.line,column:h.column});unhandledApi.set(h.name,u)}
   const bucket=p.startsWith('extensions/')?p.split('/').slice(0,2).join('/'):p.split('/').slice(2,p.startsWith('src/vs/workbench/contrib/')||p.startsWith('src/vs/workbench/services/')?5:4).join('/');
   const s=buckets.get(bucket)??{files:0,literalSites:0,unresolvedSites:0};s.files++;for(const site of sites)s[site.identification==='literal'?'literalSites':'unresolvedSites']++;buckets.set(bucket,s);
   for(const s of sites){if(s.identification==='literal'){byKind[s.kind].literalSites++;ids[s.kind].add(s.id)}else byKind[s.kind].unresolvedSites++}
   if(sites.length) files.push({path:p,blob:sha,sites});
 }
 for(const k of kinds)byKind[k].uniqueLiteralIds=ids[k].size;
 return {schema:1,pin:PIN,tree:TREE,parser:'typescript '+ts.version,scanned,byteCount,scanSetSha256:hash.digest('hex'),byKind,unclassifiedApiCandidates:Object.fromEntries([...unhandledApi].sort((a,b)=>cmp(a[0],b[0]))),sourceAreas:Object.fromEntries([...buckets].sort((a,b)=>cmp(a[0],b[0]))),files};
}
if(process.argv[1]&&path.resolve(process.argv[1])===fileURLToPath(import.meta.url)){
 try{
   const args={};for(let i=2;i<process.argv.length;i+=2){const key=process.argv[i].slice(2),value=process.argv[i+1];if(!['git','root','tree','typescript','out'].includes(key)||!value||args[key])throw Error('invalid argument');args[key]=value}
   const report=run(loadTS(args.typescript),sourceInputs(args));const out=JSON.stringify(report)+'\n';
   if(args.out)fs.writeFileSync(args.out,out,{flag:'wx'});else process.stdout.write(out);
 }catch(e){console.error(e.message);process.exitCode=1}
}

