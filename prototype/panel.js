(()=>{
Object.assign(paths,{git:'M6 3v12m0 0a3 3 0 1 0 .01 0M18 3a3 3 0 1 0 .01 0M18 9q0 9-9 9',minus:'M5 12h14',collapse:'M3 8V3h13M8 8h13v13H8zM12 14h5'})
const sets=[
 ['src/components/ChatView.tsx','src/components/MessageList.tsx','src/hooks/useScroll.ts','src/styles/main.css','src/App.tsx','src/main.tsx','tests/useScroll.test.ts','package.json','README.md','tsconfig.json'],
 ['src/sky.ts','src/shaders/clouds.glsl','src/shaders/sky.glsl','examples/index.html','package.json','README.md'],
 ['src/camera/Camera.ts','src/renderer/Renderer.ts','tests/render.test.ts','package.json','README.md']
]
const states=sets.map((files,p)=>({
 files,opened:new Set(['','src','src/components','src/hooks','src/shaders','src/camera','src/renderer','tests']),
 ...gitPanel.init(files,p),file:null
}))
const state=()=>states[current.p]
const dock=$('dock'), pane=$('pane')
let active='git',last=-1
const opened=new Set(['files','git'])
const tools={
 files:{label:'文件',symbol:'folder',render:tree},
 git:{label:'Git',symbol:'git',render:gitPanel.render}
}
function overlay(s){return pane.clientWidth-24 < (s.file?460:320)}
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
 const floating=overlay(s),visible=floating?s.floatOpen:!s.treeHidden
 return `<div class="section"><button class="push" id="toggleTree" aria-pressed="${!!visible}" title="目录树">☰</button></div><div class="fileLayout ${floating?'floating':''} ${visible?'':'closed'}"><div class="fileList"><div class="section"><button data-path="">${icon(s.opened.has('')?'down':'right')}${projects[current.p]}</button><button class="push" title="折叠所有目录" id="collapse">${icon('collapse')}</button></div>${rows('',0)}</div><div class="filePreview">${s.file?preview(s.file):'打开文件　Ctrl+P'}</div></div>`
}
function mark(s,f){return s.changes.has(f)?'<b class="push '+(s.changes.get(f)==='A'?'green':'')+'">'+s.changes.get(f)+'</b>':''}
function preview(f){
 const samples={'useScroll.ts':'useLayoutEffect(() => {\n  const saved = positions.get(sessionId)\n  list.scrollTop = saved ?? list.scrollHeight\n}, [sessionId])','MessageList.tsx':'<MessageList sessionId={session.id} />','useScroll.test.ts':'it("恢复上次阅读位置", restoreScroll)','package.json':JSON.stringify({name:projects[current.p]},null,2),'README.md':'# '+projects[current.p]}
 return '<div class="faint">'+f+'</div><pre>'+esc(samples[f.split('/').pop()]||'暂无预览内容')+'</pre>'
}
function draw(){
 const s=state()
 $('tabs').innerHTML=[...opened].map(id=>{
  const t=tools[id]
  return `<button data-tool="${id}" class="${active===id?'selected':''}">${icon(t.symbol)}${t.label}${id==='git'&&s.changes.size?'<small>'+s.changes.size+'</small>':''}</button>${active===id&&opened.size>1?'<button title="关闭标签" id="dismiss">×</button>':''}`
 }).join('')
 $('branch').hidden=active==='git'
 $('branch').innerHTML=icon('git')+'<span class="branchName">'+esc(s.branch)+'</span><span class="push">模拟仓库 · '+s.changes.size+' 个更改</span>'
 const scrolls=['.gitWork','.historyList','.fileList'].map(selector=>[selector,pane.querySelector(selector)?.scrollTop])
 pane.innerHTML=tools[active].render(s)
 if(last===current.p)for(const [selector,top] of scrolls){
  const list=pane.querySelector(selector)
  if(list&&top)list.scrollTop=top
 }
 $('picker').hidden=true
}
window.refreshDock=()=>{if(last!==current.p){pane.scrollTop=0;draw();last=current.p}}
function show(open){dock.hidden=!open;$('showDock').hidden=open;if(open)draw()}
$('showDock').onclick=()=>show(true)
$('hideDock').onclick=()=>show(false)
$('more').onclick=()=>{
 $('picker').innerHTML=Object.entries(tools).map(([id,t])=>'<button data-tool="'+id+'">'+icon(t.symbol)+t.label+(id===active?icon('check'):'')+'</button>').join('')+'<button disabled>'+icon('term')+'终端 <small class="push">计划中</small></button>'
 $('picker').hidden=!$('picker').hidden
}
function dismissTree(){
 if(active!=='files'||!state().floatOpen)return false
 state().floatOpen=false;draw();return true
}
new ResizeObserver(()=>{
 const layout=pane.querySelector('.fileLayout')
 if(layout&&layout.classList.contains('floating')!==overlay(state())){state().floatOpen=false;draw()}
}).observe(pane)
document.addEventListener('pointerdown',e=>{if(!e.target.closest('#toggleTree,.fileList'))dismissTree()})
document.addEventListener('click',e=>{if(!e.target.closest('#more'))$('picker').hidden=true})
document.addEventListener('keydown',e=>{if(e.key==='Escape'){if(dismissTree())return;if(document.querySelector('dialog[open]'))return;else if(!$('picker').hidden)$('picker').hidden=true;else if(innerWidth<=1040)show(false)}})
dock.oninput=e=>{
 if(e.target.id!=='message')return
 const s=state();s.msg=e.target.value;gitPanel.updateCommit(s)
}
dock.onclick=e=>{
 const b=e.target.closest('button')
 if(!b)return
 const s=state(),d=b.dataset
 if(d.tool){active=d.tool;opened.add(active)}
 else if(b.id==='toggleTree'){if(overlay(s))s.floatOpen=!s.floatOpen;else s.treeHidden=!s.treeHidden}
 else if(b.id==='dismiss'){opened.delete(active);active=[...opened][0]}
 else if(d.path!=null){
  if(s.files.includes(d.path)){s.file=d.path;s.floatOpen=false}
  else if(s.opened.has(d.path))s.opened.delete(d.path)
  else s.opened.add(d.path)
 }else if(b.id==='collapse')s.opened=new Set([''])
 else if(active==='git')return gitPanel.click(s,b,draw)
 else return
 draw()
 if(d.path&&active==='files'&&s.file===d.path)pane.lastElementChild.scrollIntoView({block:'nearest'})
}
const grip=$('grip')
grip.onpointerdown=e=>grip.setPointerCapture(e.pointerId)
grip.onpointermove=e=>{if(grip.hasPointerCapture(e.pointerId))dock.style.setProperty('--width',innerWidth-e.clientX+'px')}
window.refreshDock()
show(location.hash==='#git')
})()
matchMedia('(max-width:800px)').addEventListener('change', e=>document.body.classList.toggle('hide',e.matches))
