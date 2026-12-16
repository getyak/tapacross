// Opt-in macOS integration test. Briefly brings an isolated Chrome fixture
// to the front, without reading a personal profile or calling a model.
const assert = require('node:assert/strict')
const {chromium} = require('playwright-core')
const {execFileSync} = require('node:child_process')
const worker = process.argv[2] || 'target/release/Sidehand.app/Contents/MacOS/Sidehand'
async function main(){
  const browser = await chromium.launch({channel:'chrome',headless:false})
  try {
    const context = await browser.newContext()
    const other = await context.newPage()
    await other.setContent('<title>OTHER_TAB</title><p>OTHER_BODY</p>')
    const tab = await context.newPage()
    await tab.setContent(`<title>Page fixture</title><h1>Downloads</h1>
      <p>Unsigned preview package.</p><a href="#demo">Open a demo</a>
      <input value="FIELD_PRIVATE"><textarea>AREA_PRIVATE</textarea>
      <input type="password" value="PASSWORD_PRIVATE"><div hidden>HIDDEN_PRIVATE</div>
      <div contenteditable>EDIT_PRIVATE</div>`)
    await tab.bringToFront()
    await tab.locator('h1').waitFor()
    const front = JSON.parse(execFileSync(worker,['--worker'],{input:'front\n',encoding:'utf8'}))
    assert.equal(front.target,'Google Chrome','Test Chrome lost foreground')
    assert.ok(front.accessibility,'Accessibility is required')
    const output=execFileSync(worker,['--worker'],{input:'ax {"op":"page"}\nax {"op":"read"}\n',encoding:'utf8'})
    const results=output.trim().split('\n').map(s=>JSON.parse(s))
    assert.equal(results.length,2)
    for(const item of results){
      assert.equal(item.source,'foreground_web',item.error)
      assert.equal(item.target,'Page fixture')
      assert.match(item.text,/Unsigned preview package/)
      assert.ok(item.controls.some(([role,name])=>role==='AXLink' && name==='Open a demo'))
      assert.ok(!/OTHER_|_PRIVATE/.test(JSON.stringify(item)), 'Private or inactive content included')
    }
    console.log('Page and read OK • active body & link, no inactive tab or field contents')
  } finally {await browser.close()}
}
main().catch(e=>{console.error(e.message); process.exitCode=1})
