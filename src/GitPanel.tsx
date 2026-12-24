import {useEffect,useRef,useState,type ReactNode} from "react";
import {formatError} from "./errors";
import {useStrings} from "./i18n";
import type {Strings} from "./locales/en";
import {Icon} from "./Icon";
import {Patch,GitHistory} from "./GitHistory";
import {git,groups,counts,fileName,buildTree,type Status,type Branches,type Change,type Operation,type Params,type TreeNode} from "./git";
import "./git.css";

type Props={project:number;activity:string;syncKey?:number;onStatus?:(status:Status|null)=>void;onDraftChange?:(project:number,text:string)=>void;close:()=>void;drafts:Map<number,string>};
type Prompt={title:string;content:ReactNode;label?:string;danger?:boolean;accept?:(value:string)=>void;field?:string};
type BusyOp="sync"|"fetch"|"push"|"pull"|"commit"|"amend"|"undo"|"check"|"branches"|"commitRead"|"other"|"";
const BUSY_OP_MAP:Partial<Record<Operation,Exclude<BusyOp,"">>>={
 sync:"sync",
 fetch:"fetch",
 push:"push",
 pull:"pull",
 commit:"commit",
 amend:"amend",
 undo:"undo",
};
const DONE_MESSAGE_KEY:Partial<Record<Operation,keyof Strings["git"]["done"]>>={
 commit:"commit",
 amend:"amend",
 undo:"undo",
 fetch:"fetch",
 pull:"pull",
 push:"push",
 sync:"sync",
 publish:"publish",
 discard:"discard",
};
function Modal({prompt:p,close}:{prompt:Prompt;close:()=>void}){
 const s=useStrings();
 const dialog=useRef<HTMLDialogElement>(null);
 const [value,set]=useState(p.field??"");
 useEffect(()=>{dialog.current?.showModal()},[]);
 return <dialog className="gDialog" aria-label={p.title} ref={dialog} onCancel={close}>
 <div className="gRow"><strong>{p.title}</strong><button className="push" aria-label={s.common.close} onClick={close}>×</button></div>
 {p.field!==undefined&&<textarea aria-label={s.git.editCommitMsg} value={value} onChange={e=>set(e.target.value)}/>}
 {p.content}
 {p.accept&&<div className="gRow gConfirm"><button onClick={close}>{s.common.cancel}</button><button disabled={p.field!==undefined&&!value.trim()} className={p.danger?"danger":"yes"} onClick={()=>{close();p.accept?.(value)}}>{p.label}</button></div>}
 </dialog>
}
function ChangeList({project,files,staged=false,tree=false,revision,act,discard}:{project:number;files:Change[];staged?:boolean;tree?:boolean;revision:string;act:(op:Operation,params?:Params)=>void;discard:(files:Change[],all:boolean)=>void}){
 const s=useStrings();
 const [open,toggle]=useState(true);
 const [path,select]=useState("");
 const [closed,setClosed]=useState<Set<string>>(()=>new Set());
 const op=staged?"unstage":"stage",symbol=staged?"minus":"plus";
 if(!files.length)return null;
 function fold(dir:string){
  setClosed(prev=>{const next=new Set(prev);if(next.has(dir))next.delete(dir);else next.add(dir);return next});
 }
 function row(f:Change,depth=0){
  const code=f.conflict?s.git.conflict:staged?f.index:f.work==="?"?"U":f.work;
  const locked=f.conflict||f.submodule||f.path.endsWith("/");
  return <div key={f.path}>
  <div className="gRow gFile">
  <button className="gEntry" style={depth?{paddingLeft:10+depth*14}:undefined} title={f.original?f.original+" → "+f.path:f.path} aria-expanded={path===f.path} onClick={()=>select(path===f.path?"":f.path)}>
  <Icon name="file"/><span className="clip">{fileName(f.path)}</span><b className={"push "+("AU".includes(code)?"positive":code==="D"||locked?"negative":"")}>{code}</b></button>
  {!staged&&!locked&&<button className="gDiscard" title={code==="U"?s.git.moveToTrash:s.git.discardChanges} onClick={()=>discard([f],false)}><Icon name={code==="U"?"trash":"undo"}/></button>}
  <button disabled={locked} title={locked?s.git.handleManually:staged?s.git.unstage:s.git.stage} onClick={()=>act(op,{path:f.path})}><Icon name={symbol}/></button></div>
  {path===f.path&&<Patch {...{project,path,staged,revision}}/>}
  </div>
 }
 function nodes(list:TreeNode[],depth=0):ReactNode{
  return list.map(n=>{
   if(n.kind==="file")return row(n.file,depth);
   const expanded=!closed.has(n.path);
   return <div key={"dir:"+n.path}>
   <button className="gEntry gDir" style={{paddingLeft:6+depth*14}} title={n.path} aria-expanded={expanded} onClick={()=>fold(n.path)}>
   <Icon name={expanded?"down":"right"}/><Icon name="folder"/><span className="clip">{n.name}</span></button>
   {expanded&&nodes(n.children,depth+1)}
   </div>
  });
 }
 return <div className={"gGroup"+(open?" open":"")}>
 <div className="gRow gSection"><button aria-expanded={open} onClick={()=>toggle(!open)}><Icon name={open?"down":"right"}/>{staged?s.git.staged:s.git.changes}<small>{files.length}</small></button>
 {!staged&&<button title={s.git.discardAll} onClick={()=>discard(files,true)}><Icon name="undo"/></button>}
 <button title={staged?s.git.unstageAll:s.git.stageAll} onClick={()=>act(op)}><Icon name={symbol}/></button></div>
 {open&&<div className="gList">{tree?nodes(buildTree(files)):files.map(f=>row(f))}</div>}
 </div>
}
function BranchList({data,branch,choose,remove}:{data:Branches;branch:string;choose:(op:Operation,name:string)=>void;remove:(name:string,hash:string)=>void}){
 const s=useStrings();
 const [name,set]=useState("");
 return <>
 <form className="gRow" onSubmit={e=>{e.preventDefault();choose("create",name.trim())}}>
 <input placeholder={s.git.newBranchPlaceholder(branch)} aria-label={s.git.newBranchAria} value={name} onChange={e=>set(e.target.value)}/>
 <button className="yes" disabled={!name.trim()}>{s.git.createAndSwitch}</button></form>
 <div className="gNote">{s.git.localBranches}</div>
 {data.local.map(l=><div className="gRow" key={l.name}>
 <button className="gEntry" title={l.name} onClick={()=>choose("switch",l.name)}><Icon name={l.name===branch?"check":"git"}/><span className="clip">{l.name}</span></button>
 {l.name!==branch&&<button title={s.git.deleteMergedBranch} onClick={()=>remove(l.name,l.oid)}><Icon name="trash"/></button>}</div>)}
 <div className="gNote">{s.git.remoteBranches}</div>
 {data.remote.map(n=>{
 const local=n.slice(n.indexOf("/")+1),exists=data.local.some(l=>l.name===local);
 return <button className="gEntry" key={n} title={n} onClick={()=>choose(exists?"switch":"checkout",exists?local:n)}><Icon name="git"/><span className="clip">{n}</span><small className="push">{exists?s.git.switchLocal:s.git.checkout}</small></button>
 })}
 </>
}

