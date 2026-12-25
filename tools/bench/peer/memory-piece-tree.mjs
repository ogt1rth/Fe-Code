// Actual pinned Code-OSS PieceTreeTextBuffer process memory/CPU driver.
// Same fixtures and operation set as piece-tree.mjs, labeled phase handshake.
import fs from 'node:fs';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
const [compiled,fixture,rowsText]=process.argv.slice(2);
const rows=Number(rowsText);
assert([4000,40000].includes(rows));assert.equal(process.argv.length,5);
const at=name=>pathToFileURL(path.resolve(compiled,'src/vs/editor/common',name)).href;
const {PieceTreeTextBufferBuilder}=await import(at('model/pieceTreeTextBuffer/pieceTreeTextBufferBuilder.js'));
const {Range}=await import(at('core/range.js'));
const {DefaultEndOfLine}=await import(at('model.js'));
function phase(name){
 const r=process.resourceUsage();
 // libuv/Node normalizes resourceUsage().maxRSS to KiB. CPU counters
 // are microseconds. process.memoryUsage's heap/external are Node-only.
 const m=process.memoryUsage();
 fs.writeSync(1,JSON.stringify({phase:name,pid:process.pid,user_us:r.userCPUTime,system_us:r.systemCPUTime,peak_rss_bytes_self:r.maxRSS*1024,
  node_heap_used:m.heapUsed,node_heap_total:m.heapTotal,node_external:m.external,node_array_buffers:m.arrayBuffers})+'\n');
 const ack=Buffer.alloc(1);assert.equal(fs.readSync(0,ack,0,1,null),1);assert.equal(ack[0],10);
}
phase('baseline_engine_loaded');
const source=fs.readFileSync(fixture,'utf8');
assert(Buffer.byteLength(source)<=3*1024*1024);
const lines=source.split(/\r\n|\r|\n/);
assert.equal(lines.length,rows);
const hash=createHash('sha256').update(source).digest('hex');
const long=rows/4;
const prefix=i=>`ROW_${String(i).padStart(6,'0')}_ λ🦀é tail`;
const picks=Array.from({length:1024},(_,i)=>{const row=(i*997+17)%rows;return row===long?row+1:row});
const ranges=Array.from({length:256},(_,i)=>{const start=prefix(long).length+4*((i*997)%8000);return [start,start+64]});
phase('fixture_and_plan_loaded');
const expected=' λ🦀'.repeat(16);
function snapshot(b){const s=b.createSnapshot(false);let part,full='';while((part=s.read())!==null)full+=part;return full;}
function checkedBuild(){
 const builder=new PieceTreeTextBufferBuilder();builder.acceptChunk(source);
 const pair=builder.finish(false).create(DefaultEndOfLine.LF);
 assert.equal(pair.textBuffer.getLineCount(),rows);
 assert.equal(snapshot(pair.textBuffer),source);
 return pair;
}
function exercise(b){
 const texts=picks.map(row=>b.getLineContent(row+1));
 for(let i=0;i<picks.length;i++)assert.equal(texts[i],lines[picks[i]]);
 const segments=ranges.map(([s,e])=>b.getValueInRange(new Range(long+1,s+1,long+1,e+1)));
 for(const part of segments)assert.equal(part,expected);
 const insert=row=>b.applyEdits([{range:new Range(row+1,1,row+1,1),text:'Δ🦀'}],false,true);
 const inverse=op=>{assert.equal(op.reverseEdits.length,1);b.applyEdits(op.reverseEdits,false,true)};
 const check=insert(picks[0]);assert.equal(b.getLineContent(picks[0]+1),'Δ🦀'+lines[picks[0]]);inverse(check);
 for(const row of picks.slice(0,512))inverse(insert(row));
 assert.equal(snapshot(b),source);
}
for(let i=0;i<2;i++){const warm=checkedBuild();exercise(warm.textBuffer);warm.disposable.dispose();}
const pair=checkedBuild(), b=pair.textBuffer;
phase('warm_final_buffer_open');
exercise(b);
phase('retained_after_workload');
assert.equal(b.getLineCount(),rows);assert.equal(lines.length,rows);assert.equal(ranges.length,256);
pair.disposable.dispose();
fs.writeSync(1,JSON.stringify({done:true,impl:'code-oss-piece-tree-buffer',rows,source_bytes:Buffer.byteLength(source),source_sha256:hash,line_reads:1024,range_reads:256,edit_inverse_pairs:512,warmups:2,checks:'exact source, lines, ranges, insertion, inverse snapshot'})+'\n');
