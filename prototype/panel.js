(()=>{
Object.assign(paths,{git:'M6 3v12m0 0a3 3 0 1 0 .01 0M18 3a3 3 0 1 0 .01 0M18 9q0 9-9 9',minus:'M5 12h14',collapse:'M3 8V3h13M8 8h13v13H8zM12 14h5'})
const sets=[
 ['src/components/ChatView.tsx','src/components/MessageList.tsx','src/hooks/useScroll.ts','src/styles/main.css','src/App.tsx','src/main.tsx','tests/useScroll.test.ts','package.json','README.md','tsconfig.json'],
 ['src/sky.ts','src/shaders/clouds.glsl','src/shaders/sky.glsl','examples/index.html','package.json','README.md'],
 ['src/camera/Camera.ts','src/renderer/Renderer.ts','tests/render.test.ts','package.json','README.md']
]
const states=sets.map((files,p)=>({
 files,opened:new Set(['','src','src/components','src/hooks','src/shaders','src/camera','src/renderer','tests']),
 ...gitPanel.init(files,p),file:null,openTools:new Set(['files','git']),active:'git'
}))
const state=()=>states[current.p]
const dock=$('dock'), pane=$('pane')
let active='git',last=-1,opened,webSeq=0
Object.assign(paths,{
 globe:'M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M2 12h20M12 2Q4 12 12 22Q20 12 12 2',
 back:'M20 12H4m7-7-7 7 7 7',forward:'M4 12h16m-7-7 7 7-7 7',
 refresh:'M20 10a8 8 0 1 0 0 5M20 4v6h-6',dev:'M8 7l-5 5 5 5m8-10 5 5-5 5M14 4l-4 16'
})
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
function newBrowser(){
 active='web'+ ++webSeq
 opened.add(active)
 tools[active]={symbol:'globe',label:'浏览器',history:[''],index:0,draft:'',render:browserPane}
}
function browserPane(){
 const t=tools[active],url=t.history[t.index]
 const button=(key,label,disabled=false)=>`<button type="button" data-web="${key}" title="${label}" aria-label="${label}" ${disabled?'disabled':''}>${icon(key)}</button>`
 let body=`<div class="webEmpty">${icon('globe')}<strong>打开网页</strong><span>输入本地服务地址或网址</span><button data-url="localhost:5173">localhost:5173 ${icon('right')}</button></div>`
 if(t.loading)body='<div class="webEmpty" role="status">正在加载…</div>'
 else if(url){
  const u=new URL(url)
  if(u.port==='4040')body='<div class="webEmpty" role="alert">'+icon('screen')+'<strong>无法连接到服务器</strong><span>请确认服务已启动，并检查端口。</span><button data-web="refresh">重试</button></div>'
  else body=`<div class="webSample"><small>原型预览 · ${esc(u.host)}</small><h2>${u.pathname==='/guide'?'使用指南':esc(projects[current.p])}</h2><p>${u.pathname==='/guide'?'修改项目中的文件，保存后查看更新。':'开发服务已启动。'}</p><button data-url="${u.pathname==='/guide'?'/':'/guide'}">${u.pathname==='/guide'?'首页':'使用指南'} ${icon('right')}</button></div>`
 }
 return `<form id="webBar">${button('back','后退',!t.index)}${button('forward','前进',t.index===t.history.length-1)}${button('refresh','刷新',!url)}<input id="webAddress" autocomplete="off" spellcheck="false" aria-label="地址栏" placeholder="输入网址">${button('dev','打开开发者工具',!url)}</form>${body}`
}
function navigateWeb(value,step){
 const id=active,t=tools[id]
 if(step==null){
  value=value.trim()
  if(!value)return
  try{
   const local=/^(localhost|127\.0\.0\.1|\[::1\])([:/]|$)/i.test(value)
   const address=value.includes('://')?value:(local?'http://':'https://')+value
   const raw=value.startsWith('/')?new URL(value,t.history[t.index]):new URL(address)
   t.history.splice(++t.index,Infinity,raw.href)
  }catch{
   $('webAddress').setCustomValidity('请检查地址格式')
   $('webAddress').reportValidity()
   return
  }
 }else t.index+=step
 const url=t.draft=t.history[t.index]
 t.label=url?new URL(url).host:'浏览器'
 clearTimeout(t.timer)
 t.loading=!!url
 draw()
 if(url)t.timer=setTimeout(()=>{t.loading=false;if(active===id)draw()},420)
}
function draw(){
 const s=state()
 $('tabs').innerHTML=[...opened].map(id=>{
  const t=tools[id]
  return `<button data-tool="${id}" class="${active===id?'selected':''}">${icon(t.symbol)}<span>${esc(t.label)}</span>${id==='git'&&s.changes.size?'<small>'+s.changes.size+'</small>':''}</button>${active===id&&(opened.size>1||t.history)?'<button title="关闭标签" id="dismiss">×</button>':''}`
 }).join('')
 $('branch').hidden=active!=='files'
 $('tabs').querySelector('.selected').scrollIntoView({block:'nearest',inline:'nearest'})
 $('branch').innerHTML=icon('git')+'<span class="branchName">'+esc(s.branch)+'</span><span class="push">模拟仓库 · '+s.changes.size+' 个更改</span>'
 const scrolls=['.gitWork','.historyList','.fileList'].map(selector=>[selector,pane.querySelector(selector)?.scrollTop])
 const editing=document.activeElement===$('webAddress')&&$('webAddress')?.dataset.tab===active
 const caret=editing?$('webAddress').selectionStart:0
 pane.innerHTML=tools[active].render(s)
 if(tools[active].history){
  const t=tools[active],input=$('webAddress')
  input.dataset.tab=active
  input.value=t.draft
  input.oninput=()=>{input.setCustomValidity('');t.draft=input.value}
  input.onkeydown=e=>{
   if(e.key==='Escape'){e.stopPropagation();input.value=t.draft=t.history[t.index];input.setCustomValidity('');input.blur()}
  }
  $('webBar').onsubmit=e=>{e.preventDefault();input.blur();navigateWeb(input.value)}
  if(editing){input.focus();input.setSelectionRange(caret,caret)}
 }
 s.active=active
 if(last===current.p)for(const [selector,top] of scrolls){
  const list=pane.querySelector(selector)
  if(list&&top)list.scrollTop=top
 }
 $('picker').hidden=true
}
window.refreshDock=()=>{if(last!==current.p){opened=state().openTools;active=state().active;pane.scrollTop=0;draw();last=current.p}}
function show(open){dock.hidden=!open;$('showDock').hidden=open;if(open)draw()}
$('showDock').onclick=()=>show(true)
$('hideDock').onclick=()=>show(false)
$('more').onclick=()=>{
 $('picker').innerHTML=Object.entries(tools).filter(([,t])=>!t.history).map(([id,t])=>'<button data-tool="'+id+'">'+icon(t.symbol)+t.label+(id===active?icon('check'):'')+'</button>').join('')+'<button data-new-web>'+icon('globe')+'浏览器</button><button disabled>'+icon('term')+'终端 <small class="push">计划中</small></button>'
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
 if(d.newWeb!=null){newBrowser();draw();$('webAddress').focus();return}
 if(d.url)return navigateWeb(d.url)
 if(d.web==='dev')return $('webTools').showModal()
 if(d.web)return navigateWeb(null,{back:-1,forward:1,refresh:0}[d.web])
 if(d.tool){active=d.tool;opened.add(active)}
 else if(b.id==='toggleTree'){if(overlay(s))s.floatOpen=!s.floatOpen;else s.treeHidden=!s.treeHidden}
 else if(b.id==='dismiss'){
  const index=[...opened].indexOf(active)
  if(tools[active].history){clearTimeout(tools[active].timer);delete tools[active]}
  opened.delete(active)
  if(!opened.size)opened.add('git')
  active=[...opened][Math.min(index,opened.size-1)]
 }
 else if(d.path!=null){
  if(s.files.includes(d.path)){s.file=d.path;s.floatOpen=false}
  else if(s.opened.has(d.path))s.opened.delete(d.path)
  else s.opened.add(d.path)
 }else if(b.id==='collapse')s.opened=new Set([''])
 else if(active==='git')return gitPanel.click(s,b,draw)
 else return
 draw()

}
const grip=$('grip')
grip.ondblclick=()=>dock.style.removeProperty('--width')
grip.onpointerdown=e=>grip.setPointerCapture(e.pointerId)
grip.onpointermove=e=>{if(grip.hasPointerCapture(e.pointerId))dock.style.setProperty('--width',innerWidth-e.clientX+'px')}
window.refreshDock()
if(location.hash==='#browser'){newBrowser();dock.style.setProperty('--width','460px')}
show(['#git','#browser'].includes(location.hash))
if(location.hash==='#browser')$('webAddress').focus()
})()
matchMedia('(max-width:800px)').addEventListener('change', e=>document.body.classList.toggle('hide',e.matches))
