(()=>{
Object.assign(paths,{git:'M6 3v12m0 0a3 3 0 1 0 .01 0M18 3a3 3 0 1 0 .01 0M18 9q0 9-9 9',minus:'M5 12h14',collapse:'M3 8V3h13M8 8h13v13H8zM12 14h5'})
const sets=[
 ['src/components/ChatView.tsx','src/components/MessageList.tsx','src/hooks/useScroll.ts','src/styles/main.css','src/App.tsx','src/main.tsx','tests/useScroll.test.ts','package.json','README.md','tsconfig.json'],
 ['src/sky.ts','src/shaders/clouds.glsl','src/shaders/sky.glsl','examples/index.html','package.json','README.md'],
 ['src/camera/Camera.ts','src/renderer/Renderer.ts','tests/render.test.ts','package.json','README.md']
]
const states=sets.map((files,p)=>({
 files,opened:new Set(['','src','src/components','src/hooks','src/shaders','src/camera','src/renderer','tests']),
 changes:new Map((p?[files[0]]:[files[1],files[2],files[6]]).map(f=>[f,f.startsWith('tests/')?'A':'M'])),
 staged:new Set(),msg:'',history:[],file:null
}))
const state=()=>states[current.p]
const dock=$('dock'), pane=$('pane')
let active='files',last=-1
const opened=new Set(['files','git'])
const tools={
 files:{label:'文件',symbol:'folder',render:tree},
 git:{label:'Git',symbol:'git',render:git}
}
function tree(s){
 function rows(dir,level){
  if(!s.opened.has(dir))return ''
  const prefix=dir?dir+'/':''
  const children=new Set(s.files.filter(f=>f.startsWith(prefix)).map(f=>f.slice(prefix.length).split('/')[0]))
  return [...children].map(name=>{
   const path=prefix+name,idx=s.files.indexOf(path),ext=name.split('.').pop()
   const symbol=idx<0?icon(s.opened.has(path)?'down':'right')+icon('folder'):
    '<b class="kind" data-ext="'+ext+'">'+({tsx:'⚛',ts:'TS',css:'#',json:'{}',md:'M↓',glsl:'◇',html:'<>'}[ext]||'·')+'</b>'
   return `<button class="entry ${s.file===path?'chosen':''}" style="padding-left:${7+level*16+(idx<0?0:19)}px" data-path="${path}">${symbol}<span>${name}</span>${mark(s,path)}</button>`+(idx<0?rows(path,level+1):'')
  }).join('')
 }
 return `<div class="section"><button data-path="">${icon(s.opened.has('')?'down':'right')}${projects[current.p]}</button><button class="push" title="折叠所有目录" id="collapse">${icon('collapse')}</button></div>${rows('',0)}${s.file?'<hr><div class="section">文件预览</div>'+preview(s.file):''}`
}
function mark(s,f){return s.changes.has(f)?'<b class="push '+(s.changes.get(f)==='A'?'green':'')+'">'+s.changes.get(f)+'</b>':''}
function preview(f){
 const samples={'useScroll.ts':'useLayoutEffect(() => {\n  const saved = positions.get(sessionId)\n  list.scrollTop = saved ?? list.scrollHeight\n}, [sessionId])','MessageList.tsx':'<MessageList sessionId={session.id} />','useScroll.test.ts':'it("恢复上次阅读位置", restoreScroll)','package.json':JSON.stringify({name:projects[current.p]},null,2),'README.md':'# '+projects[current.p]}
 return '<div class="faint">'+f+'</div><pre>'+esc(samples[f.split('/').pop()]||'暂无预览内容')+'</pre>'
}
function git(s){
 function group(staged){
  const list=[...s.changes.keys()].filter(f=>s.staged.has(f)===staged)
  return `<div class="section">${staged?'已暂存':'未暂存'} <small>${list.length}</small>${list.length?'<button class="push" data-all="'+Number(staged)+'">'+(staged?'全部取消':'全部暂存')+'</button>':''}</div>`+list.map(f=>`<div class="row"><button class="entry" style="min-width:0" data-path="${f}" title="${f}">${icon('file')}<span>${f.split('/').pop()}</span>${mark(s,f)}</button><button class="stage" data-stage="${f}" title="${staged?'取消暂存':'暂存'}">${icon(staged?'minus':'plus')}</button></div>${s.file===f?preview(f):''}`).join('')
 }
 return `<div class="section">${icon('git')} main <span class="push faint">模拟仓库</span></div><textarea id="message" placeholder="提交信息">${esc(s.msg)}</textarea><button class="yes" id="commit" ${s.staged.size&&s.msg.trim()?'':'disabled'}>${icon('check')}模拟提交</button>${group(true)}<hr>${group(false)}${s.history.length?'<hr><div class="section">本次提交</div>'+s.history.map(m=>'<p>'+esc(m)+'</p>').join(''):''}`
}
function draw(){
 const s=state()
 $('tabs').innerHTML=[...opened].map(id=>{
  const t=tools[id]
  return `<button data-tool="${id}" class="${active===id?'selected':''}">${icon(t.symbol)}${t.label}${id==='git'&&s.changes.size?'<small>'+s.changes.size+'</small>':''}</button>${active===id&&opened.size>1?'<button title="关闭标签" id="dismiss">×</button>':''}`
 }).join('')
 $('branch').innerHTML=icon('git')+' main <span class="push">'+s.changes.size+' 个更改</span>'
 pane.innerHTML=tools[active].render(s)
 $('picker').hidden=true
}
window.refreshDock=()=>{if(last!==current.p){last=current.p;draw()}}
function show(open){dock.hidden=!open;$('showDock').hidden=open;if(open)draw()}
$('showDock').onclick=()=>show(true)
$('hideDock').onclick=()=>show(false)
$('more').onclick=()=>{
 $('picker').innerHTML=Object.entries(tools).map(([id,t])=>'<button data-tool="'+id+'">'+icon(t.symbol)+t.label+(id===active?icon('check'):'')+'</button>').join('')+'<button disabled>'+icon('term')+'终端 <small class="push">计划中</small></button>'
 $('picker').hidden=!$('picker').hidden
}
document.addEventListener('click',e=>{if(!e.target.closest('#more'))$('picker').hidden=true})
document.addEventListener('keydown',e=>{if(e.key==='Escape'){if(!$('picker').hidden)$('picker').hidden=true;else if(innerWidth<=1040)show(false)}})
dock.oninput=e=>{
 if(e.target.id!=='message')return
 const s=state();s.msg=e.target.value;$('commit').disabled=!s.msg.trim()||!s.staged.size
}
dock.onclick=e=>{
 const b=e.target.closest('button')
 if(!b)return
 const s=state(),d=b.dataset
 if(d.tool){active=d.tool;opened.add(active)}
 else if(b.id==='dismiss'){opened.delete(active);active=[...opened][0]}
 else if(d.path!=null){
  if(s.files.includes(d.path))s.file=s.file===d.path?null:d.path
  else if(s.opened.has(d.path))s.opened.delete(d.path)
  else s.opened.add(d.path)
 }else if(b.id==='collapse')s.opened=new Set([''])
 else if(d.stage)s.staged.has(d.stage)?s.staged.delete(d.stage):s.staged.add(d.stage)
 else if(d.all)s.staged=d.all==='1'?new Set():new Set(s.changes.keys())
 else if(b.id==='commit'){
  s.history.unshift(s.msg);s.msg=''
  s.staged.forEach(f=>s.changes.delete(f));s.staged.clear()
 }else return
 draw()
 if(d.path&&active==='files'&&s.file===d.path)pane.lastElementChild.scrollIntoView({block:'nearest'})
}
const grip=$('grip')
grip.onpointerdown=e=>grip.setPointerCapture(e.pointerId)
grip.onpointermove=e=>{if(grip.hasPointerCapture(e.pointerId))dock.style.setProperty('--width',innerWidth-e.clientX+'px')}
window.refreshDock()
show(innerWidth>1040)
})()
matchMedia('(max-width:800px)').addEventListener('change', e=>document.body.classList.toggle('hide',e.matches))
