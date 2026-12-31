import {Channel,invoke,isTauri} from "@tauri-apps/api/core";
import {FileContextMenu,type FileTarget} from "./FileContextMenu";
import {useEffect,useRef,useState,type MouseEvent as ReactMouseEvent,type ReactNode} from "react";
import {extractErrorCode,formatError} from "./errors";
import {useStrings, useI18n} from "./i18n";
import type {Strings} from "./locales/en";
import {Icon} from "./Icon";
import {Patch,GitHistory,GitStashes} from "./GitHistory";
import {ConflictView} from "./GitConflict";
import {git,groups,counts,fileName,buildTree,parseStashTitle,formatRelativeTime,clampPaneHeight,resolvePaneHeights,PANE_HEADER_HEIGHT,MIN_PANE_HEIGHT,type Status,type Stash,type Branches,type Change,type Operation,type Params,type TreeNode} from "./git";
import { gitCx, gitStyles } from "./gitStyles";
import {fetchIfDue,getFetchSnapshot,manualFetch,recordRemoteSync,resetFetchBackoff,upstreamRemoteName,type FetchReason} from "./gitFetch";
import type {GitAutoFetchMode} from "./settings";

type Props={project:number;activity:string;active?:boolean;autoFetchMode?:GitAutoFetchMode;syncKey?:number;onStatus?:(status:Status|null)=>void;onDraftChange?:(project:number,text:string)=>void;close:()=>void;drafts:Map<number,string>};
type Prompt={title:string;content:ReactNode;label?:string;danger?:boolean;accept?:(value:string)=>void;field?:string};
type BusyOp="sync"|"fetch"|"push"|"pull"|"commit"|"amend"|"undo"|"stash"|"stashPop"|"stashApply"|"stashDrop"|"check"|"branches"|"commitRead"|"other"|"";
const BUSY_OP_MAP:Partial<Record<Operation,Exclude<BusyOp,"">>>={
 sync:"sync",
 fetch:"fetch",
 push:"push",
 pull:"pull",
 commit:"commit",
 amend:"amend",
 undo:"undo",
 stash:"stash",
 stashPop:"stashPop",
 stashApply:"stashApply",
 stashDrop:"stashDrop",
};
const DONE_MESSAGE_KEY:Partial<Record<Operation,keyof Strings["git"]["done"]>>={
 commit:"commit",
 amend:"amend",
 undo:"undo",
 stash:"stash",
 stashPop:"stashPop",
 stashApply:"stashApply",
 stashDrop:"stashDrop",
 fetch:"fetch",
 pull:"pull",
 push:"push",
 sync:"sync",
 publish:"publish",
 discard:"discard",
 resolve:"resolve",
 continue:"continue",
 abort:"abort",
};
function readStoredHeight(key:string,fallback:number){
 const raw=Number(localStorage.getItem(key));
 return Number.isFinite(raw)&&raw>=MIN_PANE_HEIGHT?Math.round(raw):fallback;
}
function Modal({prompt:p,close}:{prompt:Prompt;close:()=>void}){
 const s=useStrings();
 const dialog=useRef<HTMLDialogElement>(null);
 const [value,set]=useState(p.field??"");
 useEffect(()=>{dialog.current?.showModal()},[]);
 return <dialog className={gitCx("gDialog")} aria-label={p.title} ref={dialog} onCancel={close}>
 <div className={gitCx("gRow")}><strong>{p.title}</strong><button className={gitCx("push")} aria-label={s.common.close} onClick={close}>×</button></div>
 {p.field!==undefined&&<textarea aria-label={s.git.editCommitMsg} value={value} onChange={e=>set(e.target.value)}/>}
 {p.content}
 {p.accept&&<div className={gitCx("gRow gConfirm")}><button onClick={close}>{s.common.cancel}</button><button disabled={p.field!==undefined&&!value.trim()} className={gitCx(p.danger?"danger":"yes")} onClick={()=>{close();p.accept?.(value)}}>{p.label}</button></div>}
 </dialog>
}
function ChangeList({project,files,kind,tree=false,revision,busy=false,act,discard,onContextMenu}:{project:number;files:Change[];kind:"merge"|"staged"|"work";tree?:boolean;revision:string;busy?:boolean;act:(op:Operation,params?:Params)=>void;discard:(files:Change[],all:boolean)=>void;onContextMenu:(e:ReactMouseEvent,file:Change)=>void}){
 const s=useStrings();
 const [open,toggle]=useState(true);
 const [path,select]=useState("");
 const [closed,setClosed]=useState<Set<string>>(()=>new Set());
 const merge=kind==="merge",staged=kind==="staged";
 const op:Operation=merge?"resolve":staged?"unstage":"stage",symbol=staged?"minus":"plus";
 useEffect(()=>{if(path&&!files.some(f=>f.path===path))select("")},[files,path]);
 if(!files.length)return null;
 function fold(dir:string){
  setClosed(prev=>{const next=new Set(prev);if(next.has(dir))next.delete(dir);else next.add(dir);return next});
 }
 function row(f:Change,depth=0){
  const code=f.conflict?((f.index+f.work)||s.git.conflict):staged?f.index:f.work==="?"?"U":f.work;
  const locked=f.submodule||f.path.endsWith("/");
  const canStage=!locked;
  return <div key={f.path}>
  <div className={gitCx("gRow gFile")} onContextMenu={e=>onContextMenu(e,f)}>
  <button className={gitCx("gEntry")} style={depth?{paddingLeft:10+depth*14}:undefined} title={f.original?f.original+" → "+f.path:f.path} aria-expanded={path===f.path} onClick={()=>select(path===f.path?"":f.path)}>
  <Icon name="file"/><span className={gitCx("clip")}>{fileName(f.path)}</span><b className={gitCx("push "+(merge||code==="D"||locked?"negative":"AU".includes(code)?"positive":""))}>{code}</b></button>
  {!staged&&!merge&&!locked&&<button className={gitCx("gDiscard")} title={code==="U"?s.git.moveToTrash:s.git.discardChanges} onClick={()=>discard([f],false)}><Icon name={code==="U"?"trash":"undo"}/></button>}
  <button disabled={!canStage||busy} title={locked?s.git.handleManually:merge?s.git.markResolved:staged?s.git.unstage:s.git.stage} onClick={()=>act(op,merge?{path:f.path,mode:"mark"}:{path:f.path})}><Icon name={symbol}/></button></div>
  {path===f.path&&(merge?<ConflictView {...{project,path:f.path,revision,busy,act}}/>:<Patch {...{project,path,staged,revision}}/>)}
  </div>
 }
 function nodes(list:TreeNode[],depth=0):ReactNode{
  return list.map(n=>{
   if(n.kind==="file")return row(n.file,depth);
   const expanded=!closed.has(n.path);
   return <div key={"dir:"+n.path}>
   <button className={gitCx("gEntry gDir")} style={{paddingLeft:6+depth*14}} title={n.path} aria-expanded={expanded} onClick={()=>fold(n.path)}>
   <Icon name={expanded?"down":"right"}/><Icon name="folder"/><span className={gitCx("clip")}>{n.name}</span></button>
   {expanded&&nodes(n.children,depth+1)}
   </div>
  });
 }
 return <div className={gitCx("gGroup"+(merge?" merge":"")+(open?" open":""))}>
 <div className={gitCx("gRow gSection")}><button aria-expanded={open} onClick={()=>toggle(!open)}><Icon name={open?"down":"right"}/>{merge?s.git.mergeChanges:staged?s.git.staged:s.git.changes}<small className={gitCx(merge?"negative":undefined)}>{files.length}</small></button>
 {!staged&&!merge&&<button title={s.git.discardAll} onClick={()=>discard(files,true)}><Icon name="undo"/></button>}
 {!merge&&<button title={staged?s.git.unstageAll:s.git.stageAll} onClick={()=>act(op)}><Icon name={symbol}/></button>}</div>
 {open&&<div className={gitCx("gList")}>{tree?nodes(buildTree(files)):files.map(f=>row(f))}</div>}
 </div>
}
function BranchList({data,branch,choose,remove}:{data:Branches;branch:string;choose:(op:Operation,name:string)=>void;remove:(name:string,hash:string)=>void}){
 const s=useStrings();
 const [name,set]=useState("");
 return <>
 <form className={gitCx("gRow")} onSubmit={e=>{e.preventDefault();choose("create",name.trim())}}>
 <input placeholder={s.git.newBranchPlaceholder(branch)} aria-label={s.git.newBranchAria} value={name} onChange={e=>set(e.target.value)}/>
 <button className={gitCx("yes")} disabled={!name.trim()}>{s.git.createAndSwitch}</button></form>
 <div className={gitCx("gNote")}>{s.git.localBranches}</div>
 {data.local.map(l=><div className={gitCx("gRow")} key={l.name}>
 <button className={gitCx("gEntry")} title={l.name} onClick={()=>choose("switch",l.name)}><Icon name={l.name===branch?"check":"git"}/><span className={gitCx("clip")}>{l.name}</span></button>
 {l.name!==branch&&<button title={s.git.deleteMergedBranch} onClick={()=>remove(l.name,l.oid)}><Icon name="trash"/></button>}</div>)}
 <div className={gitCx("gNote")}>{s.git.remoteBranches}</div>
 {data.remote.map(n=>{
 const local=n.slice(n.indexOf("/")+1),exists=data.local.some(l=>l.name===local);
 return <button className={gitCx("gEntry")} key={n} title={n} onClick={()=>choose(exists?"switch":"checkout",exists?local:n)}><Icon name="git"/><span className={gitCx("clip")}>{n}</span><small className={gitCx("push")}>{exists?s.git.switchLocal:s.git.checkout}</small></button>
 })}
 </>
}

