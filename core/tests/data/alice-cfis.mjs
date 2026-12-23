// What foliate-js (Readest's position code) makes of places in sample-alice.epub, in a DOM.
import { createRequire } from 'module'; import fs from 'fs'; import { execFileSync } from 'child_process';
const R='/home/claude/readest-src/repo/'; const require=createRequire(R+'apps/readest-app/package.json');
const { JSDOM } = require('jsdom'); const CFI = await import(R+'packages/foliate-js/epubcfi.js');
const A=R+'apps/readest-app/src/__tests__/fixtures/data/'; const unzip=p=>execFileSync('unzip',['-p',A+'sample-alice.epub',p],{encoding:'utf8',maxBuffer:1e8});
const opf=new JSDOM(unzip('OPS/fb.opf'),{contentType:'application/xml'}).window.document;
const items=Object.fromEntries([...opf.querySelectorAll('manifest > item')].map(i=>[i.id,i.getAttribute('href')]));
const refs=[...opf.querySelectorAll('spine > itemref')]; const docs=refs.map(r=>new JSDOM(unzip('OPS/'+items[r.getAttribute('idref')]),{contentType:'application/xhtml+xml'}).window);
globalThis.NodeFilter=docs[0].NodeFilter; globalThis.Node=docs[0].Node;
const out=[]; const sq=s=>s.replace(/\s+/g,'');
for(const a of JSON.parse(fs.readFileSync(A+'alice-annotations.json')).annotations){ try{ const p=CFI.parse(a.cfi); const i=(p.parent??p)[0].at(-1).index/2-1; const inner=CFI.parse(a.cfi); (inner.parent??inner).shift(); const r=CFI.toRange(docs[i].document,inner); out.push({section:i,cfi:a.cfi,text:sq(r.toString())}); }catch(e){console.error('skip',a.cfi,e.message)} }
// ranges all over the book: every 7th text node to one 3 later, at odd offsets
docs.forEach((w,i)=>{ const walk=w.document.createTreeWalker(w.document.body,4); const t=[]; while(walk.nextNode()) t.push(walk.currentNode);
  for(let k=0;k+3<t.length;k+=7){ const r=w.document.createRange(); const a=t[k],b=t[k+3]; r.setStart(a,Math.floor(a.length/3)); r.setEnd(b,Math.ceil(b.length/2)); if(!sq(r.toString()))continue;
    const base=`epubcfi(/6/${2*(i+1)}${refs[i].id?`[${refs[i].id}]`:''})`; out.push({section:i,cfi:CFI.joinIndir(base,CFI.fromRange(r)),text:sq(r.toString()),made:true}); } });
fs.writeFileSync('/home/claude/readest-native/core/tests/data/alice-cfis.json',JSON.stringify(out,null,0)); console.log(out.length,out.filter(o=>!o.made).length,out[1],out[40]);
