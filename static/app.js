'use strict';
const $ = id => document.getElementById(id);
const send = (path,body,type='application/json') => fetch('/api/'+path,{
  method:'POST',headers:{'X-VeloTap':'local','Content-Type':type},body,cache:'no-store'
});
let preview=false, url='', epoch=0, mic=null, lastMirror=-1;
const status = str => {$('status').textContent=str};
function entry(text,detail){
  const li=document.createElement('li'), note=document.createElement('span');
  note.textContent=detail;
  li.append(document.createTextNode(text),note);
  $('log').prepend(li);
  while($('log').children.length>3)$('log').lastChild.remove();
}
function clearFrame(){
  $('screen').hidden=true; $('screen').removeAttribute('src'); $('veil').hidden=false;
  $('dot').classList.remove('live');
  if(url)URL.revokeObjectURL(url);
  url='';
}
function hide(){
  preview=false; clearFrame(); $('conn').textContent='Preview closed';
  $('preview').textContent='Show iPhone';
}
async function poll(){
  if(!preview || document.hidden)return;
  try{
    const r=await send('frame');
    if(!r.ok)throw Error('No frame');
    const frame=await r.blob();
    if(!preview || document.hidden)return;
    const old=url;url=URL.createObjectURL(frame);$('screen').src=url;
    $('screen').hidden=false;$('veil').hidden=true;
    $('dot').classList.add('live');$('conn').textContent='USB · Live view';
    if(old)URL.revokeObjectURL(old);
  }catch{
    clearFrame();$('conn').textContent='Preview paused';
  }
  if(preview)setTimeout(poll,110);
}
$('preview').onclick=()=>{
  if(preview){hide();return}
  preview=true;$('preview').textContent='Hide iPhone';poll();
};
async function act(text,wav,lastVoice,prepared){
  const stamp=++epoch;
  let pending=true;
  function mirror(state){
    if(typeof state.mirror!=='boolean'||lastMirror===state.epoch)return;
    lastMirror=state.epoch;
    if(state.mirror!==preview)$('preview').click();
  }
  async function progress(){
    if(!pending||stamp!==epoch)return;
    try{
      const state=await (await send('status')).json();
      if(pending&&stamp===epoch&&['thinking','acting','observed'].includes(state.phase)){
        status(state.message);mirror(state)
      }
    }catch{}
    if(pending&&stamp===epoch)setTimeout(progress,150)
  }
  setTimeout(progress,150);
  status(wav?'Transcribing':'Running');
  $('asr').textContent=$('sent').textContent=$('end').textContent='—';
  try{
    const res=prepared?await prepared.response:await (wav?send('voice',wav,'audio/wav'):send('text',JSON.stringify({text})));
    if(!res)throw Error('Unconfirmed');
    const item=await res.json();
    if(epoch!==stamp||item.superseded)return;
    if(!res.ok)throw Error(item.error||'Unconfirmed');
    if(item.stopped){stop(false);return}
    $('asr').textContent=item.speech?item.asr_ms:'—';
    $('sent').textContent=item.events?.[0]?.first_ms??'—';$('end').textContent=item.total_ms;mirror(item);
    const dest=item.target||item.opened;if(lastVoice==null)$('heard').textContent='';
    if(item.profile!==active)render(item.profile);
    if(lastVoice!=null){
      const elapsed=Math.round(performance.now()-lastVoice);
      $('heard').textContent='Speech end to receipt ~ '+elapsed+' ms';
    }
    status(item.answer||dest);
    entry(item.command,item.events?.map(r=>r.tool+' · '+r.op).join(' / ')||'Conversation');
  }catch(err){
    if(stamp===epoch){status('Incomplete');entry(err.message,'Check result')}
  }finally{pending=false}
}
$('form').onsubmit=ev=>{ev.preventDefault();const t=$('query').value.trim();if(t){act(t);$('query').value=''}};
let profiles=[],active=-1;
function render(index){
  const p=profiles[index];if(!p)return;
  active=index;
  $('app').textContent=p.name;
  $('query').placeholder='Enter a command, e.g. open '+p.tabs[0]+'';
  $('actions').replaceChildren();
  $('switcher').replaceChildren();
  for(const other of profiles){
    const b=document.createElement('button');b.textContent='Open '+other.name;
    b.onclick=()=>act(b.textContent);$('switcher').append(b);
  }
  for(const label of p.tabs){
    const b=document.createElement('button');b.textContent=label;
    b.onclick=()=>act(label);$('actions').append(b);
  }
}
send('info').then(r=>r.json()).then(p=>{
  profiles=p.profiles;render(p.active);
}).catch(()=>status('Service disconnected'));
function pcm(blocks,rate){
  const samples=Float32Array.from(blocks.flatMap(b=>Array.from(b)));
  const ratio=rate/16000,n=Math.floor(samples.length/ratio);
  const bytes=new ArrayBuffer(44+2*n), v=new DataView(bytes);
  const tag=(offset,s)=>[...s].forEach((ch,i)=>v.setUint8(offset+i,ch.charCodeAt(0)));
  const u16=(off,k)=>v.setUint16(off,k,true), u32=(off,k)=>v.setUint32(off,k,true);
  tag(0,'RIFF');u32(4,36+n*2);tag(8,'WAVEfmt ');u32(16,16);u16(20,1);u16(22,1);
  u32(24,16000);u32(28,32000);u16(32,2);u16(34,16);tag(36,'data');u32(40,2*n);
  for(let i=0;i<n;i++){
    const value=samples[Math.floor(i*ratio)];
    v.setInt16(44+i*2,Math.max(-1,Math.min(1,value))*32767,true);
  }
  return bytes;
}
function off(){
  if(mic){
    mic.stream.getTracks().forEach(t=>t.stop());
    mic.ctx.close();mic=null;
  }
  $('mic').classList.remove('on');$('mic').textContent='● Enable voice';
  $('voice').textContent='Local speech recognition · ChatGPT Planning';$('level').style.setProperty('--l','0%');
}
function stop(notify=true){
  epoch++;off();hide();
  if(notify)send('stop').then(r=>{if(!r.ok)status('Stop unconfirmed')}).catch(()=>status('Stop unconfirmed'));
  status('Stopped · Check for in-flight taps');
}
$('stop').onclick=()=>stop();
window.addEventListener('keydown',ev=>{if(ev.key==='Escape')stop()});
document.addEventListener('visibilitychange',()=>{if(document.hidden)stop()});
$('mic').onclick=async()=>{
  if(mic){off();return}
  const stamp=epoch;
  $('mic').disabled=true;
  let stream;
  try{
    stream=await navigator.mediaDevices.getUserMedia({audio:{channelCount:1,echoCancellation:true,noiseSuppression:true}});
    if(stamp!==epoch || document.hidden){stream.getTracks().forEach(t=>t.stop());return}
    const ctx=new AudioContext({sampleRate:16000});
    mic={ctx,stream};
    await ctx.audioWorklet.addModule('/listen.js');
    if(!mic || ctx!==mic.ctx)return;
    const node=new AudioWorkletNode(ctx,'listen');
    ctx.createMediaStreamSource(stream).connect(node).connect(ctx.destination);
    let tail=[],blocks=[],sections=[],quiet=0,lastVoice,prepared,noise=.002,onset=0,voiced=0;
    node.port.onmessage=({data})=>{
      if(!mic || mic.ctx!==ctx)return;
      const loud=Math.sqrt(data.reduce((sum,x)=>sum+x*x,0)/data.length);
      $('level').style.setProperty('--l',Math.min(loud*1000,100)+'%');
      if(!blocks.length){
        if(loud>=Math.max(.007,noise*3.25))onset++;
        else {onset=0;noise=Math.max(.0006,noise*.95+loud*.05)}
        if(onset<2){tail.push(data);if(tail.length>5)tail.shift();return}
        blocks=tail;tail=[];quiet=0;voiced=1;onset=0;$('voice').textContent='Listening…';
      }
      blocks.push(data);quiet=loud<Math.max(.0035,noise*1.9)?quiet+1:0;
      if(!quiet){
        voiced++;lastVoice=performance.now();
        if(prepared){
          send('end/'+prepared.id,'cancel','text/plain').catch(()=>{});
          prepared=null;
        }
      }
      const hold=blocks.length-quiet>=48?16:10;
      if(blocks.length>=465&&!quiet){
        sections.push(pcm(blocks.splice(0,420),ctx.sampleRate));
      }
      if(quiet===hold-6 && voiced>=4){
        const id=crypto.randomUUID();
        prepared={id,response:send('prepare/'+id,new Blob([...sections,pcm(blocks,ctx.sampleRate)]),'audio/wav').catch(()=>null)};
      }
      if(quiet>=hold){
        if(voiced>=4){
          if(prepared)send('end/'+prepared.id,'confirm','text/plain').catch(()=>{});
          act('',prepared?true:pcm(blocks,ctx.sampleRate),lastVoice,prepared);
        }
        sections=[];
        prepared=null;blocks=[];$('voice').textContent='Waiting for speech';
      }
    };
    await ctx.resume();
    $('mic').classList.add('on');$('mic').textContent='■ Stop listening';$('voice').textContent='Waiting for speech';
  }catch{
    if(stream)stream.getTracks().forEach(t=>t.stop());
    off();status('Check microphone permissions and browser support');
  }finally{$('mic').disabled=false}
};

$('desktop').onclick=ev=>{if(ev.target.tagName==='BUTTON')act(ev.target.textContent)};