const FALLBACK_MS=6000;
const RECONCILE_MS=30000;
let watchQueue=Promise.resolve();

export function GitPanel({project,activity,active=true,autoFetchMode="upstream",syncKey=0,onStatus,onDraftChange,drafts,close}:Props){
 const {locale,strings}=useI18n();
 const [status,setStatus]=useState<Status>();
 const [error,fail]=useState(""),[notice,notify]=useState("");
 const [busyOp,setBusyOp]=useState<BusyOp>("");
 const [fetchTick,setFetchTick]=useState(0);
 const [history,toggleHistory]=useState(false),[stashesOpen,toggleStashes]=useState(false),[menu,toggleMenu]=useState(false);
 const [stashHeight,setStashHeight]=useState(()=>readStoredHeight("gitStashHeight",180));
 const [historyHeight,setHistoryHeight]=useState(()=>readStoredHeight("gitHistoryHeight",240));
 const [draggingPane,setDraggingPane]=useState<""|"stash"|"history">("");
 const [bodyHeight,setBodyHeight]=useState(0);
 const [topHeight,setTopHeight]=useState(38);
 const [tree,setTree]=useState(()=>localStorage.getItem("gitView")==="tree");
 const [prompt,ask]=useState<Prompt>();
 const [ctxMenu,setCtxMenu]=useState<FileTarget|null>(null);
 const [msg,edit]=useState(drafts.get(project)??"");
 const [revision,bump]=useState(0);
 const seq=useRef(0),running=useRef(false),reading=useRef(false);
 const panel=useRef<HTMLDivElement>(null),bodyRef=useRef<HTMLDivElement>(null),topRef=useRef<HTMLDivElement>(null);
 const dragOrigin=useRef(0),lastPaneHeight=useRef(0);
 const wasActiveRef=useRef(active);
 const mountedRef=useRef(true);
 const prefilledMergeRef=useRef({key:"",text:""});
 useEffect(()=>{
   mountedRef.current=true;
   return ()=>{mountedRef.current=false};
 },[]);
 function draft(text:string){edit(text);drafts.set(project,text);onDraftChange?.(project,text)}
 useEffect(()=>{
   if(status?.operation!=="merge"){
     prefilledMergeRef.current={key:"",text:""};
     return;
   }
   const mergeMsg=status.mergeMessage?.trim()??"";
   if(!mergeMsg)return;
   const key=`${status.root}\0${status.oid}\0${mergeMsg}`;
   if(prefilledMergeRef.current.key===key)return;
   const current=(drafts.get(project)??"").trim();
   prefilledMergeRef.current={key,text:current?"":mergeMsg};
   if(!current)draft(mergeMsg);
 },[status?.operation,status?.root,status?.oid,status?.mergeMessage]);
 const [watching,setWatching]=useState(false);
 const root=status?.root;
 useEffect(()=>{
   if(!active||!root||prompt||!isTauri())return;
   let disposed=false;
   let retry:ReturnType<typeof setTimeout>|undefined;
   function changed(){
     if(disposed)return;
     clearTimeout(retry);
     if(reading.current||running.current){
       retry=setTimeout(changed,250);
       return;
     }
     void refresh();
   }
   const changes=new Channel<void>();
   changes.onmessage=changed;
   function subscribe(target:number|null){
     watchQueue=watchQueue.then(async()=>{
       if(target===null)return invoke<void>("git_unwatch");
       await invoke("git_watch",{project:target,changes});
       if(!disposed){setWatching(true);changed()}
     }).catch(error=>console.warn("Git watch",error));
   }
   subscribe(project);
   return ()=>{
     disposed=true;
     clearTimeout(retry);
     setWatching(false);
     subscribe(null);
   };
 },[active,root,project,prompt]);
 async function refresh(manual=false){
   if(!manual&&(reading.current||running.current||prompt))return;
   const id=++seq.current;reading.current=true;
   if(manual){fail("");notify("")}
   try{
    const data=await git<Status>(project,"status");
    if(id===seq.current){setStatus(data);onStatus?.(data);bump(n=>n+1);return data}
   }catch(e){if(id===seq.current){setStatus(undefined);onStatus?.(null);fail(formatError(e,strings.errors))}}
   finally{if(id===seq.current)reading.current=false}
 }
 useEffect(()=>{
   let disposed=false;
   const becameActive=active&&!wasActiveRef.current;
   wasActiveRef.current=active;
   async function check(reason:FetchReason){
     const data=await refresh();
     if(disposed||!data||document.hidden||!active||!panel.current?.offsetWidth)return;
     if(autoFetchMode==="off")return;
     if(autoFetchMode==="upstream"&&!data.upstream)return;
     const scope=autoFetchMode==="all"?"*":upstreamRemoteName(data.upstream);
     const outcome=await fetchIfDue(
       data.root,
       scope,
       reason,
       ()=>git<{fetched?:boolean;skipped?:boolean}>(project,"autoFetch",{mode:autoFetchMode}),
     );
     if(mountedRef.current&&outcome!=="throttled")setFetchTick(n=>n+1);
     if(!disposed&&outcome==="fetched")await refresh();
   }
   if(active)void check(becameActive?"visible":"mount");
   const focus=()=>{if(!document.hidden&&active&&panel.current?.offsetWidth)void check("focus")};
   const online=()=>{
     resetFetchBackoff();
     if(!document.hidden&&active&&panel.current?.offsetWidth)void check("online");
   };
   window.addEventListener("focus",focus);
   window.addEventListener("online",online);
   const timer=setInterval(()=>{if(document.hasFocus()&&active&&panel.current?.offsetWidth)void check("interval")},RECONCILE_MS);
   return ()=>{disposed=true;window.removeEventListener("focus",focus);window.removeEventListener("online",online);clearInterval(timer)}
 },[activity,prompt,syncKey,active,autoFetchMode,project]);
 useEffect(()=>{
   if(!active||watching||prompt)return;
   const timer=setInterval(()=>{
     if(document.hasFocus()&&panel.current?.offsetWidth)void refresh();
   },FALLBACK_MS);
   return ()=>clearInterval(timer);
 },[active,watching,prompt,project]);
 useEffect(()=>{
   if(!notice)return;
   const id=setTimeout(()=>notify(""),3000);
   return ()=>clearTimeout(id)
 },[notice]);
 useEffect(()=>{
   if(!(status?.stashes?.length))toggleStashes(false);
 },[status?.stashes?.length]);
 useEffect(()=>{
   const bodyEl=bodyRef.current;
   if(!bodyEl||typeof ResizeObserver==="undefined")return;
   const measure=()=>{
    setBodyHeight(bodyEl.clientHeight);
    if(topRef.current)setTopHeight(topRef.current.offsetHeight);
   };
   measure();
   const ro=new ResizeObserver(measure);
   ro.observe(bodyEl);
   if(topRef.current)ro.observe(topRef.current);
   return ()=>ro.disconnect();
 },[!!status]);
 useEffect(()=>{
   function key(e:KeyboardEvent){
    if(e.key!=="Escape"||prompt)return;
    if(menu)toggleMenu(false);
    else if(innerWidth<=1040)close()
   }
   function outside(e:PointerEvent){
    const target=e.target as Element|null;
    if(!target?.closest(`.${gitStyles.gMenu},.${gitStyles.gMore}`))toggleMenu(false);
   }
   document.addEventListener("keydown",key);document.addEventListener("pointerdown",outside);
   return ()=>{
    document.removeEventListener("keydown",key);document.removeEventListener("pointerdown",outside);
   }
 },[menu,prompt,close]);
 function openFileMenu(e:ReactMouseEvent,file:Change){
  e.preventDefault();
  e.stopPropagation();
  toggleMenu(false);
  setCtxMenu({left:e.clientX,top:e.clientY,path:file.path,isDir:file.path.endsWith("/"),
    canOpen:!file.submodule && !file.path.endsWith("/"),
    canAdd:!file.submodule && !file.path.endsWith("/"),
    deleted:file.work==="D" || (file.index==="D" && !file.conflict)});
 }
 function revealFileInExplorer(filePath:string){
  setCtxMenu(null);
  void git(project,"reveal",{path:filePath}).catch(e=>fail(formatError(e,strings.errors)||strings.git.opFailed));
 }
 async function perform(op:Exclude<BusyOp,"">,action:()=>Promise<void>){
   if(running.current)return;
   running.current=true;setBusyOp(op);fail("");notify("");toggleMenu(false);setCtxMenu(null);ask(undefined);
   try{
     if(op==="fetch"&&status){
       await manualFetch(status.root,"*",action);
     }else{
       await action();
     }
   }catch(e){
     if(extractErrorCode(e).code!=="GIT_CONFLICT"){
       fail(formatError(e,strings.errors)||strings.git.opFailed)
     }
   }
   finally{running.current=false;setFetchTick(n=>n+1);await refresh();setBusyOp("")}
 }
 const version=status?.version;
 function act(op:Operation,params:Params={},after?:"sync"|"push",onDone?:()=>void){
   const busyKey=BUSY_OP_MAP[op]??"other";
   void perform(busyKey,async()=>{
     await git(project,op,{...params,version});
     if(status&&(op==="pull"||op==="sync")){
       const remote=upstreamRemoteName(status.upstream);
       if(remote)recordRemoteSync(status.root,remote);
     }else if(status&&op==="publish"&&params.remote){
       recordRemoteSync(status.root,params.remote);
     }
     if(op==="commit"||op==="amend")draft("");
     if(op==="abort"&&prefilledMergeRef.current.text&&(drafts.get(project)??"")===prefilledMergeRef.current.text)draft("");
     onDone?.();
     if(after){
       const next=await git<Status>(project,"status");
       if(next.branch!==status?.branch)throw new Error(strings.git.committedBranchChanged);
       try{
         await git(project,after,{version:next.version});
         if(after==="sync"){
           const remote=upstreamRemoteName(next.upstream);
           if(remote)recordRemoteSync(next.root,remote);
         }
       }catch(e){
         if(extractErrorCode(e).code==="GIT_CONFLICT")return;
         throw new Error(strings.git.committedRemoteFailed(formatError(e,strings.errors)))
       }
     }
     const doneKey=DONE_MESSAGE_KEY[after??op];
     notify(doneKey?strings.git.done[doneKey]:"")
   })
 }
 function discard(files:Change[],all:boolean){
   const path=all?"":files[0].path;
   void perform("check",async()=>{
    const proof=await git<string>(project,"previewDiscard",{path,version});
    ask({title:strings.git.discardTitle(files.length),danger:true,label:strings.git.discardBtn,
    content:files.map(f=><p key={f.path}>{f.path}<br/><small>{f.work==="?"?strings.git.discardTrashNote:strings.git.discardRestoreNote}</small></p>),
    accept:()=>act("discard",{path,proof})})
   })
 }
 function branchDialog(mode:"branches"|"remotes"|"publish"){
  void perform("branches",async()=>{
   const data=await git<Branches>(project,"branches");
   const upstream=status?.upstream??"";
   if(mode==="branches")ask({title:strings.git.branchesTitle,content:<BranchList data={data} branch={status!.branch||"HEAD"}
     choose={(op,name)=>act(op,{name})} remove={(name,hash)=>ask({title:strings.git.deleteBranchTitle,content:<p>{strings.git.deleteBranchBody(name)}</p>,label:strings.git.deleteBtn,danger:true,accept:()=>act("delete",{name,hash})})}/>});
   else if(mode==="publish")ask({title:strings.git.publishTitle,content:!data.remotes.length?<p>{strings.git.noRemotes}</p>:data.remotes.map(remote=>
     <button key={remote} className={gitCx("gEntry")} onClick={()=>act("publish",{remote})}>{strings.git.pushAndTrack(remote,status!.branch)}</button>)});
   else ask({title:strings.git.remotesTitle,content:!data.remotes.length?<p>{strings.git.noRemotes}</p>:data.remotes.map(remote=>{
    const urls=data.remoteUrls?.[remote];
    const branches=data.remote.filter(n=>n.startsWith(remote+"/"));
    const isUpstream=!!upstream&&upstream.startsWith(remote+"/");
    return <div className={gitCx("gRemote")} key={remote}>
     <div className={gitCx("gRow gRemoteHead")}>
      <strong>{remote}</strong>
      {isUpstream&&<em className={gitCx("gTag")}>{strings.git.currentUpstream}</em>}
      {urls?.fetch&&<button className={gitCx("push")} title={strings.git.copyRemoteUrl} onClick={()=>navigator.clipboard.writeText(urls.fetch).then(()=>notify(strings.git.copiedRemoteUrl),()=>notify(strings.gitHistory.clipboardDenied))}><Icon name="copy"/></button>}
     </div>
     {urls?.fetch&&<div className={gitCx("gRemoteUrl")}>{urls.fetch}</div>}
     {urls?.push&&urls.push!==urls.fetch&&<div className={gitCx("gRemoteUrl")}><small>{strings.git.pushLabel}</small>{urls.push}</div>}
     <div className={gitCx("gRemoteBranches")}>
      {branches.length?branches.map(n=><div className={gitCx("gRow"+(n===upstream?" active":""))} key={n}><Icon name="git"/><span className={gitCx("clip")}>{n}</span>{n===upstream&&<em className={gitCx("push gTag")}>{strings.git.tracking}</em>}</div>):<div className={gitCx("gNote")}>{strings.git.noRemoteBranches}</div>}
     </div>
    </div>;
   })});
  })
 }
 function show(s:Status){
  const {merge,staged,work,conflicts,sync}=groups(s);
  const isMerge=s.operation==="merge";
  const disabled=conflicts||s.operation==="rebase"||!msg.trim()||(!isMerge&&!staged.length);
  const branch=s.branch||"HEAD · "+s.oid.slice(0,7);
  const opLabel=s.operation?strings.git.op[s.operation]:"";
  const opStatusText=isMerge
    ?(conflicts?strings.git.mergeConflicts(merge.length):strings.git.mergeReady)
    :(conflicts?opLabel:strings.git.opReady(opLabel));
  const primaryLabel=isMerge
    ?(strings.git.completeMerge+(staged.length?" ("+staged.length+")":""))
    :(strings.git.commit+(staged.length?" ("+staged.length+")":""));
  function confirmAbort(){
   if(!s.operation)return;
   ask({
    title:strings.git.abortTitle(opLabel),
    content:<p>{strings.git.abortBody}</p>,
    label:strings.git.abortBtn,
    danger:true,
    accept:()=>act("abort"),
   });
  }
  function confirmCommit(after?:"sync"|"push"|"amend"){
   toggleMenu(false);
   if(after!=="amend"){act("commit",{message:msg},after);return}
   void perform("commitRead",async()=>{
    const previous=await git<string>(project,"message",{hash:s.oid});
    ask({title:strings.git.amendTitle(branch),label:strings.git.amendBtn,field:previous,
     content:<><p>{strings.git.amendBody(s.oid.slice(0,7))}</p>
      {staged.map(f=><div key={f.path}>{f.original&&f.original+" → "}{f.path}</div>)}</>,
     accept:value=>act("amend",{message:value})});
   });
  }
  function confirmUndo(){
   toggleMenu(false);
   void perform("commitRead",async()=>{
    const previous=await git<string>(project,"message",{hash:s.oid});
    const pushed=!!s.upstream&&s.ahead===0;
    ask({title:strings.git.undoTitle(branch),label:strings.git.undoBtn,
     content:<><p>{strings.git.undoBody(s.oid.slice(0,7))}<code>{s.oid.slice(0,7)}</code>{strings.git.undoBodyTail}</p>
      {previous&&<p>{previous}</p>}
      {pushed&&<p className={gitCx("negative")}>{strings.git.undoPushedWarn}</p>}</>,
     accept:()=>act("undo",{hash:s.oid},undefined,()=>{if(!msg.trim()&&previous)draft(previous)})});
   })
  }
  const stashes=s.stashes??[];
  const paneHeights=resolvePaneHeights({
   bodyHeight,
   topHeight,
   hasStashes:stashes.length>0,
   stashesOpen,
   stashHeight,
   historyOpen:history,
   historyHeight,
  });
  function startPaneResize(pane:"stash"|"history"){
   setDraggingPane(pane);
   const start=pane==="stash"?paneHeights.stash:paneHeights.history;
   dragOrigin.current=start;
   lastPaneHeight.current=start;
  }
  function movePaneResize(pane:"stash"|"history",deltaY:number){
   const otherOccupied=pane==="stash"
    ?(history?paneHeights.history:PANE_HEADER_HEIGHT)
    :(stashes.length?(stashesOpen?paneHeights.stash:PANE_HEADER_HEIGHT):0);
   const next=clampPaneHeight(dragOrigin.current+deltaY,bodyHeight,topHeight,otherOccupied);
   lastPaneHeight.current=next;
   if(pane==="stash")setStashHeight(next);
   else setHistoryHeight(next);
  }
  function endPaneResize(pane:"stash"|"history"){
   setDraggingPane("");
   if(pane==="stash")localStorage.setItem("gitStashHeight",String(lastPaneHeight.current));
   else localStorage.setItem("gitHistoryHeight",String(lastPaneHeight.current));
  }
  function stepPaneResize(pane:"stash"|"history",delta:number){
   const current=pane==="stash"?paneHeights.stash:paneHeights.history;
   const otherOccupied=pane==="stash"
    ?(history?paneHeights.history:PANE_HEADER_HEIGHT)
    :(stashes.length?(stashesOpen?paneHeights.stash:PANE_HEADER_HEIGHT):0);
   const next=clampPaneHeight(current+delta,bodyHeight,topHeight,otherOccupied);
   if(pane==="stash"){setStashHeight(next);localStorage.setItem("gitStashHeight",String(next))}
   else{setHistoryHeight(next);localStorage.setItem("gitHistoryHeight",String(next))}
  }
  function confirmDropStash(index:number,entry:Stash){
   const ref=`stash@{${index}}`;
   const parsed=parseStashTitle(entry.title);
   const desc=[parsed.branch,parsed.message].filter(Boolean).join(" · ")||entry.title;
   ask({
    title:strings.gitStash.dropTitle(ref),
    content:<p>{strings.gitStash.dropBody(desc)}</p>,
    label:strings.gitStash.dropBtn,
    danger:true,
    accept:()=>act("stashDrop",{index,hash:entry.hash}),
   });
  }
  const toggle=()=>toggleHistory(!history);
  const diff=counts(s);
  const syncing=busyOp==="sync";
  const busyText=busyOp?strings.git.busy[busyOp]:"";
  const fetchScope=autoFetchMode==="all"?"*":upstreamRemoteName(s.upstream);
  const fetchSnap=fetchTick>=0&&s.upstream?getFetchSnapshot(s.root,fetchScope):null;
  const syncTitle=s.upstream?(()=>{
    const lines=[`${strings.git.syncChanges(diff)} · ${s.upstream}`];
    if(autoFetchMode==="off"){
      lines.push(strings.git.autoFetchOff);
    }else if(fetchSnap?.lastError){
      lines.push(strings.git.autoFetchFailed(formatError(fetchSnap.lastError,strings.errors)||fetchSnap.lastError));
    }else if(fetchSnap?.lastCheckedAt){
      const ageSec=Math.max(0,Math.round((Date.now()-fetchSnap.lastCheckedAt)/1000));
      const when=ageSec<30?strings.git.justNow:formatRelativeTime(String(Math.floor(fetchSnap.lastCheckedAt/1000)),locale);
      if(when)lines.push(strings.git.autoFetchChecked(when));
    }
    return lines.join("\n");
  })():s.branch?strings.git.publishAndTrack:strings.git.switchLocalFirst;
  return <>
  <div className={gitCx("gRow gTop")} ref={topRef}>
   <div className={gitCx("gSplit")}>
    <button className={gitCx("gBranch")} title={s.root+" · "+branch} onClick={()=>branchDialog("branches")}><Icon name="git"/><span className={gitCx("clip")}>{branch}</span><Icon name="down"/></button>
    <button className={gitCx("gSync"+(syncing?" pending":""))} disabled={!!busyOp||!s.branch||!s.oid} title={syncTitle} onClick={()=>s.upstream?act("sync"):branchDialog("publish")}><Icon name="refresh"/>{s.upstream?(diff&&<span>{diff}</span>):(s.branch&&<span>{strings.git.unpublished}</span>)}</button>
   </div>
   <div className={gitCx("gActions")}>
    <button title={history?strings.git.hideHistory:strings.git.showHistory} aria-pressed={history} onClick={toggle}><Icon name="history"/></button>
    <button className={gitCx("gMore")} aria-expanded={menu} title={strings.git.moreActions} onClick={()=>toggleMenu(!menu)}>•••</button>
   </div>
   {menu&&<div className={gitCx("gMenu")}>
    <button onClick={()=>{const next=!tree;setTree(next);localStorage.setItem("gitView",next?"tree":"list");toggleMenu(false)}}>{tree?strings.git.viewAsList:strings.git.viewAsTree}</button>
    <button onClick={()=>{toggleMenu(false);void refresh(true)}}>{strings.common.refresh}</button>
    <hr/>
    <button disabled={!s.upstream} onClick={()=>act("pull")}>{strings.git.pull}<kbd>Pull</kbd></button>
    <button disabled={!s.upstream} onClick={()=>act("pull",{mode:"rebase"})}>{strings.git.pullRebase}<kbd>Rebase</kbd></button>
    <button disabled={!s.branch||!s.oid} onClick={()=>s.upstream?act("push"):branchDialog("publish")}>{s.upstream?strings.git.push:strings.git.publishBranch}<kbd>Push</kbd></button>
    <button onClick={()=>act("fetch")}>{strings.git.fetch}<kbd>Fetch</kbd></button>
    <button disabled={!s.upstream} onClick={()=>act("sync")}>{strings.git.syncChanges("")}<kbd>Sync</kbd></button>
    <hr/>
    <button disabled={disabled||!s.upstream} onClick={()=>confirmCommit("push")}>{strings.git.commitAndPush}</button>
    <button disabled={disabled||!s.upstream} onClick={()=>confirmCommit("sync")}>{strings.git.commitAndSync}</button>
    <button disabled={!s.oid||conflicts||!!s.operation} onClick={()=>confirmCommit("amend")}>{strings.git.amendLast}</button>
    <button disabled={!s.oid||conflicts||!!s.operation} onClick={()=>confirmUndo()}>{strings.git.undoLast}</button>
    <hr/>
    <button disabled={!s.oid||!s.files.length||conflicts||!!s.operation} onClick={()=>act("stash")}>{strings.git.stash}<kbd>Stash</kbd></button>
    <button disabled={!stashes.length||conflicts||!!s.operation} onClick={()=>act("stashPop",{index:0,hash:stashes[0].hash})}>{strings.git.stashPop}<kbd>Stash Pop</kbd></button>
    <hr/><button onClick={()=>branchDialog("branches")}>{strings.git.branchesTitle}</button><button onClick={()=>branchDialog("remotes")}>{strings.git.remotesTitle}</button>
    <hr/><button disabled={!work.length} onClick={()=>act("stage")}>{strings.git.stageAll}</button>
    <button disabled={!staged.length} onClick={()=>act("unstage")}>{strings.git.unstageAll}</button>
    <button className={gitCx("negative")} disabled={!work.length} onClick={()=>discard(work,true)}>{strings.git.discardAll}</button>
   </div>}
  </div>
  <div className={gitCx("gWork")}>
   <div className={gitCx("gCommit")}>
    <textarea rows={2} value={msg} placeholder={strings.git.commitPlaceholder} aria-label={strings.git.commitPlaceholder} onChange={e=>draft(e.target.value)}/>
    <button className={gitCx("gPrimary"+(busyOp?" pending":""))} disabled={!!busyOp||(!sync&&disabled)} onClick={()=>sync?act("sync"):confirmCommit()}>
    <Icon name={busyOp||sync?"refresh":"check"}/>{busyText||(sync?strings.git.syncChanges(counts(s)):primaryLabel)}</button>
   </div>
   <div className={gitCx("gChanges")}>
    {s.operation&&<div className={gitCx("gRow gOpBar"+(conflicts?" conflict":""))}>
     <strong className={gitCx("clip")}>{opStatusText}</strong>
     <button className={gitCx("push")} disabled={!!busyOp} onClick={confirmAbort}>{strings.git.abortOp}</button>
     {!isMerge&&<button className={gitCx("yes")} disabled={!!busyOp||conflicts} onClick={()=>act("continue")}>{strings.git.continueOp}</button>}
    </div>}
    {conflicts&&!s.operation&&<div className={gitCx("gNote negative")}>{strings.git.conflictsHint}</div>}
    <ChangeList {...{project,act,discard,tree}} kind="merge" files={merge} revision={String(revision)} busy={!!busyOp} onContextMenu={openFileMenu}/>
    <ChangeList {...{project,act,discard,tree}} kind="staged" files={staged} revision={s.version} busy={!!busyOp} onContextMenu={openFileMenu}/>
    <ChangeList {...{project,act,discard,tree}} kind="work" files={work} revision={String(revision)} busy={!!busyOp} onContextMenu={openFileMenu}/>
   </div>
  </div>
  <GitStashes
   project={project}
   stashes={stashes}
   open={stashesOpen}
   toggle={()=>toggleStashes(v=>!v)}
   height={paneHeights.stash}
   dragging={draggingPane==="stash"}
   busy={!!busyOp}
   disabled={conflicts||!!s.operation}
   onApply={(index,entry)=>act("stashApply",{index,hash:entry.hash})}
   onPop={(index,entry)=>act("stashPop",{index,hash:entry.hash})}
   onDrop={confirmDropStash}
   onResizeStart={()=>startPaneResize("stash")}
   onResize={d=>movePaneResize("stash",d)}
   onResizeEnd={()=>endPaneResize("stash")}
   onStep={d=>stepPaneResize("stash",d)}
  />
  <GitHistory
   {...{project,toggle,notify}}
   open={history}
   status={s}
   height={paneHeights.history}
   dragging={draggingPane==="history"}
   onResizeStart={()=>startPaneResize("history")}
   onResize={d=>movePaneResize("history",d)}
   onResizeEnd={()=>endPaneResize("history")}
   onStep={d=>stepPaneResize("history",d)}
  />
  </>
 }
 return <div className={gitCx("gRoot")} ref={panel}>
 {error&&<div className={gitCx("gError")} role="alert"><button title={strings.git.closeAlert} onClick={()=>fail("")}>×</button>{error}</div>}
 <div className={gitCx("gBody"+(draggingPane?" gResizing":""))} ref={bodyRef} inert={!!busyOp}>{status?show(status):<div className={gitCx("gNote")}>{error?<button onClick={()=>void refresh(true)}>{strings.git.reloadRepo}</button>:strings.git.loadingRepo}</div>}</div>
 {ctxMenu&&status&&<FileContextMenu target={ctxMenu} root={status.root}
   onClose={()=>setCtxMenu(null)} onReveal={revealFileInExplorer} notify={notify}/>}
 {prompt&&<Modal prompt={prompt} close={()=>ask(undefined)}/>}
 {notice&&<div role="status" className="gToast">{notice}</div>}
 </div>
}
