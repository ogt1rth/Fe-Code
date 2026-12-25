// Actual Code-OSS PieceTreeTextBuffer benchmark; no synthetic competitor.
import fs from 'node:fs';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
const [compiled,fixture,rowsText]=process.argv.slice(2);
const rows=Number(rowsText);
assert([4000,40000].includes(rows));
assert.equal(process.argv.length,5);
const at=name=>pathToFileURL(path.resolve(compiled,'src/vs/editor/common',name)).href;
const {PieceTreeTextBufferBuilder}=await import(at('model/pieceTreeTextBuffer/pieceTreeTextBufferBuilder.js'));
const {Range}=await import(at('core/range.js'));
const {DefaultEndOfLine}=await import(at('model.js'));
const source=fs.readFileSync(fixture,'utf8');
assert(Buffer.byteLength(source)<=3*1024*1024);
const lines=source.split(/\r\n|\r|\n/);
assert.equal(lines.length,rows);
const hash=createHash('sha256').update(source).digest('hex');
const long=rows/4;
const prefix=i=>`ROW_${String(i).padStart(6,'0')}_ λ🦀é tail`;
const picks=Array.from({length:1024},(_,i)=>{const row=(i*997+17)%rows;return row===long?row+1:row;});
const editRows=picks.slice(0,512);
const ranges=Array.from({length:256},(_,i)=>{const start=prefix(long).length+4*((i*997)%8000); return [start,start+64];});
const expectedRange=' λ🦀'.repeat(16);
function build(){
 const builder=new PieceTreeTextBufferBuilder();builder.acceptChunk(source);
 return builder.finish(false).create(DefaultEndOfLine.LF);
}
function snapshot(b){const s=b.createSnapshot(false);let part,full='';while((part=s.read())!==null)full+=part;return full;}
function measure(fn){const start=process.hrtime.bigint();const ret=fn();return [Number(process.hrtime.bigint()-start)/1000,ret];}
function trial(){
 const [build_us,pair]=measure(build); const b=pair.textBuffer;
 assert.equal(b.getLineCount(),rows);assert.equal(snapshot(b),source);
 const [line_us,texts]=measure(()=>picks.map(row=>b.getLineContent(row+1)));
 for(let i=0;i<picks.length;i++)assert.equal(texts[i],lines[picks[i]]);
 const [range_us,segments]=measure(()=>ranges.map(([s,e])=>b.getValueInRange(new Range(long+1,s+1,long+1,e+1))));
 for(const part of segments)assert.equal(part,expectedRange);
 const insert=row=>b.applyEdits([{range:new Range(row+1,1,row+1,1),text:'Δ🦀'}],false,true);
 const inverse=op=>{assert.equal(op.reverseEdits.length,1);b.applyEdits(op.reverseEdits,false,true);};
 let check=insert(editRows[0]);assert.equal(b.getLineContent(editRows[0]+1),'Δ🦀'+lines[editRows[0]]);inverse(check);
 const [edit_inverse_us]=measure(()=>{for(const row of editRows)inverse(insert(row));});
 assert.equal(snapshot(b),source);
 pair.disposable.dispose();
 return {build_us,line_us,range_us,edit_inverse_us};
}
trial();trial();
const result=trial();
console.log(JSON.stringify({impl:'code-oss-piece-tree-buffer',rows,source_bytes:Buffer.byteLength(source),source_sha256:hash,line_reads:1024,range_reads:256,edit_inverse_pairs:512,warmups:2,checks:'exact source, lines, ranges, insertion, inverse snapshot',...result}));
