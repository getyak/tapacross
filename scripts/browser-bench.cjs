// Chrome supplies the synthetic microphone. WDA acts on a REAL iPhone.
const { chromium } = require('playwright-core');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const url = 'http://127.0.0.1:18280/';
const phrases = ['Open Stopwatch', 'Open Timers', 'Open Alarms', 'World Clock'];
const expected = phrases.map(x => x.replace('Open ', ''));
const temp = fs.mkdtempSync(path.join(os.tmpdir(),'velotap-'));
function track() {
  const parts = [];
  for (const phrase of phrases) {
    const file = path.join(temp, 'voice.aiff');
    execFileSync('say', ['-v','Samantha','-r','165','-o',file,phrase]);
    const bytes = execFileSync('ffmpeg', ['-v','error','-i',file,'-ar','48000','-ac','1','-f','s16le','-']);
    fs.unlinkSync(file);
    parts.push(Buffer.alloc(96000*8),bytes);
  }
  const data = Buffer.concat([...parts,...parts,...parts,Buffer.alloc(96000*10)]);
  const file = path.join(temp,'sample.wav');
  execFileSync('ffmpeg',['-v','error','-f','s16le','-ar','48000','-ac','1','-i','-',file],{input:data});
  return { file, duration: data.length/96 };
}
async function run() {
  const { file, duration } = track();
  const browser = await chromium.launch({channel:'chrome',headless:true,args:[
    '--use-fake-device-for-media-stream','--use-fake-ui-for-media-stream',
    '--use-file-for-fake-audio-capture='+file+'%noloop'
  ]});
  try {
    const page = await browser.newPage();
    await page.goto(url);
    for (const name of ['Open Clock','World Clock']) {
      const response=page.waitForResponse(r=>r.url().endsWith('/api/text'),{timeout:90000})
      await page.getByRole('button',{name,exact:true}).click()
      const result=await (await response).json()
      if (!result.verified || !result.events.some(e=>e.tool==='iphone')) throw Error('Check device before continuing')
    }
    await page.getByText('Show iPhone').click();
    await page.waitForSelector('img:visible',{timeout:5300});
    const records=[], confirmed=new Set();
    page.on('request',r=>{
      if(r.url().includes('/api/end/') && r.postData()==='confirm')confirmed.add(r.url().split('/').pop());
    });
    page.on('response',async r=>{
      if (!r.url().endsWith('/voice') &&
        !(r.url().includes('/api/prepare/') && confirmed.has(r.url().split('/').pop()))) return;
      const index=records.length;
      const row={expected:expected[index%4]};
      records.push(row);
      Object.assign(row,await r.json());
      row.success=Boolean(row.verified && row.events?.some(e=>e.tool==='iphone' && e.target===row.expected));
      if(row.success){
        // A failed request produces no timing entry. Match by request id.
        const key=r.url().split('/').pop();
        await page.waitForFunction(k=>window.endTimes[k]!=null,key,{timeout:1500}).catch(()=>{});
        row.browser_ms=await page.evaluate(k=>window.endTimes[k]??null,key);
      }
      console.log(JSON.stringify(row));
    });
    await page.evaluate(()=>{
      window.endTimes={};
      const send=window.fetch;
      let key;
      window.fetch=async (...args)=>{
        const response=await send(...args);
        if(response.url.includes('/prepare/')||response.url.endsWith('/voice')){
          const read=response.json.bind(response);
          response.json=async ()=>{
            const result=await read();
            if(result.verified)key=response.url.split('/').pop();
            return result;
          };
        }
        return response;
      };
      const heard=document.querySelector('#heard');
      new MutationObserver(()=>{
        const m=heard.textContent.match(/(\d+) ms/);
        if(m && key){window.endTimes[key]=Number(m[1]);key=null}
      }).observe(heard,{childList:true});
    });
    await page.locator('#mic').click();
    await page.waitForTimeout(duration+600);
    await page.keyboard.press('Escape');
    await page.waitForTimeout(300);
    const ms=records.filter(r=>r.success && r.browser_ms).map(r=>r.browser_ms).sort((a,b)=>a-b);
    const p=f=>ms[Math.ceil(ms.length*f)-1];
    console.log(JSON.stringify({n:12,responses:records.length,measured:ms.length,p50:p(.5),p95:p(.95),under_1s:ms.filter(x=>x<1000).length}));
    if(records.length!==12 || ms.length!==12)process.exitCode=1;
  } finally {await browser.close()}
}
run().catch(e=>{console.error(e);process.exitCode=1}).finally(()=>fs.rmSync(temp,{recursive:true,force:true}));
