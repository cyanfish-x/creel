import { useEffect, useState } from "react";
import parser from "gitdiff-parser";
import { formatError } from "./errors";
import { useI18n, useStrings } from "./i18n";
import {git,fileName,type Revision,type RevisionFile,type Status} from "./git";
import {Icon} from "./Icon";

function useRead<T>(read:()=>Promise<T>,deps:unknown[]){
 const {strings}=useI18n();
 const [data,set]=useState<T>();
 const [rawError,fail]=useState<unknown>(null);
 useEffect(()=>{
   let active=true;
   fail(null);
   read().then(value=>{if(active)set(value)},err=>{if(active)fail(err)});
   return ()=>{active=false};
 },deps);
 const error=rawError?formatError(rawError,strings.errors):"";
 return {data,error};
}

export function Patch({project,path,staged=false,hash="",revision=""}:{project:number;path:string;staged?:boolean;hash?:string;revision?:string}){
 const s=useStrings();
 const {data,error}=useRead(async()=>{
  const raw=await git<string>(project,"diff",{path,staged,hash});
  if(!raw)return s.gitHistory.emptyDiff;
  if(raw.split("\n",4001).length>4000)return s.gitHistory.diffTooManyLines;
  const files=parser.parse(raw);
  if(files.some(f=>f.isBinary))return s.gitHistory.binaryFile;
  const hunks=files.flatMap(f=>f.hunks);
  return hunks.length?hunks:raw;
 },[project,path,staged,hash,revision]);
 return <div className="gitPatch"><div>{path}</div>
 <pre>{error||(typeof data==="string"?data:data?.map((h,i)=><span className="hunk" key={i}>
 {h.changes.map((c,j)=><span key={j} className={c.type}><i>{c.type==="normal"?c.newLineNumber:c.lineNumber}</i>{c.type==="delete"?"− ":c.type==="insert"?"+ ":"  "}{c.content}</span>)}
 </span>)??s.gitHistory.loadingPatch )}</pre></div>
}

function Details({project,hash}:{project:number;hash:string}){
 const {data,error}=useRead(()=>git<RevisionFile[]>(project,"files",{hash}),[project,hash]);
 const [path,select]=useState("");
 return <div>{error||data?.map(f=><div key={f.path}>
 <button className="gEntry" title={f.path} onClick={()=>select(path===f.path?"":f.path)}><Icon name="file"/><span className="clip">{fileName(f.path)}</span><span className="push positive">+{f.add}</span><span className="negative">−{f.del}</span></button>
 {path===f.path&&<Patch {...{project,hash,path}}/>}
 </div>)}</div>
}

function Timeline({project,status:s,notify}:{project:number;status:Status;notify:(msg:string)=>void}){
 const {locale,strings}=useI18n();
 const [limit,more]=useState(30);
 const [detail,expand]=useState("");
 const {data,error}=useRead(()=>git<{entries:Revision[];more:boolean}>(project,"history",{limit}),[project,s.oid,s.upstream,s.ahead,s.behind,limit]);
 if(error||!data)return <div className="gNote">{error||strings.gitHistory.loadingHistory}</div>;
 return <div className="gTimeline">
 {data.entries.map((r,i)=>{
 const tags=r.refs.split(", ").filter(tag=>tag===s.upstream);
 if(i===0)tags.unshift("HEAD");
 const outgoing=!s.upstream||i<s.ahead;
 return <div key={r.hash} className={"gRevision"+(outgoing?" outgoing":"")}>
 <button className="gEntry" aria-expanded={detail===r.hash} title={r.title} onClick={()=>expand(detail===r.hash?"":r.hash)}><span className="clip">{r.title||strings.gitHistory.untitled}</span>{tags.length>0&&<em className="clip">{tags.join(" · ")}</em>}</button>
 <div className="gMeta"><span className="clip" title={r.author}>{r.author}</span> · <time title={new Date(+r.time*1000).toLocaleString(locale)}>{new Date(+r.time*1000).toLocaleDateString(locale)}</time>{outgoing&&<span className="positive">{s.upstream?strings.gitHistory.unpushed:strings.gitHistory.localOnly}</span>}
 <button className="push" title={strings.gitHistory.copyHash} onClick={()=>navigator.clipboard.writeText(r.hash).then(()=>notify(strings.gitHistory.copiedHash),()=>notify(strings.gitHistory.clipboardDenied))}>{r.hash.slice(0,7)}<Icon name="copy"/></button></div>
 {detail===r.hash&&<Details project={project} hash={r.hash}/>}</div>
 })}
 {data.more&&limit<3000&&<button className="positive" onClick={()=>more(limit+30)}>{strings.gitHistory.loadMore}</button>}
 </div>
}
export function GitHistory({project,status,open,toggle,notify}:{project:number;status:Status;open:boolean;toggle:()=>void;notify:(msg:string)=>void}){
 const s=useStrings();
 const [loaded,setLoaded]=useState(open);
 useEffect(()=>{if(open)setLoaded(true)},[open]);
 return <section className={"gHistory"+(open?" open":"")}>
 <button aria-expanded={open} onClick={toggle}><Icon name="right"/>{s.gitHistory.sectionTitle}</button>
 <div className="gHistoryBody" aria-hidden={!open}>
  {loaded&&(status.oid?<Timeline key={status.oid} {...{project,status,notify}}/>:<div className="gNote">{s.gitHistory.noCommits}</div>)}
 </div>
 </section>
}
