import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {PIN,TREE} from './inventory.mjs';
const statusSet=new Set(['partial','known-gap','untested','matched-case']);
const key=x=>JSON.stringify([x.path,x.kind,x.id,x.line,x.via]);
export function review(inv,ledger){
 if(inv.pin!==PIN||inv.tree!==TREE||inv.schema!==1||ledger.pin!==PIN||ledger.schema!==1)throw Error('inventory/ledger revision mismatch');
 const sites=new Map();
 for(const f of inv.files)for(const s of f.sites){if(s.identification!=='literal')continue;
   const k=key({...s,path:f.path});sites.set(k,[...(sites.get(k)??[]),{...s,path:f.path,blob:f.blob}]);
 }
 const seen=new Set(), counts={},rows=[];
 for(const c of ledger.cases){
   const k=key(c.source),anchor=sites.get(k);
   if(!anchor||anchor.length!==1)throw Error('missing/ambiguous upstream source site: '+k);
   if(anchor[0].blob!==c.source.blob)throw Error('upstream file blob mismatch');
   if(seen.has(c.caseId)||!c.caseId||!statusSet.has(c.status)||!c.acceptance||!c.assessment||!c.feRef)throw Error('malformed case '+c.caseId);
   if(c.status==='matched-case'&&(!/^[a-f0-9]{40}$/.test(c.feRef)||!c.evidence?.fe||!c.evidence?.upstream||!c.evidence?.comparison))throw Error('matched-case requires exact Fe commit and evidence on both products for this case');
   seen.add(c.caseId);counts[c.status]=(counts[c.status]??0)+1;rows.push(c);
 }
 return{schema:1,pin:PIN,cases:rows,counts,scope:'Manual case-by-case review. Unlisted sites are unreviewed, not verified or missing. A matched case is not feature-wide parity.'};
}
if(process.argv[1]&&path.resolve(process.argv[1])===fileURLToPath(import.meta.url)){
 try{if(process.argv.length!==4)throw Error('usage: node review.mjs inventory.json cases.json');
  const [a,b]=process.argv.slice(2).map(x=>JSON.parse(fs.readFileSync(x)));process.stdout.write(JSON.stringify(review(a,b),null,2)+'\n')
 }catch(e){console.error(e.message);process.exitCode=1}
}
