'use strict';
const $=id=>document.getElementById(id);
const all=q=>Array.from(document.querySelectorAll(q));
const icons={
  pc:'M4 4h16q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V6q0-2 2-2ZM12 18v3m-4 0h8',
  clock:'M3 12a9 9 0 1 1 2 6M1 10l2 3 3-2M12 7v5l4 2',
  steam:'M3 15a10 10 0 1 1 3 5M2 13l6 3m3-2 3-6a3.5 3.5 0 1 1 3.5 4L12 16a2.7 2.7 0 1 1-4-2l2 1',
  bolt:'M14 2 4 14h7l-1 8 10-12h-7Z',
  sync:'M20 10a8 8 0 0 0-14-4l-2 3m0-5v5h5m-5 5a8 8 0 0 0 14 4l2-3m0 5v-5h-5',
  gear:'M12 3v18M3 12h18M6 6l12 12M6 18 18 6M5 12a7 7 0 1 0 14 0 7 7 0 1 0-14 0'
};
for(const el of all('[data-icon]')){
  el.innerHTML='<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="'+icons[el.dataset.icon]+'"/></svg>';
}
const invoke=(action)=>window.__TAURI__.core.invoke('request',{action});
let model={}, page='home', pending=false, serviceTime=0, sampleTime;
function tab(id){
  page=id;
  for(const t of all('nav button')) t.toggleAttribute('aria-current',t.dataset.tab===id);
  for(const section of all('section')) section.hidden=section.id!==id;
  document.querySelector('main').scrollTop=0;
  if(id==='games') run('services');
}
function metric(id,value,unit){
  $(id).textContent=value??'—';
  if(value!=null){
    const suffix=document.createElement('span');suffix.textContent=unit;$(id).append(suffix);
  }
}
function charts(samples){
  const valid=samples.filter(Number.isFinite);
  const max=Math.max(...valid,1), min=Math.min(...valid,max-10);
  const graph=$('plot');graph.replaceChildren();
  let last;
  samples.forEach((v,i)=>{
    if(v==null){last=null;return;}
    const x=2+124*i/Math.max(1,samples.length-1),y=18-15*(v-min)/(max-min);
    const node=document.createElementNS(graph.namespaceURI,last?'path':'circle');
    if(last){
      node.setAttribute('d','M'+last+' L'+[x,y]);node.setAttribute('stroke','#229755');
      node.setAttribute('stroke-width','1.7');node.setAttribute('stroke-linecap','round');
    }else{
      node.setAttribute('cx',x);node.setAttribute('cy',y);node.setAttribute('r',1.7);node.setAttribute('fill','#229755');
    }
    graph.append(node);last=[x,y];
  });
  $('ticks').replaceChildren(...Array.from({length:20},(_,i)=>{
    const unit=document.createElement('span');
    unit.className=i>=samples.length?'':samples[i]==null?'bad':'good';return unit;
  }));
  $('ticks').parentNode.title='最近 '+samples.length+' 次上报中成功 '+valid.length+' 次';
}
function refreshAge(){
  const r=model.report||{}, preview=model.mode==='preview';
  const age=r.last?Math.floor((Date.now()-r.last)/1000):null;
  const fresh=age!==null&&age>=0&&age<=15&&!r.failed;
  $('signal').className=fresh?'ok':preview?'':'warn';
  $('connection').textContent=preview?'本地检测 · 不上传':r.failed?'上报失败 · 等待重连':fresh?'上报正常':r.last?'上报已延迟':model.mode==='offline'?'服务暂不可用':'等待上报';
  $('last').textContent=preview?'未连接远程服务':age==null?'暂无成功回执':age<0?'请检查系统时间':'上次成功上报　'+(age<60?age+' 秒前':age<3600?Math.floor(age/60)+' 分钟前':new Date(r.last).toLocaleString());
  const samples=r.samples||[],valid=samples.filter(Number.isFinite);
  metric('latency',fresh?samples.at(-1):null,'ms');
  $('window').textContent=samples.length?'近 '+samples.length+' 次成功率':'上报成功率';
  metric('rate',samples.length?Number((100*valid.length/samples.length).toFixed(1)):null,'%');
  metric('gap',r.interval!=null?(r.interval/1000).toFixed(1):null,'秒');
  metric('fail',r.failed,'次');
  $('fail').style.color=r.failed?'var(--red)':'';
  $('total').textContent=r.total?'累计成功 '+r.accepted+' / '+r.total:'本次运行';
  $('reportStatus').textContent=$('connection').textContent;
  $('reportDot').className=$('signal').className;
  $('lastAck').textContent=preview?'仅本机可见':$('last').textContent;
  $('counts').textContent=samples.length?'近 '+samples.length+' 次上报  ·  '+valid.length+' 次成功  ·  '+(samples.length-valid.length)+' 次失败':'暂无上报记录';
  $('timing').textContent=fresh?'延迟 '+samples.at(-1)+' ms':'';
  const health=Date.now()-r.at<15000?r.health:null;
  $('updateState').textContent=preview?'本地检测模式':model.updates?(health?.update||'等待检查'):'已关闭';
  for(const key of ['fps','cpu','gpu']){
    const status=health?.[key];
    const el=$(key);
    el.textContent=status||(preview?'请运行本机检测':r.at?'暂无最新读数':'等待读取');
    el.className=status==='正常'?'normal':status&&!['未检测到游戏','等待帧数据','游戏未确认在前台'].includes(status)?'attention':'';
  }
  if(sampleTime!==r.at){charts(samples);sampleTime=r.at;}
  all('.perf b').forEach((el,i)=>{
    const val=r.perf?.[i];
    el.textContent=(preview||Date.now()-r.at<15000)&&Number.isFinite(val)?Math.round(val)+(i===3?' FPS':'%'):'—';
  });
}
function paint(data){
  if(!data.report&&model.report&&data.mode===model.mode)data.report=model.report;
  model=data;
  const preview=data.mode==='preview';
  $('device').textContent=$('machine').textContent=data.device;
  $('device').title=data.device;
  $('binding').textContent=preview?'本地检测':data.mode==='bound'?'已绑定':'绑定待确认';
  $('bindDot').className=data.mode==='bound'?'ok':'';
  $('version').textContent='Amadeus Link　'+data.version;

  $('update').textContent=preview?'本机检测':'检查更新';
  $('update').dataset.action=preview?'diagnose':'update';
  for(const el of all('[data-flag]')){
    el.checked=!preview&&!!data[el.dataset.flag];el.disabled=preview;
  }
  for(const el of all('.retention')) el.textContent=data.history&&!preview?'保留约 90 天':'开启后保留约 90 天';
  document.querySelector('[data-action=access]').disabled=preview;
  document.querySelector('[data-action=unbind]').disabled=data.mode!=='bound';
  refreshAge();
}
function services(s){
  for(const el of all('.steam,.boost')){
    const txt=el.classList.contains('steam')?s.steam:s.boost;
    el.textContent=txt||'未确认';el.classList.toggle('online',['已登录','运行中'].includes(txt));
  }
  const rows=(s.games||[]).map(g=>{
    const row=document.createElement('div'),title=document.createElement('span'),state=document.createElement('small');
    row.className='row';title.textContent=g.name;title.title=g.name;
    state.textContent=({installed:'已安装',running:'运行中',updating:'更新中',update_required:'待更新'})[g.state]||'状态未知';
    if(g.state==='updating'&&g.size>0)state.textContent+=' '+Math.min(100,Math.floor(g.done*100/g.size))+'%';
    row.append(title,state);return row;
  });
  $('library').replaceChildren(...rows);
  if(!rows.length){
    const blank=document.createElement('div');blank.className='info';blank.textContent='未读取到已安装的 Steam 游戏';$('library').append(blank);
  }
  serviceTime=Date.now();
}
async function run(action){
  if(pending){if(action==='services')serviceTime=0;return;}
  pending=true;
  try{
    const data=await invoke(action);
    if(data.error) throw new Error();
    if(action==='services'||action==='summary')services(data);
    else paint(data);
    $('note').textContent='';
  }catch{
    $('note').textContent='操作未完成，请重新打开管理窗口';
    if(action==='read'){model={};refreshAge();$('connection').textContent='无法读取上报状态';$('signal').className='warn';}
  }finally{pending=false;}
}
for(const el of all('[data-tab]'))el.onclick=()=>tab(el.dataset.tab);
for(const el of all('[data-action]'))el.onclick=()=>run(el.dataset.action);
for(const el of all('[data-flag]'))el.onchange=()=>{
  const key=el.dataset.flag;el.checked=!!model[key];
  if(key==='history'&&!model.history&&!confirm('开启后，管理员可查看约 90 天的历史指标。确定开启？'))return;
  run(key);
};
async function tick(){
  if(document.hidden||pending)return;
  await run('read');
  if((page==='home'||page==='games')&&Date.now()-serviceTime>60000)await run(page==='games'?'services':'summary');
}
tab(location.hash==='#settings'?'settings':'home');tick();
setInterval(tick,3000);
setInterval(()=>{if(!document.hidden&&model.mode)refreshAge()},1000);
document.addEventListener('visibilitychange',tick);
