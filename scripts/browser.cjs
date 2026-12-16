// Run by the controller from its cache directory. Never attach to the user's
// personal Chrome profile. Only the explicit read operation returns page text.
const { chromium } = require('playwright-core')
const path = require('node:path')
const readline = require('node:readline')
const os = require('node:os')
let context, page
const ids = new WeakMap()
let serial = 0
function id(p) {
  if (!ids.has(p)) ids.set(p, String(++serial))
  return ids.get(p)
}
function address(value) {
  const url = new URL(value)
  if (!['https:', 'http:'].includes(url.protocol) || url.username || url.password) throw Error('Only HTTP and HTTPS URLs are supported')
  return url.href
}
async function run({op, arg, role, text}) {
  if (op === 'open') arg = address(arg)
  if (!context) {
    context = await chromium.launchPersistentContext(path.join(os.homedir(),'.cache/sidehand/chrome'),{
      channel:'chrome',headless:false,acceptDownloads:false,
      env:Object.fromEntries(['HOME','PATH','USER','TMPDIR','LANG'].filter(k=>process.env[k]).map(k=>[k,process.env[k]]))
    })
    context.on('close',()=>{context=page=null})
    context.on('page',p=>{page=p})
  }
  if (!page || page.isClosed()) page=context.pages().at(-1) || await context.newPage()
  const p=page
  let verified=true
  if(op==='tabs'){
    const tabs=await Promise.all(context.pages().map(async t=>[id(t),await t.title()]))
    return {target:'Browser tab',verified,tabs,current:id(p)}
  }
  switch (op) {
    case 'open':{
      const target=p.url()==='about:blank'?p:await context.newPage()
      const response=await target.goto(arg,{waitUntil:'domcontentloaded'})
      page=target
      if(!response?.ok()) throw Error('Page returned  '+(response?.status()??'Unknown status'))
      break
    }
    case 'switch':{
      const q=context.pages().find(t=>id(t)===String(arg))
      if(!q) throw Error('Tab closed or unavailable')
      await q.bringToFront();page=q
      break
    }
    case 'read':{
      const snapshot=await p.locator('body').ariaSnapshot()
      return {target:await p.title(),verified,tab:id(p),snapshot}
    }
    case 'fill':
    case 'click':{
      if (!arg) throw Error('Read the control names first')
      const target=role?p.getByRole(role,{name:arg,exact:true}):p.getByText(arg,{exact:true})
      if (await target.count()!==1) throw Error('No unique visible control. Read the page again.')
      if(op==='fill'){
        if (typeof text!=='string' || (await target.getAttribute('type'))==='password') throw Error('A normal text field is required')
        await target.fill(text)
        verified=(await target.inputValue())===text
      }else{
        const before=p.url()
        await target.click()
        verified=page!==p || before!==p.url()
      }
      break
    }
    case 'press': await p.keyboard.press(arg);verified=false;break
    case 'back':verified=Boolean(await p.goBack({waitUntil:'domcontentloaded'}));break
    case 'down':case 'up':{
      const y=await p.evaluate(()=>scrollY)
      await p.keyboard.press(op==='down'?'PageDown':'PageUp')
      verified=await p.waitForFunction(last=>scrollY!==last,y,{timeout:900}).then(()=>true,()=>false)
      break
    }
    default:throw Error('Unknown browser operation')
  }
  const title=await page.title()
  return {target:title||'Browser',verified,tab:id(page),note:verified?undefined:'Action dispatched. Inspect the page before repeating.'}
}
async function serve(){
  for await(const line of readline.createInterface({input:process.stdin})){
    let result
    try {result=await run(JSON.parse(line))}
    catch(err){result={error:String(err.message).split('\n')[0],verified:false}}
    process.stdout.write(JSON.stringify(result)+'\n')
  }
  await context?.close()
}
serve().catch(()=>process.exit(1))
