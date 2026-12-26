const gitPanel = (() => {
  Object.assign(paths, {
    fetch:'M20 11a8 8 0 0 0-14-4L3 10m0-6v6h6M4 13a8 8 0 0 0 14 4l3-3m0 6v-6h-6',
    history:'M3 11a9 9 0 1 1 2 7M3 5v6h6m3-4v5l3 2', undo:'M9 5l-6 6 6 6M3 11h11q7 0 7 8',
    trash:'M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7'
  })
  const dialog = $('gitDialog')
  const head = s => s.local.get(s.branch)
  const name = path => path.split('/').pop()
  const patch = (path, line, before, ...after) => ({path,line,before,after})
  function commit(title,files,time='刚刚',author='Spring'){
    return {title,files,time,author,hash:Array.from(crypto.getRandomValues(new Uint8Array(20)),n=>n.toString(16).padStart(2,'0')).join('')}
  }
  function init(files,p){
    const edits = p ? [patch(files[0],14,'const scale = 1','const scale = 1.5')] : [
      patch(files[1],18,'<MessageList />','<MessageList sessionId={session.id} />'),
      patch(files[2],24,'list.scrollTop = 0','const saved = positions.get(sessionId)','list.scrollTop = saved ?? list.scrollHeight'),
      patch(files[6],1,null,'it("恢复阅读位置", restoreScroll)','it("保留顶部位置", keepZero)')
    ]
    const log = [
      commit(p?'优化渲染循环':'修复切换会话时的闪烁',[patch(files[0],12,'const delay = 100','const delay = 0')],'12 分钟前'),
      commit('补充项目启动说明',[patch('README.md',5,'npm start','bun run dev')],'48 分钟前','Lin'),
      commit('调整开发环境配置',[patch('package.json',7,'"dev": "vite"','"dev": "bun index.html"')],'2 小时前'),
      commit('更新项目介绍',[patch('README.md',1,'# Demo','# '+projects[p])],'昨天'),
      commit('添加测试命令',[patch('package.json',9,null,'"test": "bun test"')],'昨天','Lin'),
      commit('初始化项目',[patch('README.md',1,null,'# Demo')],'周一')
    ]
    const upstream = log.slice(1)
    return {
      branch:'main', local:new Map([['main',log],['docs/setup',upstream]]),
      remote:new Map([['main',upstream],['docs/setup',upstream],['feat/search',[commit('添加搜索入口',[patch(files[0],9,null,'const query = ""')]),...upstream]]]),
      incoming:commit('更新贡献指南',[patch('README.md',8,null,'## 本地测试')],'刚刚','Lin'),
      changes:new Map(edits.map(e=>[e.path,e.before===null?'U':'M'])),
      edits, staged:new Set(p?[]:[files[1]]), msg:'', folded:new Set(['log']), limit:4, detail:null, diff:null
    }
  }
  function tracking(s){
    const log=head(s), remote=s.remote.get(s.branch)
    if(!remote)return {ahead:log.length,behind:0}
    const base=log.find(c=>remote.includes(c))
    return {ahead:log.indexOf(base),behind:remote.indexOf(base),remote}
  }
  function lines(e){
    return '<div class="patch"><div class="patchPath">'+esc(e.path)+'</div><pre>'+
      (e.before===null?'':'<span class="del"><i>'+e.line+'</i>− '+esc(e.before)+'</span>')+
      e.after.map((line,i)=>'<span class="add"><i>'+(i+e.line)+'</i>+ '+esc(line)+'</span>').join('')+'</pre></div>'
  }
  function section(s,id,label,count,actions,body){
    const open=!s.folded.has(id)
    return `<div class="gitSection"><button data-fold="${id}" aria-expanded="${open}">${icon(open?'down':'right')}${label} ${count==null?'':'<small>'+count+'</small>'}</button>${actions}</div>${open?body:''}`
  }
  function group(s,staged){
    const list=s.edits.filter(e=>!e.conflict&&s.staged.has(e.path)===staged)
    if(!list.length)return ''
    const actions=(staged?'':'<button data-discard="all" title="丢弃全部未暂存修改">'+icon('undo')+'</button>')+
      `<button data-all="${+staged}" title="${staged?'全部取消暂存':'全部暂存'}">${icon(staged?'minus':'plus')}</button>`
    const rows=list.map(e=>{
      const idx=s.edits.indexOf(e), added=e.before===null
      return `<div class="gitFile" data-path="${esc(e.path)}">
        <button class="entry" data-diff="w${idx}" title="${e.path}">${icon('file')}<span>${name(e.path)}</span><b class="push ${added?'green':''}">${added?(staged?'A':'U'):'M'}</b></button>
        ${staged?'':'<button data-discard="'+idx+'" title="'+(added?'移入回收站':'丢弃修改')+'">'+icon(added?'trash':'undo')+'</button>'}
        <button data-stage="${idx}" title="${staged?'取消暂存':'暂存'}">${icon(staged?'minus':'plus')}</button>
      </div>${s.diff==='w'+idx?lines(e):''}`
    }).join('')
    return section(s,staged?'index':'work',staged?'已暂存':'更改',list.length,actions,rows)
  }
  function conflictGroup(s){
    const list=s.edits.filter(e=>e.conflict)
    if(!list.length)return ''
    const rows=list.map(e=>{
      const idx=s.edits.indexOf(e)
      const block=s.diff==='c'+idx?'<div class="patch conflictPatch"><div class="patchPath">'+esc(e.path)+'</div><div class="conflictActions"><button>采用当前</button><button>采用传入</button><button>保留双方</button></div><pre><span class="add">当前更改</span><span class="del">传入更改</span></pre></div>':''
      return `<div class="gitFile" data-path="${esc(e.path)}">
        <button class="entry" data-diff="c${idx}" title="${e.path}">${icon('file')}<span>${name(e.path)}</span><b class="push red">!</b></button>
        <button data-resolve="${idx}" title="标记为已解决">${icon('plus')}</button>
      </div>${block}`
    }).join('')
    return section(s,'merge','合并更改',list.length,'',rows)
  }
  function opBanner(s){
    if(!s.operation)return ''
    const names={merge:'正在合并',rebase:'正在变基','cherry-pick':'正在拣选',revert:'正在还原'}
    const hasConflicts=s.edits.some(e=>e.conflict)
    return `<div class="gitOpBar"><span>${names[s.operation]||s.operation}</span><button data-op="abort">中止</button><button data-op="continue" ${hasConflicts?'disabled':''}>继续</button></div>`
  }
  function history(s,remote,ahead){
    const log=head(s)
    const rows=log.slice(0,s.limit).map((c,i)=>{
      const open=s.detail===c
      const tag=[i===0?'HEAD':'',remote?.[0]===c?'origin/'+s.branch:''].filter(Boolean).join(' · ')
      return `<div class="revision ${i<ahead?'outgoing':''}">
        <button class="revisionTitle" data-rev="${i}" aria-expanded="${open}">
          <span>${esc(c.title)}</span>${tag?'<em>'+esc(tag)+'</em>':''}
        </button>
        <div class="revisionMeta">${c.author} · ${c.time}${i<ahead?' <span>未推送</span>':''}
          <button class="push" data-hash="${i}" title="复制完整提交哈希">${c.hash.slice(0,7)}${icon('copy')}</button>
        </div>
        ${open?c.files.map((e,j)=>`<button class="entry" title="${e.path}" data-diff="h${j}">${icon('file')}<span>${name(e.path)}</span><span class="push green">+${e.after.length}</span><span class="red">−${Number(e.before!==null)}</span></button>${s.diff==='h'+j?lines(e):''}`).join(''):''}
      </div>`
    }).join('')
    const open=!s.folded.has('log')
    return `<section class="gitHistory">
      <button data-fold="log" aria-expanded="${open}">${icon(open?'down':'right')}提交历史</button>
      ${open?'<div class="historyList">'+rows+(log.length>s.limit?'<button id="older">加载更多</button>':'')+'</div>':''}
    </section>`
  }
  function updateCommit(s){
    document.querySelectorAll('[data-commit]:not([data-commit="amend"])').forEach(b=>{
      b.disabled=!s.staged.size||!s.msg.trim()
      if(b.hasAttribute('title'))b.title=!s.staged.size?'请先暂存更改':!s.msg.trim()?'请填写提交信息':'提交已暂存的更改'
    })
  }
  function closeMenu(){
    const toggle=document.querySelector('.gitView [aria-expanded="true"][aria-controls]')
    if(!toggle)return
    $(toggle.getAttribute('aria-controls')).hidden=true
    toggle.setAttribute('aria-expanded','false')
    return toggle
  }
  document.addEventListener('pointerdown',e=>{
    if(!e.target.closest('.gitMenu,[aria-controls]'))closeMenu()
  })
  document.addEventListener('keydown',e=>{
    if(e.key!=='Escape')return
    const toggle=closeMenu()
    if(toggle){e.stopImmediatePropagation();toggle.focus()}
  },true)
  function render(s){
    const {ahead,behind,remote}=tracking(s)
    const counts=[ahead?'↑'+ahead:'',behind?'↓'+behind:''].filter(Boolean).join(' ')
    const disabled=s.staged.size&&s.msg.trim()?'':'disabled'
    const canSync=!s.edits.length && remote && counts
    const action=canSync
      ? '<button data-sync="sync" title="先拉取，再推送">'+icon('fetch')+'同步更改 '+counts+'</button>'
      : `<button data-commit="commit" ${disabled} title="${!s.staged.size?'请先暂存更改':!s.msg.trim()?'请填写提交信息':'提交已暂存的更改'}">${icon('check')}提交${s.staged.size?' ('+s.staged.size+')':''}</button>`
    const noWork=s.edits.length===s.staged.size?'disabled':''
    return `<div class="gitView">
      <div class="gitTop"><button id="branches" title="切换或管理分支">${icon('git')}<span class="branchName">${esc(s.branch)}</span>${icon('down')}</button>
        <span class="push" title="模拟仓库">${!remote?'未发布':canSync?'':counts}</span>
        <button data-sync="refresh" title="刷新仓库状态">${icon('fetch')}</button>
        <button id="toggleHistory" data-fold="log" aria-pressed="${!s.folded.has('log')}" title="${s.folded.has('log')?'显示':'隐藏'}提交历史">${icon('history')}</button>
        <button aria-controls="repoMenu" aria-expanded="false" title="更多 Git 操作">•••</button>
        <div class="gitMenu" id="repoMenu" hidden>
          <button data-sync="pull" ${remote?'':'disabled'}>拉取<kbd>Pull</kbd></button>
          <button data-sync="pullRebase" ${remote?'':'disabled'}>拉取（变基）</button>
          <button data-sync="push">${remote?'推送':'发布分支'}<kbd>Push</kbd></button>
          <button data-sync="fetch">获取<kbd>Fetch</kbd></button>
          <button data-sync="sync" ${remote?'':'disabled'}>同步更改<kbd>Sync</kbd></button>
          <hr><button data-commit="push" ${disabled}>提交并推送</button>
          <button data-commit="sync" ${disabled}>提交并同步</button>
          <button data-commit="amend">修改上次提交</button>
          <hr><button data-branches>分支管理</button><button data-remotes>远程仓库</button>
          <hr><button data-all="0" ${noWork}>全部暂存</button>
          <button data-all="1" ${s.staged.size?'':'disabled'}>全部取消暂存</button>
          <button class="red" data-discard="all" ${noWork}>丢弃所有未暂存修改</button>
        </div>
      </div>
      <div class="gitWork">
      <textarea rows="2" id="message" aria-label="提交信息" placeholder="提交信息">${esc(s.msg)}</textarea>
      <div class="gitPrimary">${action}</div>
      ${opBanner(s)}
      ${s.edits.length?conflictGroup(s)+group(s,true)+group(s,false):''}
      </div>
      ${history(s,remote,ahead)}
    </div>`
  }
  function notice(text){
    let toast=$('gitNotice')
    if(!toast){
      toast=document.createElement('div')
      toast.id='gitNotice'
      toast.setAttribute('role','status')
      $('dock').append(toast)
    }
    toast.textContent=text
    clearTimeout(notice.timer)
    notice.timer=setTimeout(()=>toast.remove(),2800)
  }
  function modal(title,html){
    dialog.innerHTML='<div class="gitTop"><strong id="gitTitle">'+title+'</strong><button class="push" data-close aria-label="关闭">×</button></div>'+html
    if(!dialog.open)dialog.showModal()
    dialog.onclick=e=>{if(e.target.closest('[data-close]'))dialog.close()}
  }
  function confirm(title,body,label,action,danger=false){
    modal(title,body+`<div class="gitButtons"><button data-close>取消</button><button id="accept" class="${danger?'danger':'yes'}">${label}</button></div>`)
    $('accept').onclick=()=>{dialog.close();action()}
  }
  function branches(s,draw){
    const local=[...s.local.keys()], remote=[...s.remote.keys()]
    function row(branch,i,isRemote){
      const selected=branch===s.branch, merged=head(s).includes(s.local.get(branch)?.[0])
      return `<div class="gitFile"><button class="entry" data-switch="${i}" data-remote="${+isRemote}">
        ${icon(!isRemote&&selected?'check':'git')}<span>${isRemote?'origin/':''}${esc(branch)}</span>
        ${isRemote&&!s.local.has(branch)?'<span class="push faint">检出</span>':''}</button>
        ${isRemote||selected?'':`<button data-delete="${i}" ${merged?'':'disabled'} title="${merged?'删除已合并分支':'尚未合并'}">${icon('trash')}</button>`}</div>`
    }
    modal('分支管理',`<form id="createBranch"><input aria-label="新分支名" placeholder="从 ${esc(s.branch)} 新建分支" required maxlength="80"><button class="yes">新建并切换</button></form>
      <div class="faint">本地分支</div>${local.map((n,i)=>row(n,i,false)).join('')}
      <div class="faint">远程分支</div>${remote.map((n,i)=>row(n,i,true)).join('')}`)
    function select(branch,log){
      s.local.set(branch,log)
      s.branch=branch;s.detail=s.diff=null;s.limit=4
      dialog.close();draw()
    }
    const input=dialog.querySelector('input')
    input.oninput=()=>input.setCustomValidity('')
    $('createBranch').onsubmit=e=>{
      e.preventDefault()
      const value=input.value.trim()
      if(!/^[\p{L}\p{N}_][\p{L}\p{N}_./-]*$/u.test(value)||/\.\.|\/\.|\/\/|[./]$|\.lock(\/|$)/.test(value)||value==='HEAD'||[...local,...remote].some(n=>n===value||n.startsWith(value+'/')||value.startsWith(n+'/'))){
        input.setCustomValidity('分支名称无效或已存在');input.reportValidity();return
      }
      select(value,head(s))
    }
    dialog.querySelectorAll('[data-switch]').forEach(b=>b.onclick=()=>{
      const key=(+b.dataset.remote?remote:local)[b.dataset.switch]
      select(key,s.local.get(key)||s.remote.get(key))
    })
    dialog.querySelectorAll('[data-delete]').forEach(b=>b.onclick=()=>{
      const key=local[b.dataset.delete]
      confirm('删除本地分支？','<p>'+esc(key)+' 已合并。远程分支会保留。</p>','删除',()=>{s.local.delete(key);branches(s,draw)},true)
    })
  }
  function sync(s,op,draw){
    const {ahead,behind,remote}=tracking(s)
    const finish=text=>{draw();notice(text)}
    if(op==='refresh')return finish('已刷新仓库状态')
    if(op==='sync')op=behind?'pull':'push'
    if(op==='fetch'){
      if(s.incoming){
        s.remote.set('main',[s.incoming,...s.remote.get('main')])
        s.incoming=null
      }
      return finish('已获取 origin 的最新状态')
    }
    if(op==='pull'||op==='pullRebase'){
      if(!behind)return notice('当前分支已是最新')
      s.local.set(s.branch,remote);s.detail=s.diff=null
      return finish(op==='pullRebase'?'已变基拉取 '+behind+' 个提交':'已拉取 '+behind+' 个提交')
    }
    if(behind)return notice('远程有新提交，请先拉取')
    if(!ahead)return notice('没有需要推送的提交')
    const push=()=>{s.remote.set(s.branch,head(s));finish('已推送到 origin/'+s.branch)}
    if(remote)push()
    else confirm('发布分支？','<p>推送到 origin/'+esc(s.branch)+' 并关联上游。</p>','发布',push)
  }
  function click(s,b,draw){
    const d=b.dataset,log=head(s)
    const selected=staged=>s.edits.filter(e=>s.staged.has(e.path)===staged)
    function remove(list){
      for(const e of list){s.staged.delete(e.path);s.changes.delete(e.path)}
      s.edits=s.edits.filter(e=>!list.includes(e));s.diff=null;draw()
    }
    const previous=closeMenu()
    if(b.hasAttribute('aria-controls')){
      if(previous!==b){
        const menu=$(b.getAttribute('aria-controls'))
        menu.hidden=false
        b.setAttribute('aria-expanded','true')
        menu.scrollIntoView({block:'nearest'})
      }
      return
    }
    if(b.id==='branches'||d.branches!=null)return branches(s,draw)
    if(d.remotes!=null)return modal('远程仓库','<strong>origin</strong><p class="faint">https://example.com/'+esc(projects[current.p])+'.git</p>'+[...s.remote.keys()].map(n=>'<div>origin/'+esc(n)+'</div>').join(''))
    function run(op){
      if(!s.remote.has(s.branch)&&['sync','push'].includes(op))return sync(s,'push',draw)
      const view=document.querySelector('.gitView')
      view.inert=true
      const button=view.querySelector('.gitPrimary button')
      button.disabled=false
      button.innerHTML=icon('fetch')+({push:'正在推送',pull:'正在拉取',pullRebase:'正在拉取',sync:'正在同步',fetch:'正在获取',refresh:'正在刷新'})[op]
      button.classList.add('pending')
      setTimeout(()=>{
        if(!view.isConnected)return
        sync(s,op,draw)
        if(view.isConnected)draw()
      },450)
    }
    if(d.sync)return run(d.sync)
    if(d.fold)s.folded.has(d.fold)?s.folded.delete(d.fold):s.folded.add(d.fold)
    else if(d.diff)s.diff=s.diff===d.diff?null:d.diff
    else if(d.rev!=null){s.detail=s.detail===log[d.rev]?null:log[d.rev];s.diff=null}
    else if(d.hash!=null)return navigator.clipboard?.writeText(log[d.hash].hash).then(()=>notice('已复制提交哈希'),()=>notice('无法访问剪贴板'))??notice('无法访问剪贴板')
    else if(b.id==='older')s.limit+=30
    else if(d.stage!=null||d.all!=null){
      const list=d.all!=null?selected(Boolean(+d.all)):[s.edits[d.stage]]
      for(const e of list){
        const staged=s.staged.has(e.path)
        if(staged)s.staged.delete(e.path)
        else s.staged.add(e.path)
        if(e.before===null)s.changes.set(e.path,staged?'U':'A')
        s.folded.delete(staged?'work':'index')
      }
      s.diff=null
    }else if(d.discard!=null){
      const list=d.discard==='all'?selected(false):[s.edits[d.discard]]
      const files=list.map(e=>'<p>'+esc(e.path)+'<br><span class="faint">'+(e.before===null?'移入回收站':'恢复到暂存区版本，未暂存修改将丢失')+'</span></p>').join('')
      return confirm('丢弃 '+list.length+' 个文件的修改？',files,'丢弃修改',()=>{
        for(const e of list)if(e.before===null){
          s.files=s.files.filter(f=>f!==e.path)
          if(s.file===e.path)s.file=null
        }
        remove(list)
      },true)
    }else if(d.commit){
      const list=selected(true),amend=d.commit==='amend'
      const label=amend?'修改上次提交':d.commit==='push'?'提交并推送':d.commit==='sync'?'提交并同步':'提交'
      const message=amend?'<textarea id="amendMsg" aria-label="修改提交信息">'+esc(s.msg.trim()||log[0].title)+'</textarea><p>将替换 '+log[0].hash.slice(0,7)+'，已推送的提交可能产生分叉。</p>':'<p>'+esc(s.msg)+'</p>'
      const files=list.map(e=>'<div>'+esc(e.path)+'</div>').join('')
      confirm(label+' · '+esc(s.branch),message+files,label,()=>{
        const changes=amend?[...log[0].files,...list]:list
        const title=amend?$('amendMsg').value.trim():s.msg.trim()
        s.local.set(s.branch,[commit(title,changes),...log.slice(amend?1:0)])
        s.msg='';s.detail=null;remove(list)
        if(['push','sync'].includes(d.commit))run(d.commit)
        else notice('已提交到 '+s.branch)
      })
      if(amend)$('amendMsg').oninput=e=>$('accept').disabled=!e.target.value.trim()
      return
    }else return
    draw()
    if(d.diff && s.diff){
      const row=document.querySelector(`[data-diff="${d.diff}"]`)
      const patch=(row.closest('.gitFile')||row).nextElementSibling
      patch.scrollIntoView({block:'nearest'})
    }
  }
  return {init,render,click,updateCommit}
})()
