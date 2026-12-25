// Generate a version-pinned editor behavior corpus; instructions in README.
import fs from 'node:fs';
import path from 'node:path';
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {stripTypeScriptTypes} from 'node:module';
import {fileURLToPath} from 'node:url';
const here=path.dirname(fileURLToPath(import.meta.url));
const upstream='37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d';
const hashes={'linesOperations.ts':'10f37829eb48e2873cb51e29bd1e2692f26d9e04096668d4206c352547c10ae3','linesOperations.test.ts':'b1b323600aaf0faa9b145494209fb2acc6fc9fce2cf7ffe617f5c41bf8ea63f1'};
const src=Object.fromEntries(Object.entries(hashes).map(([name,sha])=>{const b=fs.readFileSync(path.join(here,'reference',name));assert.equal(createHash('sha256').update(b).digest('hex'),sha,'upstream bytes: '+name);return [name,b.toString('utf8')]}));
const cmp=(a,b)=>a.lineNumber-b.lineNumber||a.column-b.column;
class Position{constructor(lineNumber,column){Object.assign(this,{lineNumber,column})}}
class Range{
 constructor(a,b,c,d){let p=new Position(a,b),q=new Position(c,d);if(cmp(p,q)>0)[p,q]=[q,p];Object.assign(this,{startLineNumber:p.lineNumber,startColumn:p.column,endLineNumber:q.lineNumber,endColumn:q.column})}
 getStartPosition(){return new Position(this.startLineNumber,this.startColumn)}
 getEndPosition(){return new Position(this.endLineNumber,this.endColumn)}
 isEmpty(){return this.startLineNumber===this.endLineNumber&&this.startColumn===this.endColumn}
 isSingleLine(){return this.startLineNumber===this.endLineNumber}
 setEndPosition(l,c){return new Range(this.startLineNumber,this.startColumn,l,c)}
 static compareRangesUsingStarts(a,b){return cmp(a.getStartPosition(),b.getStartPosition())||cmp(a.getEndPosition(),b.getEndPosition())}
 static intersectRanges(a,b){return cmp(a.getEndPosition(),b.getStartPosition())<0||cmp(b.getEndPosition(),a.getStartPosition())<0?null:true}
}
class Selection extends Range{
 constructor(a,b,c,d){super(a,b,c,d);Object.assign(this,{selectionStartLineNumber:a,selectionStartColumn:b,positionLineNumber:c,positionColumn:d})}
 equalsSelection(s){return this.pack().every((n,i)=>n===s.pack()[i])}
 pack(){return [this.selectionStartLineNumber,this.selectionStartColumn,this.positionLineNumber,this.positionColumn]}
 toString(){return JSON.stringify(this.pack())}
}
const commandIDs={ReverseLinesAction:'editor.action.reverseLines',DeleteDuplicateLinesAction:'editor.action.removeDuplicateLines',JoinLinesAction:'editor.action.joinLines'};
const classes={};
for (const [name,id] of Object.entries(commandIDs)){
 const text=src['linesOperations.ts'];const first=text.indexOf('export class '+name+' ');assert(first>=0);const end=text.indexOf('\n}',first)+2;assert(end>first);
 const body=stripTypeScriptTypes(text.slice(first,end).replace('export class ','class '));
 const C=new Function('EditorAction','EditorContextKeys','nls','KeyMod','KeyCode','KeybindingWeight','EditOperation','Range','Selection',body+';return '+name)(class{constructor({id}){this.id=id}},{},{localize2:(_k,v)=>v},{},{},{},{replace:(range,text)=>({range,text})},Range,Selection);
 classes[name]=C;assert.equal(new C().id,id);
}
let currentCase,upstreamTests=0;const corpus=[];
class ModelEditor{
 constructor(lines,eol='\n'){this.lines=[...lines];this.eol=eol;this.selections=[new Selection(1,1,1,1)];this.history=[];this.stops=0;this.explicit=true}
 hasModel(){return true} getModel(){return this}
 getLineCount(){return this.lines.length} getLineContent(n){return this.lines[n-1]}
 getLinesContent(){return this.lines.slice()} getLineLength(n){return this.getLineContent(n).length}
 getLineMaxColumn(n){return this.getLineLength(n)+1}
 getLineFirstNonWhitespaceColumn(n){const idx=this.getLineContent(n).search(/[^\t ]/);return idx<0?0:idx+1}
 getSelections(){return [...this.selections]} getSelection(){return this.selections[0]}
 setSelections(s){this.selections=[...s]} setSelection(s){this.setSelections([s])}
 setPosition(p){this.setSelection(new Selection(p.lineNumber,p.column,p.lineNumber,p.column))}
 getPosition(){const s=this.getSelection();return new Position(s.positionLineNumber,s.positionColumn)}
 pushUndoStop(){this.stops++}
 offset(n,c){const line=this.getLineContent(n);assert.notEqual(line,undefined);assert(Number.isInteger(c)&&c>=1&&c<=line.length+1,'invalid fixture column '+n+':'+c);return this.lines.slice(0,n-1).reduce((v,s)=>v+s.length+1,0)+c-1}
 getValueInRange(s){return this.lines.join('\n').slice(this.offset(s.startLineNumber,s.startColumn),this.offset(s.endLineNumber,s.endColumn))}
 executeEdits(_id,edits,selections){this.history.push([this.getLinesContent(),this.getSelections()]);let text=this.lines.join('\n');const ops=edits.map(({range:r,text:t})=>({a:this.offset(r.startLineNumber,r.startColumn),b:this.offset(r.endLineNumber,r.endColumn),t})).sort((x,y)=>y.a-x.a);let prior=text.length;for(const {a,b,t} of ops){assert(b<=prior,'overlap unsupported by this fixture adapter');text=text.slice(0,a)+t+text.slice(b);prior=a}this.lines=text.split('\n');this.explicit=selections!==undefined;if(this.explicit)this.setSelections(selections)}
 trigger(src,action,{text}){assert.equal(action,'type');const s=this.getSelection();assert.ok(s.isEmpty());const p=new Position(s.positionLineNumber,s.positionColumn+text.length);this.executeEdits('type',[{range:s,text}],[new Selection(p.lineNumber,p.column,p.lineNumber,p.column)])}
 runCommand(cmd){assert.equal(cmd,'undo');const [l,s]=this.history.pop();this.lines=l;this.selections=s}
}
function executeAction(action,ed){const b=ed.lines.join(ed.eol),s=ed.getSelections().map(x=>x.pack()),previous=ed.stops;ed.explicit=true;action.run(null,ed,undefined);const cs=ed.explicit?ed.getSelections().map(x=>x.pack()):null;corpus.push({id:'case-'+(corpus.length+1),name:currentCase,command:action.id,text:b,selections:s,eol:ed.eol,expectedText:ed.lines.join(ed.eol),expectedSelections:cs,explicitUndoStops:ed.stops-previous})}
const assertSelection=(ed,x)=>assert.deepEqual(ed.getSelections(),Array.isArray(x)?x:[x]);
const test=(label,fn)=>{currentCase=label;fn();upstreamTests++};
const suites=Object.keys(commandIDs);
for (const name of suites){const text=src['linesOperations.test.ts'];const start=text.indexOf("\tsuite('"+name+"',");assert(start>=0);const end=text.indexOf('\n\t});',start)+5;const suiteTS=text.slice(start,end);
 new Function('suite','test','withTestCodeEditor','executeAction','assert','assertSelection','Selection','Range','Position','CoreEditingCommands','Handler',...suites,stripTypeScriptTypes(suiteTS))((_n,fn)=>fn(),test,(ls,_opts,fn)=>fn(new ModelEditor(ls)),executeAction,assert,assertSelection,Selection,Range,Position,{Undo:'undo'},{Type:'type'},...suites.map(x=>classes[x]));
}
const origCount=corpus.length;
// Designed separately from upstream test inputs, using the same pinned action bodies.
const extras=[
 ['unicode caret with trailing EOL','ReverseLinesAction',['甲🦀','e\u0301t',''],[[1,4,1,4]]],
 ['backward range ending at column one','ReverseLinesAction',['a','螢🐈','xyz',''],[[3,1,1,1]]],
 ['nonadjacent bites with retained middle','ReverseLinesAction',['a','a💡','x','\tb','yz'],[[5,3,4,1],[2,4,1,1]]],
 ['space and tab not equal','DeleteDuplicateLinesAction',['a','a',' a','\ta','',''],[[1,1,6,1]]],
 ['combining sequence not normalized','DeleteDuplicateLinesAction',['é','e\u0301','é'],[[1,1,3,2]]],
 ['astral and visual indentation','JoinLinesAction',['🐈e\u0301','\t\t 世界',''],[[1,3,1,3]]],
 ['white-space-only interior lines','JoinLinesAction',['a  ',' \t','𐐨','z'],[[1,1,3,3]]]
];
for(const eol of ['\n','\r\n'])for(const [name,cmd,lines,sels] of extras){currentCase=name;const ed=new ModelEditor(lines,eol);ed.setSelections(sels.map(s=>new Selection(...s)));executeAction(new classes[cmd](),ed)}
const payload={schema:1,upstream,positionEncoding:'one-based [anchorLine,anchorUTF16Column,activeLine,activeUTF16Column]',model:'pinned upstream action bodies plus bounded fixture-model adapter; null selection means editor-delegated',upstreamTests,upstreamCommandInvocations:origCount,additionalCommandInvocations:corpus.length-origCount,cases:corpus};
if(process.argv.includes('--write'))fs.writeFileSync(path.join(here,'fixtures','line-commands.json'),JSON.stringify(payload,null,2)+'\n');
else assert.deepEqual(JSON.parse(fs.readFileSync(path.join(here,'fixtures','line-commands.json'),'utf8')),payload,'replay differs from committed expected data');
console.log(JSON.stringify({upstream,upstreamTests,upstreamCommandInvocations:origCount,extraCases:corpus.length-origCount,total:corpus.length}));

