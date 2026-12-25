import test from 'node:test';
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import {loadTS,scan,included,run,verifyTree,PIN,TREE} from './inventory.mjs';
import {review} from './review.mjs';
const ts=loadTS(process.env.FE_AUDIT_TYPESCRIPT);
const rs=s=>scan(ts,'src/vs/workbench/example.ts',s);
const manifest=s=>scan(ts,'extensions/fixture/package.json',s);
const id=(rows,kind)=>rows.filter(x=>x.kind===kind).map(x=>x.id);
test('syntactic calls only, never comments or arbitrary receiver',()=>{
const rows=rs("// CommandsRegistry.registerCommand('fake')\nconst x=\"CommandsRegistry.registerCommand('alsoFake')\";\nother.registerCommand('wrong'); CommandsRegistry.registerCommand('actual', f);");
assert.deepEqual(id(rows,'command'),['actual']);assert.equal(rows[0].line,3);
});
test('literal inline Action2 and keybinding/menu feature occurrences',()=>{
 const rows=rs("registerAction2(class extends Action2 {constructor(){super({id:'aa',keybinding:{primary:KeyCode.F1},menu:[{id:MenuId.CommandPalette},{id:MenuId.MenubarViewMenu}]})}})");
 assert.deepEqual(id(rows,'command'),['aa']);assert.deepEqual(id(rows,'keybinding'),['aa']);assert.deepEqual(id(rows,'menuItem'),['aa','aa']);
 assert.equal(rows[1].detail.primary,'KeyCode.F1');assert.equal(rows[2].detail.context,'MenuId.CommandPalette');
});
test('named and conditional factory actions remain unresolved',()=>{
 const r=rs("registerAction2(MyImportedAction); registerAction2(makeAction(id)); registerAction2(class extends Action2{constructor(){super(d)}});");
 assert.deepEqual(id(r,'command'),[null,null,null]);assert.ok(r.every(x=>x.identification==='unresolved'));
});
test('spread/computed override cannot claim an overwritten literal ID',()=>{
 const r=rs("CommandsRegistry.registerCommand({id:'stale',...args});CommandsRegistry.registerCommand({...args,id:'real'});CommandsRegistry.registerCommand({id:'maybe',[dyn]:z});");
 assert.deepEqual(id(r,'command'),[null,'real',null]);
});
test('keybindings and menus keep identity separate from context',()=>{
 const r=rs("KeybindingsRegistry.registerCommandAndKeybindingRule({id:'one',when:foo});MenuRegistry.appendMenuItem(MenuId.S, {command:{id:'one'}});MenuRegistry.appendMenuItems(items);CommandsRegistry.registerCommandAlias('old','one');");
 assert.deepEqual(id(r,'command'),['one','old']);assert.deepEqual(id(r,'menuItem'),['one',null]);assert.equal(r.at(-1).detail.aliasOf,'one');
});
test('setting registry extracts only setting keys and allows nested schema properties',()=>{
 const r=rs("configurationRegistry.registerConfiguration({properties:{'a.b':{properties:{nested:{}}}, [other]:{}, ...extra},allOf:[{properties:{'z.z':{}}}]});");
 assert.deepEqual(id(r,'setting'),['a.b',null,null,'z.z']);
});
test('view arrays, container declarations and dynamic descriptors',()=>{
 const r=rs("views.registerViews([{id:'v'},...generated],container);views.registerViewContainer({id:'c'},loc);views.registerViews(many,c);");
 assert.deepEqual(id(r,'view'),['v',null,null]);assert.deepEqual(id(r,'viewContainer'),['c']);
});
test('upstream manifest JSONC/conditional static declarations',()=>{
 const r=manifest('{"contributes":{ /* comment */ "commands":[{"command":"extension.foo"}],"menus":{"editor/title":[{"command":"extension.foo","when":"a"},{"submenu":"sub"}]},"views":{"explorer":[{"id":"v"}]},"viewsContainers":{"activitybar":[{"id":"c"}]},"keybindings":{"command":"extension.foo","key":"ctrl+p","mac":"cmd+p"},"configuration":[{"properties":{"ext.a":{"type":"string"}}}],}}');
 assert.deepEqual(id(r,'command'),['extension.foo']);assert.deepEqual(id(r,'menuItem'),['extension.foo','sub']);assert.equal(r.find(x=>x.kind==='keybinding').detail.mac,'cmd+p');assert.deepEqual(id(r,'view'),['v']);assert.deepEqual(id(r,'viewContainer'),['c']);assert.deepEqual(id(r,'setting'),['ext.a']);
});
test('invalid documents fail, and test declarations are excluded from source scope',()=>{
 assert.throws(()=>rs('const x = {'));assert.throws(()=>manifest('{"a":{'));assert.equal(included('src/vs/editor/test/fake.ts'),false);assert.equal(included('extensions/demo/test/package.json'),false);assert.equal(included('src/vs/workbench/a.test.ts'),false);assert.equal(included('extensions/a/package.json'),true);
});
test('literal count is distinct per kind, repeated sites kept, scan is deterministic',()=>{
 const b=Buffer.from("CommandsRegistry.registerCommand('A');CommandsRegistry.registerCommand('A');CommandsRegistry.registerCommand(dyn);");
 const gen=function*(){yield ['src/vs/workbench/a.ts','abc',b]};
 const r=run(ts,gen);assert.deepEqual(r,run(ts,gen));assert.deepEqual(r.byKind.command,{literalSites:2,unresolvedSites:1,uniqueLiteralIds:1});assert.equal(r.files[0].sites.length,3);
});
const empty='4b825dc642cb6eb9a060e54bf8d69288fbee4904';
test('full Git tree reconstructed, header alone and duplicate paths cannot pass',()=>{
 const blob=crypto.createHash('sha1').update('blob 1\0x').digest('hex');
 const entry={path:'f',mode:'100644',type:'blob',sha:blob,size:1};
 const buf=Buffer.concat([Buffer.from('100644 f\0'),Buffer.from(blob,'hex')]);
 const root=crypto.createHash('sha1').update('tree '+buf.length+'\0').update(buf).digest('hex');
 verifyTree({sha:root,truncated:false,tree:[entry]},root);verifyTree({sha:empty,truncated:false,tree:[]},empty);
 assert.throws(()=>verifyTree({sha:root,truncated:true,tree:[entry]},root));
 assert.throws(()=>verifyTree({sha:root,truncated:false,tree:[]},root));
 assert.throws(()=>verifyTree({sha:root,truncated:false,tree:[entry,entry]},root));
});
const sha='a'.repeat(40);
const src={kind:'command',id:'x',line:10,via:'registerAction2',path:'src/vs/workbench/x.ts',blob:sha};
const inv={schema:1,pin:PIN,tree:TREE,files:[{path:src.path,blob:sha,sites:[{...src,identification:'literal'}]}]};
const item={source:src,caseId:'x',status:'partial',acceptance:'input and expected result',assessment:'partial',feRef:'165d9a2'};
test('review is a checked case ledger; an ID never proves behavior',()=>{
 assert.deepEqual(review(inv,{schema:1,pin:PIN,cases:[item]}).counts,{partial:1});
 for(const c of [{...item,source:{...src,line:11}},{...item,source:{...src,blob:'b'.repeat(40)}},{...item,status:'matched-case'}]){
  assert.throws(()=>review(inv,{schema:1,pin:PIN,cases:[c]}));
 }
 assert.throws(()=>review(inv,{schema:1,pin:PIN,cases:[item,item]}));
 assert.doesNotThrow(()=>review(inv,{schema:1,pin:PIN,cases:[{...item,status:'matched-case',feRef:sha,evidence:{fe:'case-on-fe',upstream:'case-on-upstream',comparison:'manual-review'}}]}));
});

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {execFileSync} from 'node:child_process';
import {sourceInputs} from './inventory.mjs';
test('unclassified candidate registrars are surfaced but never counted as verified registrations',()=>{
 const a=[];const rows=scan(ts,'src/vs/workbench/x.ts',"api.registerCustomCommand('looks-static');",a);
 assert.deepEqual(rows,[]);assert.deepEqual(a.map(x=>x.name),['registerCustomCommand']);
});
test('Git input reads pinned bytes, not dirty working copy, and rejects wrong root',()=>{
 const d=fs.mkdtempSync(path.join(os.tmpdir(),'fe-oss-scan-fixture-'));
 try{
 const g=(...a)=>execFileSync('git',['-c','user.name=Fixture','-c','user.email=fixture@example.invalid','-c','commit.gpgsign=false','-c','core.hooksPath=/dev/null','-C',d,...a],{encoding:'utf8'}).trim();
 g('init','-q');const sub=path.join(d,'src/vs/workbench');fs.mkdirSync(sub,{recursive:true});const f=path.join(sub,'f.ts');fs.writeFileSync(f,"CommandsRegistry.registerCommand('pinned');");g('add','.');g('commit','-qm','fixture');
 const pin=g('rev-parse','HEAD'),tree=g('rev-parse','HEAD^{tree}');
 fs.writeFileSync(f,"CommandsRegistry.registerCommand('dirty');");fs.writeFileSync(path.join(sub,'untracked.ts'),'bad');
 const r=run(ts,sourceInputs({git:d},pin,tree));assert.equal(r.scanned,1);assert.deepEqual(id(r.files[0].sites,'command'),['pinned']);
 assert.throws(()=>sourceInputs({git:d},pin,'f'.repeat(40)));
 }finally{fs.rmSync(d,{recursive:true,force:true})}
});
