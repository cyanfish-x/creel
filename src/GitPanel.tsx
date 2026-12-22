import {useEffect,useRef,useState,type ReactNode} from "react";
import {Icon} from "./Icon";
import {Patch,GitHistory} from "./GitHistory";
import {git,groups,counts,fileName,buildTree,type Status,type Branches,type Change,type Operation,type Params,type TreeNode} from "./git";
import "./git.css";

type Props={project:number;activity:string;syncKey?:number;onStatus?:(status:Status|null)=>void;close:()=>void;drafts:Map<number,string>};
type Prompt={title:string;content:ReactNode;label?:string;danger?:boolean;accept?:(value:string)=>void;field?:string};
function Modal({prompt:p,close}:{prompt:Prompt;close:()=>void}){
 const dialog=useRef<HTMLDialogElement>(null);
 const [value,set]=useState(p.field??"");
 useEffect(()=>{dialog.current?.showModal()},[]);
 return <dialog className="gDialog" aria-label={p.title} ref={dialog} onCancel={close}>
 <div className="gRow"><strong>{p.title}</strong><button className="push" aria-label="关闭" onClick={close}>×</button></div>
 {p.field!==undefined&&<textarea aria-label="修改提交信息" value={value} onChange={e=>set(e.target.value)}/>}
 {p.content}
 {p.accept&&<div className="gRow gConfirm"><button onClick={close}>取消</button><button disabled={p.field!==undefined&&!value.trim()} className={p.danger?"danger":"yes"} onClick={()=>{close();p.accept?.(value)}}>{p.label}</button></div>}
 </dialog>
}
function ChangeList({project,files,staged=false,tree=false,revision,act,discard}:{project:number;files:Change[];staged?:boolean;tree?:boolean;revision:string;act:(op:Operation,params?:Params)=>void;discard:(files:Change[],all:boolean)=>void}){
 const [open,toggle]=useState(true);
 const [path,select]=useState("");
 const [closed,setClosed]=useState<Set<string>>(()=>new Set());
 const op=staged?"unstage":"stage",symbol=staged?"minus":"plus";
 if(!files.length)return null;
 function fold(dir:string){
  setClosed(prev=>{const next=new Set(prev);if(next.has(dir))next.delete(dir);else next.add(dir);return next});
 }
 function row(f:Change,depth=0){
  const code=f.conflict?"冲突":staged?f.index:f.work==="?"?"U":f.work;
  const locked=f.conflict||f.submodule||f.path.endsWith("/");
  return <div key={f.path}>
  <div className="gRow gFile">
  <button className="gEntry" style={depth?{paddingLeft:10+depth*14}:undefined} title={f.original?f.original+" → "+f.path:f.path} aria-expanded={path===f.path} onClick={()=>select(path===f.path?"":f.path)}>
  <Icon name="file"/><span className="clip">{fileName(f.path)}</span><b className={"push "+("AU".includes(code)?"positive":code==="D"||locked?"negative":"")}>{code}</b></button>
  {!staged&&!locked&&<button className="gDiscard" title={code==="U"?"移入回收站":"丢弃修改"} onClick={()=>discard([f],false)}><Icon name={code==="U"?"trash":"undo"}/></button>}
  <button disabled={locked} title={locked?"请在仓库中单独处理":staged?"取消暂存":"暂存"} onClick={()=>act(op,{path:f.path})}><Icon name={symbol}/></button></div>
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
 <div className="gRow gSection"><button aria-expanded={open} onClick={()=>toggle(!open)}><Icon name={open?"down":"right"}/>{staged?"已暂存":"更改"}<small>{files.length}</small></button>
 {!staged&&<button title="丢弃全部未暂存修改" onClick={()=>discard(files,true)}><Icon name="undo"/></button>}
 <button title={staged?"全部取消暂存":"全部暂存"} onClick={()=>act(op)}><Icon name={symbol}/></button></div>
 {open&&<div className="gList">{tree?nodes(buildTree(files)):files.map(f=>row(f))}</div>}
 </div>
}
function BranchList({data,branch,choose,remove}:{data:Branches;branch:string;choose:(op:Operation,name:string)=>void;remove:(name:string,hash:string)=>void}){
 const [name,set]=useState("");
 return <>
 <form className="gRow" onSubmit={e=>{e.preventDefault();choose("create",name.trim())}}>
 <input placeholder={"从 "+branch+" 新建分支"} aria-label="新分支名" value={name} onChange={e=>set(e.target.value)}/>
 <button className="yes" disabled={!name.trim()}>新建并切换</button></form>
 <div className="gNote">本地分支</div>
 {data.local.map(l=><div className="gRow" key={l.name}>
 <button className="gEntry" title={l.name} onClick={()=>choose("switch",l.name)}><Icon name={l.name===branch?"check":"git"}/><span className="clip">{l.name}</span></button>
 {l.name!==branch&&<button title="删除已合并分支" onClick={()=>remove(l.name,l.oid)}><Icon name="trash"/></button>}</div>)}
 <div className="gNote">远程分支</div>
 {data.remote.map(n=>{
 const local=n.slice(n.indexOf("/")+1),exists=data.local.some(l=>l.name===local);
 return <button className="gEntry" key={n} title={n} onClick={()=>choose(exists?"switch":"checkout",exists?local:n)}><Icon name="git"/><span className="clip">{n}</span><small className="push">{exists?"切换本地":"检出"}</small></button>
 })}
 </>
}

export function GitPanel({project,activity,syncKey=0,onStatus,drafts,close}:Props){
 const [status,setStatus]=useState<Status>();
 const [error,fail]=useState(""),[notice,notify]=useState("");
 const [busy,pending]=useState("");
 const [history,toggleHistory]=useState(false),[menu,toggleMenu]=useState(false);
 const [tree,setTree]=useState(()=>localStorage.getItem("gitView")==="tree");
 const [prompt,ask]=useState<Prompt>();
 const [msg,edit]=useState(drafts.get(project)??"");
 const [revision,bump]=useState(0);
 const seq=useRef(0),running=useRef(false),reading=useRef(false);
 const panel=useRef<HTMLDivElement>(null);
 function draft(text:string){edit(text);drafts.set(project,text)}
 async function refresh(manual=false){
   if(!manual&&(reading.current||running.current||prompt))return;
   const id=++seq.current;reading.current=true;
   if(manual){fail("");notify("")}
   try{
    const data=await git<Status>(project,"status");
    if(id===seq.current){setStatus(data);onStatus?.(data);bump(n=>n+1)}
   }catch(e){if(id===seq.current){setStatus(undefined);onStatus?.(null);fail(String(e))}}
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
 async function perform(label:string,action:()=>Promise<void>){
   if(running.current)return;
   running.current=true;pending(label);fail("");notify("");toggleMenu(false);ask(undefined);
   try{await action()}catch(e){fail(String(e)||"Git 操作失败")}
   finally{running.current=false;await refresh();pending("")}
 }
 const version=status?.version;
 function act(op:Operation,params:Params={},after?:"sync"|"push",onDone?:()=>void){
   const label=({sync:"正在同步",fetch:"正在获取",push:"正在推送",pull:"正在拉取",commit:"正在提交",amend:"正在修改提交",undo:"正在撤销"} as Partial<Record<Operation,string>>)[op]??"正在处理";
   void perform(label,async()=>{
     await git(project,op,{...params,version});
     if(op==="commit"||op==="amend")draft("");
     onDone?.();
     if(after){
       const next=await git<Status>(project,"status");
       if(next.branch!==status?.branch)throw new Error("已提交，分支已改变，未推送");
       try{await git(project,after,{version:next.version})}catch(e){throw new Error("已提交，远程操作失败。"+String(e))}
     }
     notify(({commit:"已提交",amend:"已修改提交",undo:"已撤销上次提交，更改保留在已暂存",fetch:"已获取远程更新",pull:"已拉取",push:"已推送",sync:"已同步",publish:"已发布分支",discard:"已丢弃修改"} as Partial<Record<Operation,string>>)[after??op]??"")
   })
 }
 function discard(files:Change[],all:boolean){
   const path=all?"":files[0].path;
   void perform("正在核对文件",async()=>{
    const proof=await git<string>(project,"previewDiscard",{path,version});
    ask({title:"丢弃 "+files.length+" 个文件的修改？",danger:true,label:"丢弃修改",
    content:files.map(f=><p key={f.path}>{f.path}<br/><small>{f.work==="?"?"移入系统回收站":"恢复到暂存区版本，未暂存修改将丢失"}</small></p>),
    accept:()=>act("discard",{path,proof})})
   })
 }
 function branchDialog(mode:"branches"|"remotes"|"publish"){
  void perform("读取分支",async()=>{
   const data=await git<Branches>(project,"branches");
   const upstream=status?.upstream??"";
   if(mode==="branches")ask({title:"分支管理",content:<BranchList data={data} branch={status!.branch||"HEAD"}
     choose={(op,name)=>act(op,{name})} remove={(name,hash)=>ask({title:"删除本地分支？",content:<p>{name} 仅在已合并时可删除，远程分支会保留。</p>,label:"删除",danger:true,accept:()=>act("delete",{name,hash})})}/>});
   else if(mode==="publish")ask({title:"发布分支",content:!data.remotes.length?<p>请先在仓库中配置远程地址。</p>:data.remotes.map(remote=>
     <button key={remote} className="gEntry" onClick={()=>act("publish",{remote})}>推送并关联 {remote}/{status!.branch}</button>)});
   else ask({title:"远程仓库",content:!data.remotes.length?<p>请先在仓库中配置远程地址。</p>:data.remotes.map(remote=>{
    const urls=data.remoteUrls?.[remote];
    const branches=data.remote.filter(n=>n.startsWith(remote+"/"));
    const isUpstream=!!upstream&&upstream.startsWith(remote+"/");
    return <div className="gRemote" key={remote}>
     <div className="gRow gRemoteHead">
      <strong>{remote}</strong>
      {isUpstream&&<em className="gTag">当前上游</em>}
      {urls?.fetch&&<button className="push" title="复制仓库地址" onClick={()=>navigator.clipboard.writeText(urls.fetch).then(()=>notify("已复制仓库地址"),()=>notify("无法访问剪贴板"))}><Icon name="copy"/></button>}
     </div>
     {urls?.fetch&&<div className="gRemoteUrl">{urls.fetch}</div>}
     {urls?.push&&urls.push!==urls.fetch&&<div className="gRemoteUrl"><small>推送</small>{urls.push}</div>}
     <div className="gRemoteBranches">
      {branches.length?branches.map(n=><div className={"gRow"+(n===upstream?" active":"")} key={n}><Icon name="git"/><span className="clip">{n}</span>{n===upstream&&<em className="push gTag">跟踪中</em>}</div>):<div className="gNote">暂无远程分支</div>}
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
   void perform("读取提交",async()=>{
    const previous=await git<string>(project,"message",{hash:s.oid});
    ask({title:"修改上次提交 · "+branch,label:"修改上次提交",field:previous,
     content:<><p>将替换 {s.oid.slice(0,7)}，已推送的提交可能产生分叉。</p>
      {staged.map(f=><div key={f.path}>{f.original&&f.original+" → "}{f.path}</div>)}</>,
     accept:value=>act("amend",{message:value})});
   });
  }
  function confirmUndo(){
   toggleMenu(false);
   void perform("读取提交",async()=>{
    const previous=await git<string>(project,"message",{hash:s.oid});
    const pushed=!!s.upstream&&s.ahead===0;
    ask({title:"撤销上次提交 · "+branch,label:"撤销提交",
     content:<><p>将撤销 <code>{s.oid.slice(0,7)}</code>，修改内容会保留在已暂存中。</p>
      {previous&&<p>{previous}</p>}
      {pushed&&<p className="negative">该提交可能已推送，撤销后历史会与远程分叉。</p>}</>,
     accept:()=>act("undo",{hash:s.oid},undefined,()=>{if(!msg.trim()&&previous)draft(previous)})});
   })
  }
  const toggle=()=>toggleHistory(!history);
  const diff=counts(s);
  const syncing=busy==="正在同步";
  return <>
  <div className="gRow gTop">
   <div className="gSplit">
    <button className="gBranch" title={s.root+" · "+branch} onClick={()=>branchDialog("branches")}><Icon name="git"/><span className="clip">{branch}</span><Icon name="down"/></button>
    <button className={"gSync"+(syncing?" pending":"")} disabled={!!busy||!s.branch||!s.oid} title={s.upstream?"同步更改"+(diff?" ("+diff+")":"")+" · "+s.upstream:s.branch?"发布分支并关联上游":"请先切换到本地分支"} onClick={()=>s.upstream?act("sync"):branchDialog("publish")}><Icon name="refresh"/>{s.upstream?(diff&&<span>{diff}</span>):(s.branch&&<span>未发布</span>)}</button>
   </div>
   <div className="gActions">
    <button title={history?"隐藏提交历史":"显示提交历史"} aria-pressed={history} onClick={toggle}><Icon name="history"/></button>
    <button className="gMore" aria-expanded={menu} title="更多 Git 操作" onClick={()=>toggleMenu(!menu)}>•••</button>
   </div>
   {menu&&<div className="gMenu">
    <button onClick={()=>{const next=!tree;setTree(next);localStorage.setItem("gitView",next?"tree":"list");toggleMenu(false)}}>{tree?"以列表形式查看":"以树形式查看"}</button>
    <button onClick={()=>{toggleMenu(false);void refresh(true)}}>刷新</button>
    <hr/>
    <button disabled={!s.upstream} onClick={()=>act("pull")}>拉取<kbd>Pull</kbd></button>
    <button disabled={!s.branch||!s.oid} onClick={()=>s.upstream?act("push"):branchDialog("publish")}>{s.upstream?"推送":"发布分支"}<kbd>Push</kbd></button>
    <button onClick={()=>act("fetch")}>获取<kbd>Fetch</kbd></button>
    <button disabled={!s.upstream} onClick={()=>act("sync")}>同步更改<kbd>Sync</kbd></button>
    <hr/>
    <button disabled={disabled||!s.upstream} onClick={()=>confirmCommit("push")}>提交并推送</button>
    <button disabled={disabled||!s.upstream} onClick={()=>confirmCommit("sync")}>提交并同步</button>
    <button disabled={!s.oid||conflicts} onClick={()=>confirmCommit("amend")}>修改上次提交</button>
    <button disabled={!s.oid||conflicts} onClick={()=>confirmUndo()}>撤销上次提交</button>
    <hr/><button onClick={()=>branchDialog("branches")}>分支管理</button><button onClick={()=>branchDialog("remotes")}>远程仓库</button>
    <hr/><button disabled={!work.length} onClick={()=>act("stage")}>全部暂存</button>
    <button disabled={!staged.length} onClick={()=>act("unstage")}>全部取消暂存</button>
    <button className="negative" disabled={!work.length} onClick={()=>discard(work,true)}>丢弃所有未暂存修改</button>
   </div>}
  </div>
  <div className="gWork">
   <div className="gCommit">
    <textarea rows={2} value={msg} placeholder="提交信息" aria-label="提交信息" onChange={e=>draft(e.target.value)}/>
    <button className={"gPrimary"+(busy?" pending":"")} disabled={!!busy||(!sync&&disabled)} onClick={()=>sync?act("sync"):confirmCommit()}>
    <Icon name={busy||sync?"refresh":"check"}/>{busy||(sync?"同步更改 "+counts(s):"提交"+(staged.length?" ("+staged.length+")":""))}</button>
   </div>
   <div className="gChanges">
    {conflicts&&<div className="gNote negative">存在冲突，请先在仓库中解决。</div>}
    {!s.files.length&&<div className="gClean"><Icon name="check"/> 工作区干净</div>}
    <ChangeList {...{project,act,discard,tree}} files={staged} staged revision={s.version}/>
    <ChangeList {...{project,act,discard,tree}} files={work} revision={String(revision)}/>
   </div>
  </div>
  <GitHistory {...{project,toggle,notify}} open={history} status={s}/>
  </>
 }
 return <div className="gitDock" ref={panel}>
 <div className="gGrip" onPointerDown={e=>e.currentTarget.setPointerCapture(e.pointerId)} onPointerMove={e=>{if(e.currentTarget.hasPointerCapture(e.pointerId))panel.current?.style.setProperty("--width",innerWidth-e.clientX+"px")}}/>
 <div className="gBar gRow"><span><Icon name="git"/> Git {!!status?.files.length&&<small>{status.files.length}</small>}</span></div>
 {error&&<div className="gError" role="alert"><button title="关闭提示" onClick={()=>fail("")}>×</button>{error}</div>}
 <div className="gBody" inert={!!busy}>{status?show(status):<div className="gNote">{error?<button onClick={()=>void refresh(true)}>重新读取仓库</button>:"读取仓库…"}</div>}</div>
 {prompt&&<Modal prompt={prompt} close={()=>ask(undefined)}/>}
 {notice&&<div role="status" className="gToast">{notice}</div>}
 </div>
}
