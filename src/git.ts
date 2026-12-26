import {invoke,isTauri} from "@tauri-apps/api/core";
import { makeCodedError } from "./errors";

export type Change={path:string;original:string|null;index:string;work:string;conflict:boolean;submodule:boolean};
export type RepoOperation=""|"merge"|"rebase"|"cherry-pick"|"revert";
export type Status={root:string;branch:string;oid:string;upstream:string;ahead:number;behind:number;version:string;operation?:RepoOperation;files:Change[]};
export type RemoteUrl={fetch:string;push:string};
export type Branches={local:{name:string;oid:string}[];remote:string[];remotes:string[];remoteUrls?:Record<string,RemoteUrl>};
export type Revision={hash:string;author:string;time:string;title:string;refs:string};
export type RevisionFile={path:string;add:string;del:string};
export type ConflictChoice="current"|"incoming"|"both";
export type ConflictBlock={index:number;currentLabel:string;incomingLabel:string;baseLabel:string|null;beforeContext:string[];currentLines:string[];baseLines:string[]|null;incomingLines:string[];afterContext:string[]};
export type ConflictInfo={kind:"text"|"no_markers"|"missing"|"binary"|"too_large"|"malformed"|"unsupported"|"submodule";path:string;code:string;operation:RepoOperation;hasOurs:boolean;hasTheirs:boolean;proof:string;blocks:ConflictBlock[]};
export type Operation="status"|"branches"|"history"|"files"|"diff"|"conflicts"|"reveal"|"message"|"stage"|"unstage"|"previewDiscard"|"discard"|"resolve"|"continue"|"abort"|"commit"|"amend"|"undo"|"push"|"pull"|"publish"|"fetch"|"sync"|"create"|"switch"|"delete"|"checkout";
export type Params={version?:string;path?:string;staged?:boolean;hash?:string;message?:string;name?:string;remote?:string;limit?:number;proof?:string;mode?:string;index?:number;choice?:string};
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