export function GitPanel({project,activity,syncKey=0,onStatus,onDraftChange,drafts,close}:Props){
 const strings=useStrings();
 const [status,setStatus]=useState<Status>();
 const [error,fail]=useState(""),[notice,notify]=useState("");
 const [busyOp,setBusyOp]=useState<BusyOp>("");
 const [history,toggleHistory]=useState(false),[menu,toggleMenu]=useState(false);
 const [tree,setTree]=useState(()=>localStorage.getItem("gitView")==="tree");
 const [prompt,ask]=useState<Prompt>();
 const [msg,edit]=useState(drafts.get(project)??"");
 const [revision,bump]=useState(0);
 const seq=useRef(0),running=useRef(false),reading=useRef(false);
 const panel=useRef<HTMLDivElement>(null);
 function draft(text:string){edit(text);drafts.set(project,text);onDraftChange?.(project,text)}
 async function refresh(manual=false){
   if(!manual&&(reading.current||running.current||prompt))return;
   const id=++seq.current;reading.current=true;
   if(manual){fail("");notify("")}
   try{
    const data=await git<Status>(project,"status");
    if(id===seq.current){setStatus(data);onStatus?.(data);bump(n=>n+1)}
   }catch(e){if(id===seq.current){setStatus(undefined);onStatus?.(null);fail(formatError(e,strings.errors))}}
   finally{if(id===seq.current)reading.current=false}
 }
 useEffect(()=>{
   void refresh();
   const focus=()=>{if(!document.hidden)void refresh()};
   window.addEventListener("focus",focus);
   const timer=setInterval(()=>{if(document.hasFocus()&&panel.current?.offsetWidth)focus()},6000);
   return ()=>{window.removeEventListener("focus",focus);clearInterval(timer)}
 },[activity,prompt,syncKey]);
 useEffect(()=>{
   if(!notice)return;
   const id=setTimeout(()=>notify(""),3000);
   return ()=>clearTimeout(id)
 },[notice]);
 useEffect(()=>{
   function key(e:KeyboardEvent){
    if(e.key!=="Escape"||prompt)return;
    if(menu)toggleMenu(false);
    else if(innerWidth<=1040)close()
   }
   function outside(e:PointerEvent){if(!(e.target as Element).closest(".gMenu,.gMore"))toggleMenu(false)}
   document.addEventListener("keydown",key);document.addEventListener("pointerdown",outside);
   return ()=>{document.removeEventListener("keydown",key);document.removeEventListener("pointerdown",outside)}
 },[menu,prompt,close]);
 async function perform(op:Exclude<BusyOp,"">,action:()=>Promise<void>){
   if(running.current)return;
   running.current=true;setBusyOp(op);fail("");notify("");toggleMenu(false);ask(undefined);
   try{await action()}catch(e){fail(formatError(e,strings.errors)||strings.git.opFailed)}
   finally{running.current=false;await refresh();setBusyOp("")}
 }
 const version=status?.version;
 function act(op:Operation,params:Params={},after?:"sync"|"push",onDone?:()=>void){
   const busyKey=BUSY_OP_MAP[op]??"other";
   void perform(busyKey,async()=>{
     await git(project,op,{...params,version});
     if(op==="commit"||op==="amend")draft("");
     onDone?.();
     if(after){
       const next=await git<Status>(project,"status");
       if(next.branch!==status?.branch)throw new Error(strings.git.committedBranchChanged);
       try{await git(project,after,{version:next.version})}catch(e){throw new Error(strings.git.committedRemoteFailed(formatError(e,strings.errors)))}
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
     <button key={remote} className="gEntry" onClick={()=>act("publish",{remote})}>{strings.git.pushAndTrack(remote,status!.branch)}</button>)});
   else ask({title:strings.git.remotesTitle,content:!data.remotes.length?<p>{strings.git.noRemotes}</p>:data.remotes.map(remote=>{
    const urls=data.remoteUrls?.[remote];
    const branches=data.remote.filter(n=>n.startsWith(remote+"/"));
    const isUpstream=!!upstream&&upstream.startsWith(remote+"/");
    return <div className="gRemote" key={remote}>
     <div className="gRow gRemoteHead">
      <strong>{remote}</strong>
      {isUpstream&&<em className="gTag">{strings.git.currentUpstream}</em>}
      {urls?.fetch&&<button className="push" title={strings.git.copyRemoteUrl} onClick={()=>navigator.clipboard.writeText(urls.fetch).then(()=>notify(strings.git.copiedRemoteUrl),()=>notify(strings.gitHistory.clipboardDenied))}><Icon name="copy"/></button>}
     </div>
     {urls?.fetch&&<div className="gRemoteUrl">{urls.fetch}</div>}
     {urls?.push&&urls.push!==urls.fetch&&<div className="gRemoteUrl"><small>{strings.git.pushLabel}</small>{urls.push}</div>}
     <div className="gRemoteBranches">
      {branches.length?branches.map(n=><div className={"gRow"+(n===upstream?" active":"")} key={n}><Icon name="git"/><span className="clip">{n}</span>{n===upstream&&<em className="push gTag">{strings.git.tracking}</em>}</div>):<div className="gNote">{strings.git.noRemoteBranches}</div>}
     </div>
    </div>;
   })});
  })
 }
 function show(s:Status){
  const {staged,work,conflicts,sync}=groups(s);
  const disabled=!staged.length||!msg.trim()||conflicts;
  const branch=s.branch||"HEAD · "+s.oid.slice(0,7);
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
      {pushed&&<p className="negative">{strings.git.undoPushedWarn}</p>}</>,
     accept:()=>act("undo",{hash:s.oid},undefined,()=>{if(!msg.trim()&&previous)draft(previous)})});
   })
  }
  const toggle=()=>toggleHistory(!history);
  const diff=counts(s);
  const syncing=busyOp==="sync";
  const busyText=busyOp?strings.git.busy[busyOp]:"";
  return <>
  <div className="gRow gTop">
   <div className="gSplit">
    <button className="gBranch" title={s.root+" · "+branch} onClick={()=>branchDialog("branches")}><Icon name="git"/><span className="clip">{branch}</span><Icon name="down"/></button>
    <button className={"gSync"+(syncing?" pending":"")} disabled={!!busyOp||!s.branch||!s.oid} title={s.upstream?strings.git.syncChanges(diff)+" · "+s.upstream:s.branch?strings.git.publishAndTrack:strings.git.switchLocalFirst} onClick={()=>s.upstream?act("sync"):branchDialog("publish")}><Icon name="refresh"/>{s.upstream?(diff&&<span>{diff}</span>):(s.branch&&<span>{strings.git.unpublished}</span>)}</button>
   </div>
   <div className="gActions">
    <button title={history?strings.git.hideHistory:strings.git.showHistory} aria-pressed={history} onClick={toggle}><Icon name="history"/></button>
    <button className="gMore" aria-expanded={menu} title={strings.git.moreActions} onClick={()=>toggleMenu(!menu)}>•••</button>
   </div>
   {menu&&<div className="gMenu">
    <button onClick={()=>{const next=!tree;setTree(next);localStorage.setItem("gitView",next?"tree":"list");toggleMenu(false)}}>{tree?strings.git.viewAsList:strings.git.viewAsTree}</button>
    <button onClick={()=>{toggleMenu(false);void refresh(true)}}>{strings.common.refresh}</button>
    <hr/>
    <button disabled={!s.upstream} onClick={()=>act("pull")}>{strings.git.pull}<kbd>Pull</kbd></button>
    <button disabled={!s.branch||!s.oid} onClick={()=>s.upstream?act("push"):branchDialog("publish")}>{s.upstream?strings.git.push:strings.git.publishBranch}<kbd>Push</kbd></button>
    <button onClick={()=>act("fetch")}>{strings.git.fetch}<kbd>Fetch</kbd></button>
    <button disabled={!s.upstream} onClick={()=>act("sync")}>{strings.git.syncChanges("")}<kbd>Sync</kbd></button>
    <hr/>
    <button disabled={disabled||!s.upstream} onClick={()=>confirmCommit("push")}>{strings.git.commitAndPush}</button>
    <button disabled={disabled||!s.upstream} onClick={()=>confirmCommit("sync")}>{strings.git.commitAndSync}</button>
    <button disabled={!s.oid||conflicts} onClick={()=>confirmCommit("amend")}>{strings.git.amendLast}</button>
    <button disabled={!s.oid||conflicts} onClick={()=>confirmUndo()}>{strings.git.undoLast}</button>
    <hr/><button onClick={()=>branchDialog("branches")}>{strings.git.branchesTitle}</button><button onClick={()=>branchDialog("remotes")}>{strings.git.remotesTitle}</button>
    <hr/><button disabled={!work.length} onClick={()=>act("stage")}>{strings.git.stageAll}</button>
    <button disabled={!staged.length} onClick={()=>act("unstage")}>{strings.git.unstageAll}</button>
    <button className="negative" disabled={!work.length} onClick={()=>discard(work,true)}>{strings.git.discardAll}</button>
   </div>}
  </div>
  <div className="gWork">
   <div className="gCommit">
    <textarea rows={2} value={msg} placeholder={strings.git.commitPlaceholder} aria-label={strings.git.commitPlaceholder} onChange={e=>draft(e.target.value)}/>
    <button className={"gPrimary"+(busyOp?" pending":"")} disabled={!!busyOp||(!sync&&disabled)} onClick={()=>sync?act("sync"):confirmCommit()}>
    <Icon name={busyOp||sync?"refresh":"check"}/>{busyText||(sync?strings.git.syncChanges(counts(s)):strings.git.commit+(staged.length?" ("+staged.length+")":""))}</button>
   </div>
   <div className="gChanges">
    {conflicts&&<div className="gNote negative">{strings.git.conflictsHint}</div>}
    {!s.files.length&&<div className="gClean"><Icon name="check"/> {strings.git.cleanTree}</div>}
    <ChangeList {...{project,act,discard,tree}} files={staged} staged revision={s.version}/>
    <ChangeList {...{project,act,discard,tree}} files={work} revision={String(revision)}/>
   </div>
  </div>
  <GitHistory {...{project,toggle,notify}} open={history} status={s}/>
  </>
 }
 return <div className="gRoot" ref={panel}>
 {error&&<div className="gError" role="alert"><button title={strings.git.closeAlert} onClick={()=>fail("")}>×</button>{error}</div>}
 <div className="gBody" inert={!!busyOp}>{status?show(status):<div className="gNote">{error?<button onClick={()=>void refresh(true)}>{strings.git.reloadRepo}</button>:strings.git.loadingRepo}</div>}</div>
 {prompt&&<Modal prompt={prompt} close={()=>ask(undefined)}/>}
 {notice&&<div role="status" className="gToast">{notice}</div>}
 </div>
}
