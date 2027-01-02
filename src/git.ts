import {invoke,isTauri} from "@tauri-apps/api/core";
import { makeCodedError } from "./errors";

export type Change={path:string;original:string|null;index:string;work:string;conflict:boolean;submodule:boolean};
export type Stash={hash:string;title:string;time:string;untracked:string|null};
export type RepoOperation=""|"merge"|"rebase"|"cherry-pick"|"revert";
export type Status={root:string;branch:string;oid:string;upstream:string;ahead:number;behind:number;version:string;operation?:RepoOperation;mergeMessage?:string;stashes?:Stash[];files:Change[]};
export type RemoteUrl={fetch:string;push:string};
export type Branches={local:{name:string;oid:string}[];remote:string[];remotes:string[];remoteUrls?:Record<string,RemoteUrl>};
export type Revision={hash:string;author:string;time:string;title:string;refs:string;outgoing?:boolean};
export type HistoryAuthor={name:string;count:number};
export type RevisionFile={path:string;add:string;del:string;untracked?:boolean};
export type ConflictChoice="current"|"incoming"|"both";
export type ConflictBlock={index:number;currentLabel:string;incomingLabel:string;baseLabel:string|null;beforeContext:string[];currentLines:string[];baseLines:string[]|null;incomingLines:string[];afterContext:string[]};
export type ConflictInfo={kind:"text"|"no_markers"|"missing"|"binary"|"too_large"|"malformed"|"unsupported"|"submodule";path:string;code:string;operation:RepoOperation;hasOurs:boolean;hasTheirs:boolean;proof:string;blocks:ConflictBlock[]};
export type Operation="status"|"branches"|"history"|"authors"|"files"|"diff"|"stash"|"stashPop"|"stashApply"|"stashDrop"|"stashFiles"|"stashDiff"|"conflicts"|"reveal"|"message"|"stage"|"unstage"|"previewDiscard"|"discard"|"resolve"|"continue"|"abort"|"commit"|"amend"|"undo"|"push"|"pull"|"publish"|"fetch"|"autoFetch"|"sync"|"create"|"switch"|"delete"|"checkout";
export type Params={version?:string;path?:string;staged?:boolean;hash?:string;message?:string;name?:string;remote?:string;limit?:number;proof?:string;mode?:string;index?:number;choice?:string;query?:string;author?:string};
export async function git<T>(project:number,op:Operation,params:Params={}){
 if(!isTauri())throw makeCodedError("DESKTOP_ONLY","This action is only available in the desktop app.");
 return invoke<T>("git",{project,request:{op,...params}});
}
export function groups(s:Status){
 const merge=s.files.filter(f=>f.conflict);
 const staged=s.files.filter(f=>f.index&&!f.conflict);
 const work=s.files.filter(f=>f.work&&!f.conflict);
 const conflicts=merge.length>0;
 const sync=!s.files.length&&!s.operation&&!!s.upstream&&(s.ahead>0||s.behind>0);
 return {merge,staged,work,conflicts,sync};
}
export function joinRepoPath(root:string,rel:string){
 const win=root.includes("\\");
 const sep=win?"\\":"/";
 const cleanRoot=root.replace(/[\\/]+$/,"");
 const cleanRel=rel.replace(/^[\\/]+/,"").replace(/[\\/]/g,sep);
 return cleanRoot+sep+cleanRel;
}
export function counts(s:Status){
 return [s.behind?s.behind+"↓":"",s.ahead?s.ahead+"↑":""].filter(Boolean).join(" ");
}
export const fileName=(path:string)=>path.split("/").at(-1);
export function parseStashTitle(title:string):{branch:string;message:string}{
 const wip=/^WIP on (.+?):\s+[0-9a-f]{7,}\s*(.*)$/i.exec(title);
 if(wip)return {branch:wip[1],message:wip[2].trim()};
 const custom=/^On (.+?):\s*(.*)$/i.exec(title);
 if(custom)return {branch:custom[1],message:custom[2].trim()};
 return {branch:"",message:title};
}
export function formatRelativeTime(unixSeconds:string,locale:string,nowMs=Date.now()):string{
 const sec=Number(unixSeconds);
 if(!Number.isFinite(sec)||sec<=0)return "";
 const diff=Math.round((sec*1000-nowMs)/1000);
 const abs=Math.abs(diff);
 if(abs>=7*86400)return new Date(sec*1000).toLocaleDateString(locale);
 const rtf=new Intl.RelativeTimeFormat(locale,{numeric:"auto"});
 if(abs<60)return rtf.format(diff,"second");
 if(abs<3600)return rtf.format(Math.round(diff/60),"minute");
 if(abs<86400)return rtf.format(Math.round(diff/3600),"hour");
 return rtf.format(Math.round(diff/86400),"day");
}
export const PANE_HEADER_HEIGHT=38;
export const MIN_PANE_HEIGHT=108;
export const MIN_WORK_HEIGHT=132;
export function clampPaneHeight(desired:number,bodyHeight:number,topHeight:number,otherOccupied:number,minPane=MIN_PANE_HEIGHT,minWork=MIN_WORK_HEIGHT):number{
 if(!bodyHeight)return Math.round(Math.max(minPane,desired));
 const available=Math.max(PANE_HEADER_HEIGHT,bodyHeight-topHeight-otherOccupied-minWork);
 const floor=Math.min(minPane,available);
 return Math.round(Math.max(floor,Math.min(desired,available)));
}
export function resolvePaneHeights(opts:{bodyHeight:number;topHeight:number;hasStashes:boolean;stashesOpen:boolean;stashHeight:number;historyOpen:boolean;historyHeight:number}):{stash:number;history:number}{
 const {bodyHeight,topHeight,hasStashes,stashesOpen,stashHeight,historyOpen,historyHeight}=opts;
 const sOpen=hasStashes&&stashesOpen;
 const hOpen=historyOpen;
 if(!bodyHeight)return {stash:Math.max(MIN_PANE_HEIGHT,Math.round(stashHeight)),history:Math.max(MIN_PANE_HEIGHT,Math.round(historyHeight))};
 const closedCount=(hasStashes&&!sOpen?1:0)+(!hOpen?1:0);
 const available=Math.max(0,bodyHeight-topHeight-MIN_WORK_HEIGHT-closedCount*PANE_HEADER_HEIGHT);
 if(sOpen&&hOpen){
  const desiredS=Math.max(MIN_PANE_HEIGHT,stashHeight);
  const desiredH=Math.max(MIN_PANE_HEIGHT,historyHeight);
  if(desiredS+desiredH<=available)return {stash:Math.round(desiredS),history:Math.round(desiredH)};
  const minSum=MIN_PANE_HEIGHT*2;
  if(available<=minSum){
   const half=Math.max(PANE_HEADER_HEIGHT,Math.floor(available/2));
   return {stash:half,history:half};
  }
  const ratio=desiredS/(desiredS+desiredH);
  const s=Math.round(Math.max(MIN_PANE_HEIGHT,Math.min(available-MIN_PANE_HEIGHT,available*ratio)));
  return {stash:s,history:available-s};
 }
 if(sOpen)return {stash:Math.round(Math.max(PANE_HEADER_HEIGHT,Math.min(Math.max(MIN_PANE_HEIGHT,stashHeight),available))),history:historyHeight};
 if(hOpen)return {stash:stashHeight,history:Math.round(Math.max(PANE_HEADER_HEIGHT,Math.min(Math.max(MIN_PANE_HEIGHT,historyHeight),available)))};
 return {stash:stashHeight,history:historyHeight};
}
export type TreeNode={kind:"dir";name:string;path:string;children:TreeNode[]}|{kind:"file";name:string;file:Change};
export function buildTree(files:Change[]):TreeNode[]{
 type Dir={dirs:Map<string,Dir>;files:Change[];name:string;path:string};
 const root:Dir={dirs:new Map(),files:[],name:"",path:""};
 for(const file of files){
  const parts=file.path.split("/").filter(Boolean);
  if(!parts.pop())continue;
  let cur=root,path="";
  for(const part of parts){
   path=path?path+"/"+part:part;
   let next=cur.dirs.get(part);
   if(!next){next={dirs:new Map(),files:[],name:part,path};cur.dirs.set(part,next)}
   cur=next;
  }
  cur.files.push(file);
 }
 const cmp=(a:string,b:string)=>a.localeCompare(b);
 const compact=(dir:Dir):TreeNode[]=>[
  ...[...dir.dirs.values()].sort((a,b)=>cmp(a.name,b.name)).map<TreeNode>(d=>{
   let cur=d,name=cur.name;
   while(cur.dirs.size===1&&!cur.files.length){[cur]=cur.dirs.values();name+="/"+cur.name}
   return {kind:"dir",name,path:cur.path,children:compact(cur)};
  }),
  ...dir.files.slice().sort((a,b)=>cmp(fileName(a.path)??a.path,fileName(b.path)??b.path)).map<TreeNode>(file=>({kind:"file",name:fileName(file.path)??file.path,file})),
 ];
 return compact(root);
}

