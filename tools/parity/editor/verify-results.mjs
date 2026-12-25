// Deliberately never runs a candidate executable or accepts "not supported" as a pass.
import fs from 'node:fs';import path from 'node:path';import {isDeepStrictEqual} from 'node:util';import {fileURLToPath} from 'node:url';
const here=path.dirname(fileURLToPath(import.meta.url));const expected=JSON.parse(fs.readFileSync(path.join(here,'fixtures/line-commands.json'),'utf8'));
function verify(data){
 if(data.schema!==1||data.upstream!==expected.upstream||!Array.isArray(data.results))throw Error('schema, pin or missing result list');
 const ids=new Set();const map=new Map(expected.cases.map(x=>[x.id,x]));for(const x of data.results){
  if(!x||!map.has(x.id)||ids.has(x.id))throw Error('unexpected or duplicate id: '+x?.id);ids.add(x.id);const e=map.get(x.id);
  if(x.executed!==true)throw Error(x.id+': not executed');if(x.command!==e.command)throw Error(x.id+': wrong command');
  if(x.text!==e.expectedText)throw Error(x.id+': different output bytes');
  if(e.expectedSelections!==null&&!isDeepStrictEqual(x.selections,e.expectedSelections))throw Error(x.id+': wrong UTF-16 positions/direction/primary cursor');
 }
 if(ids.size!==map.size)throw Error('missing '+(map.size-ids.size)+' cases');
}
if(process.argv[2]==='--self-test'){
 const make=()=>({schema:1,upstream:expected.upstream,results:expected.cases.map(e=>({id:e.id,executed:true,command:e.command,text:e.expectedText,selections:e.expectedSelections}))});verify(make());
 const bad=[g=>g.results.pop(),g=>g.results.push(g.results[0]),g=>{g.results[0].text+='x'},g=>{g.results[0].selections=[]},g=>{g.results[0].executed=false},g=>{g.results[0].command='not-executed'},g=>{g.upstream='wrong'}];
 for(const change of bad){const g=make();change(g);let rejected=false;try{verify(g)}catch{rejected=true}if(!rejected)throw Error('invalid candidate passed');}
 console.log('Verifier self-test passed: 1 schema control + 7 rejected controls, not Fe Code evidence');
}else if(process.argv.length===3){verify(JSON.parse(fs.readFileSync(process.argv[2],'utf8')));console.log('Matched '+expected.cases.length+' recorded outputs; inspect candidate driver provenance separately.');}
else{console.error('Usage: node verify-results.mjs <native-results.json> | --self-test');process.exitCode=2;}

