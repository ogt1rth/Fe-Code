// Compile the three dependency-free Rust functions, apply their edit plans, and compare
// actual output bytes + directed UTF-16 positions to every versioned oracle case.
import fs from 'node:fs';import path from 'node:path';import os from 'node:os';import {spawnSync} from 'node:child_process';import {fileURLToPath} from 'node:url';
const here=path.dirname(fileURLToPath(import.meta.url));const q=JSON.stringify;
const fixtures=JSON.parse(fs.readFileSync(path.join(here,'fixtures/line-commands.json'))).cases;
const root=fs.mkdtempSync(path.join(os.tmpdir(),'fe-line-oracle-'));const f=path.join(root,'tests.rs'),exe=path.join(root,'test-binary');const pp=([a,b,c,d])=>'Selection{anchor:Position{line:'+a+',column:'+b+'},active:Position{line:'+c+',column:'+d+'}}';
const body=[
'#[path='+q(path.join(here,'line_actions.rs'))+'] mod editor; use editor::*; use std::borrow::Cow;',
'struct Document {lines: Vec<String>, eol: String}',
"impl Lines for Document {fn count(&self)->usize{self.lines.len()} fn content(&self,n:usize)->Option<Cow<'_,str>>{self.lines.get(n.checked_sub(1)?).map(|x|Cow::Borrowed(x.as_str()))} fn eol(&self)->&str{&self.eol}}",
'fn doc(s:&str,eol:&str)->Document{Document{lines:s.split(eol).map(str::to_owned).collect(),eol:eol.to_owned()}}',
'fn check(cmd:&str,before:&str,eol:&str,sels:&[Selection],after:&str,end:Option<&[Selection]>){let mut d=doc(before,eol);let plan=match cmd{"editor.action.reverseLines"=>{let x=reverse_lines(&d,sels,16*1024*1024).unwrap();ActionPlan{replacements:x.replacements,selections:Some(x.selections)}},"editor.action.removeDuplicateLines"=>delete_duplicate_lines(&d,sels,16*1024*1024).unwrap(),"editor.action.joinLines"=>join_lines(&d,sels,16*1024*1024).unwrap(),_=>panic!("invalid command")}; for edit in plan.replacements{let _=d.lines.splice(edit.first-1..edit.last,edit.text.split(eol).map(str::to_owned));}assert_eq!(d.lines.join(eol),after);assert_eq!(plan.selections.as_deref(),end);}',
...fixtures.map((x,i)=>'#[test] fn case_'+String(i+1).padStart(2,'0')+'(){check('+q(x.command)+','+q(x.text)+','+q(x.eol)+',&['+x.selections.map(pp)+'],'+q(x.expectedText)+','+(x.expectedSelections===null?'None':'Some(&['+x.expectedSelections.map(pp)+'])')+');}'),
'#[test] fn refuses_invalid_inputs_and_budget(){let d=doc("xyz\\nabc","\\n");let c=Selection{anchor:Position{line:1,column:1},active:Position{line:1,column:1}};assert_eq!(reverse_lines(&d,&[],1024),Err(Error::InvalidSelection));assert_eq!(reverse_lines(&d,&[c],2),Err(Error::BudgetExceeded));assert_eq!(delete_duplicate_lines(&d,&[c],2),Err(Error::BudgetExceeded));assert_eq!(join_lines(&d,&[c],2),Err(Error::BudgetExceeded));let bad=Selection{active:Position{line:3,column:9},..c};assert_eq!(reverse_lines(&d,&[bad],256),Err(Error::InvalidSelection));assert_eq!(join_lines(&d,&[bad],256),Err(Error::InvalidSelection));assert_eq!(delete_duplicate_lines(&d,&[bad],256),Err(Error::InvalidSelection));assert_eq!(reverse_lines(&d,&[c,c],256),Err(Error::OverlappingEdits));assert_eq!(d.lines.join("\\n"),"xyz\\nabc");}',
].join('\n');
const invoke=(cmd,args)=>{const r=spawnSync(cmd,args,{encoding:'utf8'});if(r.error)throw r.error;if(r.signal||r.status!==0)throw Error((r.stderr||'')+(r.stdout||'')+' '+cmd+' '+r.status+' '+r.signal);return r.stdout};
try {fs.writeFileSync(f,body);console.log(invoke(process.env.RUSTC||'rustc',['--version']).trim());invoke(process.env.RUSTC||'rustc',['--edition=2021','-Dwarnings','--test',f,'-o',exe]);console.log(invoke(exe,['--test-threads=1']));} finally{fs.rmSync(root,{force:true,recursive:true});}

