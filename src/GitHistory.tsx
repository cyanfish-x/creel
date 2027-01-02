import { gitCx } from "./gitStyles";
import { useEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from "react";
import parser from "gitdiff-parser";
import { formatError } from "./errors";
import { useI18n, useStrings } from "./i18n";
import {git,fileName,parseStashTitle,formatRelativeTime,PANE_HEADER_HEIGHT,type HistoryAuthor,type Revision,type RevisionFile,type Stash,type Status} from "./git";
import {Icon} from "./Icon";
import {Select, type SelectOption} from "./Select";

function useRead<T>(read:()=>Promise<T>,deps:unknown[]){
 const {strings}=useI18n();
 const [data,set]=useState<T>();
 const [loading,setLoading]=useState(true);
 const [rawError,fail]=useState<unknown>(null);
 useEffect(()=>{
   let active=true;
   setLoading(true);
   fail(null);
   read().then(value=>{if(active){set(value);setLoading(false)}},err=>{if(active){fail(err);setLoading(false)}});
   return ()=>{active=false};
 },deps);
 const error=rawError?formatError(rawError,strings.errors):"";
 return {data,error,loading};
}

export function Patch({project,path,staged=false,hash="",revision="",op="diff",mode=""}:{project:number;path:string;staged?:boolean;hash?:string;revision?:string;op?:"diff"|"stashDiff";mode?:string}){
 const s=useStrings();
 const {data,error}=useRead(async()=>{
  const raw=await git<string>(project,op,op==="stashDiff"?{path,hash,mode}:{path,staged,hash});
  if(!raw)return s.gitHistory.emptyDiff;
  if(raw.split("\n",4001).length>4000)return s.gitHistory.diffTooManyLines;
  const files=parser.parse(raw);
  if(files.some(f=>f.isBinary))return s.gitHistory.binaryFile;
  const hunks=files.flatMap(f=>f.hunks);
  return hunks.length?hunks:raw;
 },[project,path,staged,hash,revision,op,mode]);
 return <div className={gitCx("gitPatch")}><div>{path}</div>
 <pre>{error||(typeof data==="string"?data:data?.map((h,i)=><span className={gitCx("hunk")} key={i}>
 {h.changes.map((c,j)=><span key={j} className={gitCx(c.type)}><i>{c.type==="normal"?c.newLineNumber:c.lineNumber}</i>{c.type==="delete"?"− ":c.type==="insert"?"+ ":"  "}{c.content}</span>)}
 </span>)??s.gitHistory.loadingPatch )}</pre></div>
}

function PaneGrip({label,onStart,onResize,onEnd,onStep}:{label:string;onStart:()=>void;onResize:(deltaY:number)=>void;onEnd:()=>void;onStep:(delta:number)=>void}){
 const drag=useRef<{pointerId:number;startY:number}|null>(null);
 function down(e:ReactPointerEvent<HTMLDivElement>){
  if(e.button!==0)return;
  e.preventDefault();
  drag.current={pointerId:e.pointerId,startY:e.clientY};
  e.currentTarget.setPointerCapture(e.pointerId);
  onStart();
 }
 function move(e:ReactPointerEvent<HTMLDivElement>){
  if(!drag.current||drag.current.pointerId!==e.pointerId)return;
  onResize(drag.current.startY-e.clientY);
 }
 function finish(e:ReactPointerEvent<HTMLDivElement>){
  if(!drag.current||drag.current.pointerId!==e.pointerId)return;
  drag.current=null;
  if(e.currentTarget.hasPointerCapture(e.pointerId))e.currentTarget.releasePointerCapture(e.pointerId);
  onEnd();
 }
 function key(e:ReactKeyboardEvent<HTMLDivElement>){
  const step=e.shiftKey?48:16;
  if(e.key==="ArrowUp"){e.preventDefault();onStep(step)}
  else if(e.key==="ArrowDown"){e.preventDefault();onStep(-step)}
 }
 return <div className={gitCx("gPaneGrip")} role="separator" aria-orientation="horizontal" aria-label={label} tabIndex={0} onPointerDown={down} onPointerMove={move} onPointerUp={finish} onPointerCancel={finish} onKeyDown={key}/>;
}

function Details({project,hash,stash=false}:{project:number;hash:string;stash?:boolean}){
 const s=useStrings();
 const {data,error}=useRead(()=>git<RevisionFile[]>(project,stash?"stashFiles":"files",{hash}),[project,hash,stash]);
 const [path,select]=useState("");
 useEffect(()=>{if(path&&data&&!data.some(f=>f.path===path))select("")},[data,path]);
 if(error)return <div className={gitCx("gNote")}>{error}</div>;
 if(!data)return <div className={gitCx("gNote")}>{stash?s.gitStash.loadingFiles:s.gitHistory.loadingPatch}</div>;
 if(stash&&!data.length)return <div className={gitCx("gNote")}>{s.gitStash.emptyFiles}</div>;
 return <div className={gitCx(stash?"gStashFiles":undefined)}>{data.map(f=><div key={`${f.untracked?"u":"t"}:${f.path}`}>
 <button className={gitCx("gEntry")} title={f.path} onClick={()=>select(path===f.path?"":f.path)}><Icon name="file"/><span className={gitCx("clip")}>{fileName(f.path)}</span>{f.untracked&&<em className={gitCx("gStashBadge")} title={s.gitStash.untracked}>U</em>}<span className={gitCx(f.untracked?"positive":"push positive")}>+{f.add}</span><span className={gitCx("negative")}>−{f.del}</span></button>
 {path===f.path&&<Patch {...{project,hash,path}} op={stash?"stashDiff":"diff"} mode={f.untracked?"untracked":""}/>}
 </div>)}</div>
}

export function GitStashes({project,stashes,open,toggle,height,dragging,busy,disabled,onApply,onPop,onDrop,onResizeStart,onResize,onResizeEnd,onStep}:{project:number;stashes:Stash[];open:boolean;toggle:()=>void;height:number;dragging:boolean;busy:boolean;disabled:boolean;onApply:(index:number,entry:Stash)=>void;onPop:(index:number,entry:Stash)=>void;onDrop:(index:number,entry:Stash)=>void;onResizeStart:()=>void;onResize:(deltaY:number)=>void;onResizeEnd:()=>void;onStep:(delta:number)=>void}){
 const {locale,strings}=useI18n();
 const [detail,expand]=useState("");
 useEffect(()=>{
  if(detail&&!stashes.some(entry=>entry.hash===detail))expand("");
 },[stashes,detail]);
 if(!stashes.length)return null;
 const style:CSSProperties|undefined=open?{height}:undefined;
 return <section className={gitCx("gBottomPane gStashes"+(open?" open":"")+(dragging?" dragging":""))} style={style}>
 {open&&<PaneGrip label={strings.gitStash.resizeStashes} onStart={onResizeStart} onResize={onResize} onEnd={onResizeEnd} onStep={onStep}/>}
 <button className={gitCx("gPaneHead")} aria-expanded={open} onClick={toggle}><Icon name="right"/><span>{strings.gitStash.sectionTitle}</span><small>{stashes.length}</small></button>
 <div className={gitCx("gPaneBody")} aria-hidden={!open}>
  {open&&<div className={gitCx("gStashList")}>
   {stashes.map((entry,index)=>{
    const ref=`stash@{${index}}`;
    const parsed=parseStashTitle(entry.title);
    const label=[parsed.branch,parsed.message].filter(Boolean).join(" · ")||entry.title;
    const rel=formatRelativeTime(entry.time,locale);
    const exact=Number(entry.time)>0?new Date(+entry.time*1000).toLocaleString(locale):"";
    const expanded=detail===entry.hash;
    const actionDisabled=busy||disabled;
    return <div key={entry.hash} className={gitCx("gStashItem"+(expanded?" expanded":""))}>
     <div className={gitCx("gRow gStashRow")}>
      <button className={gitCx("gEntry")} aria-expanded={expanded} title={`${ref} · ${entry.title}${exact?` (${exact})`:""}`} onClick={()=>expand(expanded?"":entry.hash)}>
       <Icon name={expanded?"down":"right"}/>
       <code className={gitCx("gStashRef")}>{ref}</code>
       <span className={gitCx("clip")}>{label}</span>
       {rel&&<time className={gitCx("push gStashTime")} title={exact}>{rel}</time>}
      </button>
      <div className={gitCx("gStashActions")}>
       <button disabled={actionDisabled} title={strings.gitStash.apply} aria-label={`${strings.gitStash.apply} ${ref}`} onClick={()=>onApply(index,entry)}><Icon name="download"/></button>
       <button disabled={actionDisabled} title={strings.gitStash.pop} aria-label={`${strings.gitStash.pop} ${ref}`} onClick={()=>onPop(index,entry)}><Icon name="up"/></button>
       <button className={gitCx("gStashDrop")} disabled={actionDisabled} title={strings.gitStash.drop} aria-label={`${strings.gitStash.drop} ${ref}`} onClick={()=>onDrop(index,entry)}><Icon name="trash"/></button>
      </div>
     </div>
     {expanded&&<Details project={project} hash={entry.hash} stash/>}
    </div>;
   })}
  </div>}
 </div>
 </section>
}

const HISTORY_SEARCH_DEBOUNCE_MS=250;

function Timeline({project,status:s,query,author,notify,onClearFilters}:{project:number;status:Status;query:string;author:string;notify:(msg:string)=>void;onClearFilters:()=>void}){
 const {locale,strings}=useI18n();
 const filterKey=`${query}\0${author}`;
 const [page,setPage]=useState(()=>({key:filterKey,limit:30}));
 const limit=page.key===filterKey?page.limit:30;
 const [detail,expand]=useState("");
 useEffect(()=>{expand("")},[filterKey]);
 const {data,error,loading}=useRead(
  ()=>git<{entries:Revision[];more:boolean}>(project,"history",{limit,...(query?{query}:{}),...(author?{author}:{})}),
  [project,s.oid,s.upstream,s.ahead,s.behind,limit,query,author],
 );
 if(error||!data)return <div className={gitCx("gNote")}>{error||strings.gitHistory.loadingHistory}</div>;
 const filtering=!!query||!!author;
 if(!data.entries.length){
  return filtering
   ?<div className={gitCx("gNote gHistoryEmpty")}><span>{strings.gitHistory.noMatchingCommits}</span><button type="button" onClick={onClearFilters}>{strings.gitHistory.clearFilters}</button></div>
   :<div className={gitCx("gNote")}>{strings.gitHistory.noCommits}</div>;
 }
 return <div className={gitCx("gTimeline"+(loading?" loading":""))}>
 {data.entries.map((r,i)=>{
 const tags=r.refs.split(", ").filter(tag=>tag===s.upstream);
 if(r.hash===s.oid)tags.unshift("HEAD");
 const outgoing=r.outgoing??(!s.upstream||i<s.ahead);
 return <div key={r.hash} className={gitCx("gRevision"+(outgoing?" outgoing":""))}>
 <button className={gitCx("gEntry")} aria-expanded={detail===r.hash} title={r.title} onClick={()=>expand(detail===r.hash?"":r.hash)}><span className={gitCx("clip")}>{r.title||strings.gitHistory.untitled}</span>{tags.length>0&&<em className={gitCx("clip")}>{tags.join(" · ")}</em>}</button>
 <div className={gitCx("gMeta")}><span className={gitCx("clip")} title={r.author}>{r.author}</span> · <time title={new Date(+r.time*1000).toLocaleString(locale)}>{new Date(+r.time*1000).toLocaleDateString(locale)}</time>{outgoing&&<span className={gitCx("positive")}>{s.upstream?strings.gitHistory.unpushed:strings.gitHistory.localOnly}</span>}
 <button className={gitCx("push")} title={strings.gitHistory.copyHash} onClick={()=>navigator.clipboard.writeText(r.hash).then(()=>notify(strings.gitHistory.copiedHash),()=>notify(strings.gitHistory.clipboardDenied))}>{r.hash.slice(0,7)}<Icon name="copy"/></button></div>
 {detail===r.hash&&<Details project={project} hash={r.hash}/>}</div>
 })}
 {data.more&&limit<3000&&<button className={gitCx("positive")} onClick={()=>setPage({key:filterKey,limit:limit+30})}>{strings.gitHistory.loadMore}</button>}
 </div>
}
export function GitHistory({project,status,open,toggle,notify,height,dragging,onResizeStart,onResize,onResizeEnd,onStep}:{project:number;status:Status;open:boolean;toggle:()=>void;notify:(msg:string)=>void;height:number;dragging:boolean;onResizeStart:()=>void;onResize:(deltaY:number)=>void;onResizeEnd:()=>void;onStep:(delta:number)=>void}){
 const s=useStrings();
 const [loaded,setLoaded]=useState(open);
 const [searchInput,setSearchInput]=useState("");
 const [query,setQuery]=useState("");
 const [author,setAuthor]=useState("");
 const [authors,setAuthors]=useState<HistoryAuthor[]|null>(null);
 const [authorsLoading,setAuthorsLoading]=useState(false);
 const composingRef=useRef(false);
 const debounceRef=useRef<ReturnType<typeof setTimeout>|undefined>(undefined);
 const authorsEpochRef=useRef(0);
 const searchInputRef=useRef<HTMLInputElement>(null);

 useEffect(()=>{if(open)setLoaded(true)},[open]);
 useEffect(()=>{
  clearTimeout(debounceRef.current);
  setSearchInput("");
  setQuery("");
  setAuthor("");
  setAuthors(null);
  setAuthorsLoading(false);
  authorsEpochRef.current+=1;
 },[project]);
 useEffect(()=>{
  setAuthors(null);
  setAuthorsLoading(false);
  authorsEpochRef.current+=1;
 },[status.oid]);
 useEffect(()=>()=>{clearTimeout(debounceRef.current)},[]);

 function scheduleQuery(raw:string,immediate=false){
  clearTimeout(debounceRef.current);
  const trimmed=raw.trim();
  if(immediate||!trimmed){
   setQuery(trimmed);
   return;
  }
  debounceRef.current=setTimeout(()=>{setQuery(trimmed)},HISTORY_SEARCH_DEBOUNCE_MS);
 }
 function clearSearch(){
  clearTimeout(debounceRef.current);
  setSearchInput("");
  setQuery("");
  searchInputRef.current?.focus();
 }
 function clearFilters(){
  clearTimeout(debounceRef.current);
  setSearchInput("");
  setQuery("");
  setAuthor("");
 }
 async function loadAuthors(){
  const epoch=++authorsEpochRef.current;
  setAuthorsLoading(true);
  try{
   const list=await git<HistoryAuthor[]>(project,"authors");
   if(authorsEpochRef.current===epoch)setAuthors(list);
  }catch{
   // 失败时保留当前可选状态，下次打开可重试
  }finally{
   if(authorsEpochRef.current===epoch)setAuthorsLoading(false);
  }
 }
 function handleAuthorsOpen(isOpen:boolean){
  if(isOpen&&authors===null&&!authorsLoading&&status.oid){
   void loadAuthors();
  }
 }
 const authorOptions=useMemo<SelectOption[]>(()=>{
  const opts:SelectOption[]=[{value:"",label:s.gitHistory.allAuthors}];
  const seen=new Set<string>();
  for(const item of authors??[]){
   if(seen.has(item.name))continue;
   seen.add(item.name);
   opts.push({value:item.name,label:item.name,meta:String(item.count)});
  }
  if(author&&!seen.has(author)){
   opts.push({value:author,label:author});
  }
  return opts;
 },[authors,author,s.gitHistory.allAuthors]);

 const style={height:open?height:PANE_HEADER_HEIGHT};
 return <section className={gitCx("gBottomPane gHistory"+(open?" open":"")+(dragging?" dragging":""))} style={style}>
 {open&&<PaneGrip label={s.gitStash.resizeHistory} onStart={onResizeStart} onResize={onResize} onEnd={onResizeEnd} onStep={onStep}/>}
 <div className={gitCx("gPaneHeadBar")}>
  <button className={gitCx("gPaneHead")} aria-expanded={open} onClick={toggle}><Icon name="right"/><span>{s.gitHistory.sectionTitle}</span></button>
  {open&&status.oid&&<div className={gitCx("gHistoryControls")}>
   <div className={gitCx("gHistorySearch"+(searchInput?" hasValue":""))}>
    <Icon name="search"/>
    <input
     ref={searchInputRef}
     type="text"
     value={searchInput}
     placeholder={s.gitHistory.searchPlaceholder}
     aria-label={s.gitHistory.searchAria}
     onChange={e=>{
      const val=e.target.value;
      setSearchInput(val);
      if(!composingRef.current)scheduleQuery(val);
     }}
     onCompositionStart={()=>{composingRef.current=true}}
     onCompositionEnd={e=>{
      composingRef.current=false;
      scheduleQuery(e.currentTarget.value);
     }}
     onKeyDown={e=>{
      if(e.key==="Enter"&&!composingRef.current){
       e.preventDefault();
       scheduleQuery(e.currentTarget.value,true);
      }else if(e.key==="Escape"&&searchInput){
       e.preventDefault();
       e.stopPropagation();
       clearSearch();
      }
     }}
    />
    {searchInput&&<button type="button" className={gitCx("gHistoryClear")} title={s.gitHistory.clearSearch} aria-label={s.gitHistory.clearSearch} onClick={clearSearch}><Icon name="x"/></button>}
   </div>
   <Select
    size="sm"
    placement="bottom"
    align="right"
    minWidth={0}
    label={s.gitHistory.authorFilterAria}
    value={author}
    triggerLabel={author||s.gitHistory.authorFilter}
    active={!!author}
    options={authorOptions}
    loading={authorsLoading}
    loadingText={s.gitHistory.loadingAuthors}
    onOpenChange={handleAuthorsOpen}
    onChange={setAuthor}
   />
  </div>}
 </div>
 <div className={gitCx("gPaneBody")} aria-hidden={!open}>
  {loaded&&(status.oid?<Timeline key={status.oid} {...{project,status,query,author,notify}} onClearFilters={clearFilters}/>:<div className={gitCx("gNote")}>{s.gitHistory.noCommits}</div>)}
 </div>
 </section>
}
