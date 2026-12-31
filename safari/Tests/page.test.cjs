const {test, before, after} = require('node:test');
const assert = require('node:assert/strict');
const {chromium, webkit} = require('playwright');
const engineName = process.env.PLAYWRIGHT_BROWSER || 'chromium';
const engine = {chromium, webkit}[engineName];
if (!engine) throw new Error('Unsupported browser engine / Непідтримуваний рушій браузера');
const path = require('node:path');
const http = require('node:http');
const fs = require('node:fs/promises');

let browser, server, origin;
before(async () => {
  browser = await engine.launch({headless: true});
  server = http.createServer((request, response) => {
    response.writeHead(200, {'Content-Type': 'text/html'});
    response.end('<!doctype html><html><body></body></html>');
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  origin = `http://127.0.0.1:${server.address().port}`;
});
after(async () => {
  await browser?.close();
  await new Promise(resolve => server?.close(resolve));
});

async function setup(html, translate = async text => text.toUpperCase(), options = {}) {
  const page = await browser.newPage(options.mobile ? {viewport:{width:320,height:640},isMobile:true,hasTouch:true} : {});
  if (options.clock) await page.clock.install({time:new Date('2026-01-01T00:00:00Z')});
  await page.goto(origin);
  await page.setContent(html);
  const calls = [];
  await page.exposeFunction('__nativeTranslate', async payload => {
    calls.push(payload);
    const result = await translate(payload.text);
    if (payload.runs && typeof result === 'string' && result === payload.text.toUpperCase()) {
      return {text: result, runs: payload.runs.map(run => run.toUpperCase())};
    }
    return result;
  });
  await page.evaluate(() => {
    globalThis.__listeners = [];
    globalThis.browser = {runtime: {
      onMessage: {addListener: listener => __listeners.push(listener), removeListener: listener => { __listeners = __listeners.filter(item => item !== listener); }},
      sendMessage: async message => {
        const value = await __nativeTranslate(message.payload);
        return typeof value === 'string' ? {text: value} : value;
      }
    }};
  });
  if (options.clock) await page.clock.pauseAt(new Date('2026-01-01T00:01:00Z'));
  if (options.captureProgressShadow) await page.evaluate(() => {
    // Keep the production root closed; retain a test-only reference for real pointer actions.
    // Робочий корінь залишається закритим; тест зберігає посилання для справжніх натискань.
    const attach = Element.prototype.attachShadow;
    Element.prototype.attachShadow = function(options) {
      const root = attach.call(this, options);
      if (this.hasAttribute('data-deepl-ofm-progress')) globalThis.__progressRoot = root;
      return root;
    };
  });
  if (!options.oldPopup) await page.addScriptTag({path:path.join(__dirname,'../Web/strings.js')});
  await page.addScriptTag({path: path.join(__dirname, '../Web/content.js')});
  const command = operation => page.evaluate(operation => { for (const listener of __listeners) { const result = listener({type: 'page-v2', operation, target: 'uk', language: 'uk'}); if (result !== undefined) return result; } }, operation);
  return {page, calls, command};
}

async function advanceUntil(page, predicate) {
  for(let tick=0;tick<100;tick++){
    if(await page.evaluate(predicate))return;
    await page.clock.runFor(10);
  }
  assert.fail('State did not converge under controlled time / Стан не завершився за керованим часом');
}

async function clickProgressAction(page, close = false) {
  const point = await page.evaluate(close => {
    const button = __progressRoot.querySelector(close ? '.close' : 'button:not(.close)');
    const rect = button.getBoundingClientRect();
    return {x: rect.x + rect.width / 2, y: rect.y + rect.height / 2};
  }, close);
  await page.mouse.click(point.x, point.y);
}

test('progress retries errors without retranslating completed text and hides when done / Повторює лише помилки й ховається після завершення',async()=>{
  for(const error of ['connection','translation']){
    let count=0;
    const {page,calls,command}=await setup('<p>First</p><p>Second</p>',async text=>++count===2?{error}:text.toUpperCase(),{captureProgressShadow:true});
    try{
      await command('start');
      await page.waitForFunction(()=>__deepLOFMPage.status().failed===1 && ['error','done'].includes(__deepLOFMPage.status().phase));
      await page.waitForFunction(()=>!__progressRoot.querySelector('button:not(.close)').hidden);
      assert.equal(await page.locator('[data-deepl-ofm-progress]').isVisible(),true);
      assert.equal(await page.locator('p').first().textContent(),'FIRST');
      await fs.mkdir(path.join(__dirname,'../../build/safari-setup'),{recursive:true});
      await page.screenshot({path:path.join(__dirname,`../../build/safari-setup/${engineName}-${error}-badge.png`)});
      await clickProgressAction(page);await settled(page);
      await page.waitForFunction(()=>getComputedStyle(document.querySelector('[data-deepl-ofm-progress]')).display==='none');
      assert.deepEqual(calls.map(call=>call.text),['First','Second','Second']);
      assert.equal(await page.locator('p').last().textContent(),'SECOND');
    }finally{await page.close()}
  }
});

test('closing progress preserves translation and scrolling shows only unfinished work / Закриття плашки не зупиняє переклад',async()=>{
  const pending=[];
  const {page,calls,command}=await setup('<style>body{height:3000px}p{position:absolute;left:20px}#next{top:1300px}</style><p>First</p><p id="next">Second</p>',text=>new Promise(resolve=>pending.push(()=>resolve(text.toUpperCase()))),{captureProgressShadow:true});
  try{
    await command('start');await page.waitForFunction(()=>__deepLOFMPage.status().phase==='running');
    for(let tick=0;tick<100&&!pending.length;tick++)await page.waitForTimeout(10);
    assert.equal(pending.length,1);
    await clickProgressAction(page,true);
    const badge=page.locator('[data-deepl-ofm-progress]');
    assert.equal(await badge.isVisible(),false);assert.equal((await command('status')).active,true);
    pending.shift()();await settled(page);assert.equal(await badge.isVisible(),false);
    await page.evaluate(()=>scrollTo(0,1200));
    for(let tick=0;tick<100&&!pending.length;tick++)await page.waitForTimeout(10);
    assert.equal(pending.length,1);
    assert.equal(await badge.isVisible(),true);
    pending.shift()();await settled(page);
    await page.waitForFunction(()=>getComputedStyle(document.querySelector('[data-deepl-ofm-progress]')).display==='none');
    assert.equal(calls.length,2);
    await command('restore');assert.equal(await badge.count(),0);
  }finally{await page.close()}
});

test('mobile error badge fits, hides stopped progress and supports keyboard retry / Мобільна плашка й повтор із клавіатури',async()=>{
  let failed=true;
  const {page,calls,command}=await setup('<meta name="viewport" content="width=device-width,initial-scale=1"><p>First</p>',async text=>{if(failed){failed=false;return {error:'connection'}}return text.toUpperCase()},{captureProgressShadow:true,mobile:true});
  try{
    await page.evaluate(()=>__listeners[0]({type:'page-v2',operation:'start',target:'uk',language:'en'}));
    await page.waitForFunction(()=>__deepLOFMPage.status().phase==='error');
    const layout=await page.evaluate(()=>{
      const retry=__progressRoot.querySelector('button:not(.close)'),close=__progressRoot.querySelector('.close');
      const rect=document.querySelector('[data-deepl-ofm-progress]').getBoundingClientRect();
      return {label:retry.textContent,close:close.getAttribute('aria-label'),buttonHeight:close.getBoundingClientRect().height,left:rect.left,right:rect.right,width:innerWidth,progress:getComputedStyle(__progressRoot.querySelector('progress')).display};
    });
    assert.equal(layout.label,'Retry');assert.equal(layout.close,'Hide translation progress');
    assert.ok(layout.buttonHeight>=44&&layout.left>=0&&layout.right<=layout.width);
    assert.equal(layout.progress,'none');
    await page.screenshot({path:path.join(__dirname,`../../build/safari-setup/${engineName}-mobile-badge.png`)});
    await page.keyboard.press('Tab');
    assert.equal(await page.evaluate(()=>__progressRoot.activeElement===__progressRoot.querySelector('button:not(.close)')),true);
    await page.keyboard.press('Enter');await settled(page);
    assert.equal(calls.length,2);assert.equal(await page.locator('[data-deepl-ofm-progress]').isVisible(),false);
    await command('restore');
  }finally{await page.close()}
});

test('retry after a scan exception keeps completed units even without failed requests / Повтор після помилки обходу зберігає готовий текст',async()=>{
  const {page,calls,command}=await setup('<p>First</p>',undefined,{captureProgressShadow:true});
  try{
    await command('start');await settled(page);
    await page.evaluate(()=>{
      const createRange=document.createRange.bind(document);let fail=true;
      document.createRange=()=>{if(fail){fail=false;throw new Error('Synthetic range failure / Штучна помилка області')}return createRange()};
      const p=document.createElement('p');p.textContent='Second';document.body.append(p);
    });
    await page.waitForFunction(()=>__deepLOFMPage.status().phase==='error');
    assert.equal((await command('status')).failed,0);
    await clickProgressAction(page);await settled(page);
    assert.deepEqual(calls.map(call=>call.text),['First','Second']);
    assert.equal(await page.locator('p').first().textContent(),'FIRST');
  }finally{await page.close()}
});

test('manual page translation preserves DOM, whitespace, links and protected text / Переклад зберігає структуру та захищені поля', async () => {
  const {page, calls, command} = await setup(`
    <p id="copy">Bonjour <strong>monde</strong> ! <a href="/keep">Visiter</a></p>
    <input value="Private input"><textarea>Private draft</textarea><code>Private code</code>
    <p contenteditable="true">Private editor</p><p translate="no">Original only</p>
    <div hidden><span>Hidden data</span></div><div style="opacity:0"><span>Invisible data</span></div>
    <p aria-hidden="true">Accessibility hidden</p>
  `);
  try {
    await command('status');
    assert.equal(calls.length, 0);
    await page.evaluate(() => globalThis.__link = document.querySelector('a'));
    await command('start');
    await page.waitForFunction(() => __deepLOFMPage.status().phase === 'done');
    assert.equal(await page.locator('#copy').textContent(), 'BONJOUR MONDE ! VISITER');
    assert.deepEqual(calls.map(call => call.text.trim()), ['Bonjour monde ! Visiter']);
    assert.equal(await page.evaluate(() => __link === document.querySelector('a')), true);
    assert.equal(await page.locator('a').getAttribute('href'), '/keep');
    assert.equal(await page.locator('textarea').inputValue(), 'Private draft');
    await command('restore');
    assert.equal(await page.locator('#copy').textContent(), 'Bonjour monde ! Visiter');
  } finally { await page.close(); }
});

test('provider output remains text, never executable HTML / Відповідь залишається текстом', async () => {
  const payload = '<img src=x onerror="window.exploited=true">';
  const {page, command} = await setup('<p>Bonjour</p>', async () => payload);
  try {
    await command('start');
    await page.waitForFunction(() => __deepLOFMPage.status().phase === 'done');
    assert.equal(await page.locator('p').textContent(), payload);
    assert.equal(await page.locator('img').count(), 0);
    assert.equal(await page.evaluate(() => window.exploited), undefined);
  } finally { await page.close(); }
});

test('fallback, clipped, masked and offscreen text is never sent / Прихований текст не надсилається', async () => {
  const {page, calls, command} = await setup(`
    <p>Bonjour</p><canvas>Canvas secret</canvas><video>Video secret</video><audio>Audio secret</audio>
    <object>Object secret</object><iframe>Frame secret</iframe>
    <span style="position:absolute;clip:rect(0,0,0,0)">Clipped secret</span>
    <span style="clip-path:inset(50%)">Clipped path secret</span>
    <div style="width:0;height:0;overflow:hidden"><span>Overflow secret</span></div>
    <span style="position:absolute;left:-10000px">Offscreen secret</span>
    <span style="font-size:0">Zero font secret</span><span style="-webkit-text-security:disc">Masked secret</span>
  `);
  try {
    await command('start');
    await page.waitForFunction(() => __deepLOFMPage.status().phase === 'done');
    assert.deepEqual(calls.map(call => call.text), ['Bonjour']);
  } finally { await page.close(); }
});

test('a route away and back aborts the pending translation / Перехід туди й назад зупиняє переклад', async () => {
  let complete, requestStarted;
  const started = new Promise(resolve => requestStarted = resolve);
  const {page, command} = await setup('<p>Bonjour</p>', () => {
    requestStarted();
    return new Promise(resolve => complete = resolve);
  });
  try {
    await command('start');
    await started;
    await page.evaluate(() => {
      history.pushState({}, '', '/other');
      history.pushState({}, '', '/');
      dispatchEvent(new PopStateEvent('popstate'));
    });
    complete('Hello');
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(resolve)));
    assert.equal((await command('status')).phase, 'stopped');
    assert.equal(await page.locator('p').textContent(), 'Bonjour');
  } finally { await page.close(); }
});

test('stop discards pending response and prevents more requests / Зупинка відкидає пізню відповідь', async () => {
  let complete, requestStarted;
  const started = new Promise(resolve => requestStarted = resolve);
  const {page, calls, command} = await setup('<p>Bonjour</p><p>Deuxième</p>', () => {
    requestStarted();
    return new Promise(resolve => complete = resolve);
  });
  try {
    await command('start');
    await started;
    await command('stop');
    complete('Hello');
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(resolve)));
    assert.equal((await command('status')).phase, 'stopped');
    assert.equal(calls.length, 1);
    assert.equal(await page.locator('p').first().textContent(), 'Bonjour');
  } finally { await page.close(); }
});

test('site edits and navigation cannot be overwritten by a late result / Зміни сайту не перезаписуються', async () => {
  for (const navigate of [false, true]) {
    let complete, requestStarted;
    const started = new Promise(resolve => requestStarted = resolve);
    const {page, command} = await setup('<p id="live">Bonjour</p>', () => {
      requestStarted();
      return new Promise(resolve => complete = resolve);
    });
    try {
      await command('start');
      await started;
      if (navigate) await page.evaluate(() => history.pushState({}, '', '/another-page'));
      else await page.locator('#live').evaluate(element => element.textContent = 'Updated by website');
      complete('Hello');
      await page.waitForFunction(() => __deepLOFMPage.status().phase !== 'running');
      assert.equal(await page.locator('#live').textContent(), navigate ? 'Bonjour' : 'Updated by website');
      await command('restore');
      assert.equal(await page.locator('#live').textContent(), navigate ? 'Bonjour' : 'Updated by website');
    } finally { await page.close(); }
  }
});

test('restore preserves later website edits / Відновлення не стирає нові зміни сайту', async () => {
  const {page, command} = await setup('<p>Bonjour</p>');
  try {
    await command('start');
    await page.waitForFunction(() => __deepLOFMPage.status().phase === 'done');
    await page.locator('p').evaluate(element => element.textContent = 'Updated by website');
    await command('restore');
    assert.equal(await page.locator('p').textContent(), 'Updated by website');
  } finally { await page.close(); }
});

test('long text requests stay bounded and oversized pages translate on demand / Довгі сторінки перекладаються поступово', async () => {
  const original = 'Bonjour 😀 '.repeat(600);
  const {page, calls, command} = await setup(`<p>${original}</p>`);
  try {
    await command('start');
    await page.waitForFunction(() => __deepLOFMPage.status().phase === 'done');
    assert.ok(calls.length > 1);
    assert.ok(calls.every(call => call.text.length <= 2400 && !call.text.includes('\ufffd')));
    await command('restore');
    assert.equal(await page.locator('p').textContent(), original);
  } finally { await page.close(); }
  const oversized = await setup(`<p style="width:400px;font:20px/30px monospace">${'Bonjour '.repeat(30000)}</p>`);
  try {
    await oversized.command('start');
    await oversized.page.waitForFunction(() => __deepLOFMPage.status().phase === 'done');
    assert.ok(oversized.calls.length > 0);
    assert.ok(oversized.calls.reduce((sum, call) => sum + call.text.length, 0) < 4000);
    assert.equal((await oversized.command('status')).error, null);
  } finally { await oversized.page.close(); }
});

test('one failed fragment does not prevent later translations / Одна помилка не зупиняє решту тексту', async () => {
  const {page, calls, command} = await setup('<p>Bonjour</p><p>Deuxième</p><p>Troisième</p>', async text =>
    text === 'Deuxième' ? {error: 'translation'} : text.toUpperCase());
  try {
    await command('start');
    await page.waitForFunction(() => __deepLOFMPage.status().phase === 'done' && __deepLOFMPage.status().completed === 2 && __deepLOFMPage.status().failed === 1);
    assert.equal(calls.length, 3);
    assert.equal((await command('status')).failed, 1);
    assert.equal(await page.locator('p').nth(2).textContent(), 'TROISIÈME');
    assert.equal(await page.locator('p').nth(1).textContent(), 'Deuxième');
    await page.evaluate(() => dispatchEvent(new Event('scroll')));
    await page.waitForTimeout(250);
    assert.equal(calls.length, 3);
  } finally { await page.close(); }
});

test('systemic errors stop requests and preserve originals / Загальні помилки зупиняють запити', async () => {
  for (const error of ['setup', 'connection', 'native']) {
    const {page, calls, command} = await setup('<p>Bonjour</p><p>Deuxième</p>', async () => ({error}));
    try {
      await command('start');
      await page.waitForFunction(() => __deepLOFMPage.status().phase === 'error');
      assert.equal(calls.length, 1);
      assert.equal((await command('status')).error, error);
      assert.equal((await command('status')).active, false);
      assert.equal(await page.locator('p').first().textContent(), 'Bonjour');
    } finally { await page.close(); }
  }
});

test('rate limits pause with provider reasons and resume only the unfinished text / Ліміт призупиняє переклад без втрати готового',async()=>{
  let limited = true;
  const {page,calls,command}=await setup('<p>Bonjour</p><p>Deuxième</p><p>Troisième</p>',async text=>{
    if(text==='Deuxième' && limited){limited=false;return {error:'rateLimited',retryAfter:2,providerErrors:[{provider:'Groq',error:'rateLimited'},{provider:'Backup',error:'translation'}]}}
    return text.toUpperCase();
  });
  try{
    await command('start');await page.waitForFunction(()=>__deepLOFMPage.status().phase==='waiting');
    assert.equal((await command('status')).completed,1);assert.equal((await command('status')).failed,0);
    const badge=page.locator('[data-deepl-ofm-progress]');
    assert.match(await badge.getAttribute('aria-label'),/Продовжу через/);
    assert.match(await badge.getAttribute('aria-label'),/Backup: не вдалося перевірити переклад/);
    await page.evaluate(()=>{for(let i=0;i<20;i++)dispatchEvent(new Event('scroll'))});
    await page.waitForTimeout(250);assert.equal(calls.length,2);
    await page.waitForFunction(()=>document.querySelectorAll('p')[2].textContent==='TROISIÈME');
    assert.deepEqual(calls.map(call=>call.text),['Bonjour','Deuxième','Deuxième','Troisième']);
    assert.equal((await command('status')).failed,0);
    await command('restore');assert.equal(await page.locator('p').first().textContent(),'Bonjour');
  }finally{await page.close()}
});

test('rate-limit retries are bounded and long quota waits stop immediately / Повтори обмежені, довгий ліміт зупиняє переклад',async()=>{
  for(const retryAfter of [0,3600]){
    const {page,calls,command}=await setup('<p>Bonjour</p>',async()=>({error:'rateLimited',retryAfter}));
    try{
      await command('start');await page.waitForFunction(()=>__deepLOFMPage.status().phase==='error');
      assert.equal(calls.length,retryAfter===0?4:1);assert.equal((await command('status')).active,false);
      assert.equal(await page.locator('p').textContent(),'Bonjour');
    }finally{await page.close()}
  }
});

test('default quota delays are exactly15,30,60 seconds without early requests / Точні паузи без ранніх запитів',async()=>{
  const {page,calls,command}=await setup('<p>Bonjour</p>',async()=>({error:'rateLimited'}),{clock:true});
  try{
    await command('start');
    for(const [index,seconds] of [15,30,60].entries()){
      const attempt=index+1;
      await advanceUntil(page,()=>__deepLOFMPage.status().phase==='waiting');
      const state=await command('status');assert.equal(state.retryAttempt,attempt);
      const remaining=await page.evaluate(()=>__deepLOFMPage.status().retryAt-Date.now());
      assert.ok(remaining>seconds*1000-1000 && remaining<=seconds*1000);
      const count=calls.length;await page.clock.runFor(remaining-1);assert.equal(calls.length,count);
      await page.clock.runFor(1);
      if(attempt<3)await advanceUntil(page,()=>__deepLOFMPage.status().phase==='waiting');
    }
    await advanceUntil(page,()=>__deepLOFMPage.status().phase==='error');
    assert.equal(calls.length,4);
  }finally{await page.close()}
});

test('stop and navigation cancel a pending quota retry / Зупинка й перехід скасовують повтор після ліміту',async()=>{
  for(const operation of ['stop','navigate']){
    const {page,calls,command}=await setup('<p>Bonjour</p>',async()=>({error:'rateLimited',retryAfter:2}));
    try{
      await command('start');await page.waitForFunction(()=>__deepLOFMPage.status().phase==='waiting');
      if(operation==='stop')await command('stop');else await page.evaluate(()=>{history.pushState({},'','/other-page');dispatchEvent(new PopStateEvent('popstate'))});
      await page.waitForTimeout(2200);assert.equal(calls.length,1);assert.equal((await command('status')).active,false);
    }finally{await page.close()}
  }
});

test('manual continuation after a provider error keeps completed fragments / Ручне продовження зберігає готові фрагменти',async()=>{
  let healthy=false;
  const {page,calls,command}=await setup('<p>Bonjour</p><p>Deuxième</p>',async text=>text==='Deuxième'&&!healthy?{error:'connection'}:text.toUpperCase());
  try{
    await command('start');await page.waitForFunction(()=>__deepLOFMPage.status().phase==='error');
    assert.equal(await page.locator('p').first().textContent(),'BONJOUR');
    healthy=true;await command('start');
    await page.waitForFunction(()=>document.querySelectorAll('p')[1].textContent==='DEUXIÈME');
    assert.deepEqual(calls.map(call=>call.text),['Bonjour','Deuxième','Deuxième']);
    await command('restore');assert.equal(await page.locator('p').first().textContent(),'Bonjour');
  }finally{await page.close()}
});

const positioned = `<style>body {margin:0;height:5000px;overflow-anchor:none} p {position:absolute;margin:0;left:10px;font:20px/20px monospace}</style>
  <p style="top:100px" id="first">Premier</p><p style="top:800px" id="before">Avant</p>
  <p style="top:900px" id="upper">Supérieur</p><p style="top:1100px" id="middle">Milieu</p>
  <p style="top:1800px" id="lower">Inférieur</p><p style="top:1900px" id="after">Après</p>
  <p style="top:3100px" id="last">Dernier</p>`;
async function settled(page) {
  await page.waitForFunction(() => ['done', 'empty'].includes(__deepLOFMPage.status().phase));
  await page.waitForTimeout(250);
  await page.waitForFunction(() => ['done', 'empty'].includes(__deepLOFMPage.status().phase));
}

test('viewport plus exactly20% above/below, starting midpage and scrolling both ways / Межі та прокручування', async () => {
  const {page, calls, command} = await setup(positioned);
  try {
    await page.setViewportSize({width:800,height:720});
    await page.evaluate(() => scrollTo(0,1000));
    await command('start'); await settled(page);
    assert.deepEqual(calls.map(call => call.text).sort(), ['Supérieur','Milieu','Inférieur'].sort());
    assert.equal(calls[0].text,'Milieu');
    assert.equal((await command('status')).active,true);
    await page.evaluate(() => scrollTo(0,3000)); await page.waitForFunction(() => document.querySelector('#last').textContent==='DERNIER');
    await page.evaluate(() => scrollTo(0,0)); await page.waitForFunction(() => document.querySelector('#first').textContent==='PREMIER');
    await page.evaluate(() => scrollTo(0,1000)); await page.waitForTimeout(300);
    assert.equal(calls.filter(call=>call.text==='Milieu').length,1);
    await command('stop');
    await page.evaluate(() => scrollTo(0,1850)); await page.waitForTimeout(250);
    assert.equal(await page.locator('#after').textContent(),'Après');
    await command('restore');
    assert.equal(await page.locator('#middle').textContent(),'Milieu');
    assert.equal(await page.locator('#last').textContent(),'Dernier');
  } finally { await page.close(); }
});

test('new visible content and text revealed by resize translate without another click / Новий текст і зміна розміру', async () => {
  const {page, calls, command} = await setup('<style>body{margin:0;height:3000px}p{position:absolute;top:950px}</style>');
  try {
    await page.setViewportSize({width:800,height:600});
    await command('start'); await settled(page);
    assert.equal((await command('status')).phase,'empty');
    await page.evaluate(() => { const p=document.createElement('p');p.textContent='Nouveau';document.body.append(p); });
    await page.waitForTimeout(200); assert.equal(calls.length,0);
    await page.setViewportSize({width:800,height:900});
    await page.waitForFunction(()=>document.querySelector('p').textContent==='NOUVEAU');
    await page.evaluate(()=>{const p=document.createElement('p');p.style.top='50px';p.textContent='Ajouté';document.body.append(p)});
    await page.waitForFunction(()=>document.body.textContent.includes('AJOUTÉ'));
    await command('restore');
    await page.evaluate(()=>{const p=document.createElement('p');p.style.top='70px';p.textContent='Après arrêt';document.body.append(p)});
    await page.waitForTimeout(250); assert.equal(calls.length,2);
  } finally { await page.close(); }
});

test('scrolling past queued fragments prioritizes the new viewport / Черга враховує новий екран', async () => {
  let complete, requestStarted;
  const started = new Promise(resolve => requestStarted=resolve);
  let count=0;
  const {page,calls,command}=await setup(positioned, text=>{
    if(count++===0){requestStarted();return new Promise(resolve=>complete=resolve)}
    return text.toUpperCase();
  });
  try{
    await page.evaluate(()=>scrollTo(0,1000)); await command('start'); await started;
    await page.evaluate(()=>scrollTo(0,3000)); complete('MILIEU');
    await page.waitForFunction(()=>document.querySelector('#last').textContent==='DERNIER');
    assert.ok(!calls.some(call=>call.text==='Inférieur'));
    assert.equal(await page.locator('#middle').textContent(),'Milieu');
  }finally{await page.close()}
});

test('partially clipped but visible text is translated / Видимий обрізаний текст перекладається',async()=>{
  const {page,calls,command}=await setup('<p style="clip-path:inset(1px)">Bonjour visible</p><div style="height:30px;overflow:hidden"><p style="margin:0">Encore visible</p><p>Hidden overflow</p></div>');
  try{await command('start');await settled(page);assert.deepEqual(calls.map(c=>c.text),['Bonjour visible','Encore visible'])}finally{await page.close()}
});

test('more than3000 offscreen nodes cannot block the current viewport / Багато вузлів не блокують екран', async () => {
  const {page,calls,command}=await setup('<p>Bonjour visible</p><div style="position:absolute;top:5000px">'+Array.from({length:3100},()=>'<p>Bonjour loin</p>').join('')+'</div>');
  try{await command('start');await settled(page);assert.equal(calls.length,1);assert.equal(await page.locator('p').first().textContent(),'BONJOUR VISIBLE')}finally{await page.close()}
});

test('stopping a large scan prevents every provider request / Зупинка великого сканування скасовує всі запити',async()=>{
  const {page,calls}=await setup('<p>Bonjour visible</p><div style="position:absolute;top:5000px">'+Array.from({length:10000},()=>'<p>Bonjour loin</p>').join('')+'</div>');
  try{
    const initialLabel=await page.evaluate(()=>{
      for(const listener of __listeners)listener({type:'page-v2',operation:'start',target:'uk',language:'uk'});
      const label=document.querySelector('[data-deepl-ofm-progress]')?.getAttribute('aria-label');
      for(const listener of __listeners)listener({type:'page-v2',operation:'stop'});
      return label;
    });
    assert.match(initialLabel,/Перевіряю текст/);
    await page.waitForTimeout(200);
    assert.equal(calls.length,0);
    assert.equal(await page.locator('p').first().textContent(),'Bonjour visible');
    assert.equal(await page.evaluate(()=>__deepLOFMPage.status().phase),'stopped');
  }finally{await page.close()}
});

test('restoring while a response is pending discards it and ends observation / Відновлення відкидає пізню відповідь', async () => {
  let complete,notify;const started=new Promise(resolve=>notify=resolve);
  const {page,calls,command}=await setup('<p>Bonjour</p>',()=>{notify();return new Promise(resolve=>complete=resolve)});
  try{
    await command('start');await started;await command('restore');complete('Hello');
    await page.waitForTimeout(200);
    assert.equal((await command('status')).phase,'idle');
    assert.equal(await page.locator('p').textContent(),'Bonjour');
    await page.evaluate(()=>document.body.append(document.createTextNode('Nouveau')));
    await page.waitForTimeout(200);assert.equal(calls.length,1);
  }finally{await page.close()}
});

test('long paragraph translates new ranges on scrolling and restores as one node / Довгий абзац доперекладається', async()=>{
  const original='Bonjour monde. '.repeat(1000);
  const {page,calls,command}=await setup(`<p style="width:320px;font:20px/30px monospace">${original}</p>`);
  try{
    await command('start');await settled(page);const first=calls.length;
    assert.ok(await page.locator('p').textContent().then(t=>t.includes('Bonjour')));
    await page.evaluate(()=>scrollTo(0,document.body.scrollHeight));
    await page.waitForFunction(()=>document.querySelector('p').textContent.endsWith('BONJOUR MONDE. '));
    await settled(page);assert.ok(calls.length>first);const after=calls.length;
    await page.evaluate(()=>scrollTo(0,0));await settled(page);assert.equal(calls.length,after);
    await command('restore');assert.equal(await page.locator('p').textContent(),original);
    assert.equal(await page.locator('p').evaluate(p=>p.childNodes.length),1);
  }finally{await page.close()}
});

test('scroll inside a nested container discovers its next text / Прокручування вкладеної області',async()=>{
  const {page,calls,command}=await setup('<div id="box" style="height:200px;overflow:auto"><p>Bonjour haut</p><div style="height:600px"></div><p>Bonjour bas</p></div>');
  try{
    await command('start');await settled(page);assert.equal(calls.length,1);
    await page.locator('#box').evaluate(box=>box.scrollTop=box.scrollHeight);
    await page.waitForFunction(()=>document.querySelector('#box p:last-child').textContent==='BONJOUR BAS');
  }finally{await page.close()}
});

test('wheel scrolling discovers untouched text and progress follows the current area / Коліщатко та прогрес області',async()=>{
  const {page,calls,command}=await setup('<style>body{margin:0;height:6000px}p{position:absolute;margin:0;left:20px}</style><p style="top:50px">Bonjour haut</p><p style="top:1300px" id="next">Bonjour suivant</p>');
  try{
    await command('start');await settled(page);
    const badge=page.locator('[data-deepl-ofm-progress]');
    assert.match(await badge.getAttribute('aria-label'),/1 із 1/);
    await page.mouse.move(400,400);await page.mouse.wheel(0,1100);
    await page.waitForFunction(()=>document.querySelector('#next').textContent==='BONJOUR SUIVANT');
    await settled(page);
    // Scroll events can schedule another scan after the translation phase is done.
    // Події прокручування можуть запланувати перевірку вже після завершення перекладу.
    await page.waitForFunction(()=>{
      const badges=document.querySelectorAll('[data-deepl-ofm-progress]');
      return badges.length===1 && __deepLOFMPage.status().phase==='done' &&
        /^Ця область: 1 із 1(?:\.|$)/.test(badges[0].getAttribute('aria-label')||'');
    },null,{timeout:5000});
    assert.equal(calls.length,2);
    await command('restore');assert.equal(await badge.count(),0);
  }finally{await page.close()}
});

test('position fallback translates when scroll events are suppressed / Позиція перевіряється без подій прокручування',async()=>{
  const {page,calls,command}=await setup(positioned);
  try{
    await page.evaluate(()=>{
      addEventListener('scroll',event=>event.stopImmediatePropagation(),true);
      visualViewport.addEventListener('scroll',event=>event.stopImmediatePropagation(),true);
    });
    await command('start');await settled(page);
    await page.mouse.move(400,400);await page.mouse.wheel(0,2900);
    await page.waitForFunction(()=>document.querySelector('#last').textContent==='DERNIER');
    assert.ok(calls.some(call=>call.text==='Dernier'));
    await command('stop');const count=calls.length;
    await page.mouse.wheel(0,-1800);await page.waitForTimeout(500);assert.equal(calls.length,count);
  }finally{await page.close()}
});

test('in-page progress shows completed count while the next fragment waits / Прогрес оновлюється під час очікування',async()=>{
  const releases=[];
  const {page,calls,command}=await setup('<p>Bonjour</p><p>Deuxième</p><p>Troisième</p>',text=>new Promise(resolve=>releases.push(()=>resolve(text.toUpperCase()))));
  try{
    await command('start');await page.waitForFunction(()=>__deepLOFMPage.status().total===1);
    const badge=page.locator('[data-deepl-ofm-progress]');
    assert.match(await badge.getAttribute('aria-label'),/0 із 3/);
    releases[0]();await page.waitForFunction(()=>__deepLOFMPage.status().total===2);
    assert.match(await badge.getAttribute('aria-label'),/1 із 3/);
    releases[1]();await page.waitForFunction(()=>__deepLOFMPage.status().total===3);
    assert.match(await badge.getAttribute('aria-label'),/2 із 3/);
    releases[2]();await settled(page);
    assert.match(await badge.getAttribute('aria-label'),/3 із 3/);
    assert.deepEqual(calls.map(call=>call.text),['Bonjour','Deuxième','Troisième']);
  }finally{await page.close()}
});

test('an old injected object cannot prevent the new engine from loading / Старий сценарій не блокує оновлення',async()=>{
  const {page,calls,command}=await setup('<p>Bonjour</p>');
  try{
    await page.evaluate(()=>{
      __deepLOFMPage.dispose();
      globalThis.__deepLOFMPage={status:()=>({phase:'done'})};
      globalThis.__listeners=[];
      __listeners.push(message=>message.type==='page'?Promise.resolve({phase:'idle'}):undefined);
    });
    await page.addScriptTag({path:path.join(__dirname,'../Web/strings.js')});
    await page.addScriptTag({path:path.join(__dirname,'../Web/content.js')});
    await command('start');await settled(page);
    assert.equal((await command('status')).version,'1.0.14');assert.equal(calls.length,1);
    await page.addScriptTag({path:path.join(__dirname,'../Web/strings.js')});
    await page.addScriptTag({path:path.join(__dirname,'../Web/content.js')});
    assert.equal(await page.evaluate(()=>__listeners.length),2);
  }finally{await page.close()}
});

test('technical function links keep exact labels and existing inline formatting / Назви функцій і оформлення зберігаються',async()=>{
  const {page,calls,command}=await setup('<blockquote><p><strong>Step 5:</strong> We use <a href="/train" id="function">train_test_split</a> to divide data.</p></blockquote>');
  try{
    await command('start');await settled(page);
    assert.equal(await page.locator('#function').textContent(),'train_test_split');
    assert.equal(await page.locator('#function').getAttribute('href'),'/train');
    assert.equal(await page.locator('strong').textContent(),'STEP 5:');
    assert.ok(!calls.some(call=>call.text==='train_test_split'));
    await command('restore');assert.equal(await page.locator('p').textContent(),'Step 5: We use train_test_split to divide data.');
  }finally{await page.close()}
});

test('Safari target language survives reopening on other pages / Мова зберігається між сторінками та відкриттями',async()=>{
  let stored={};
  async function popup(){
    const page=await browser.newPage();await page.goto(origin);
    await page.setContent(await fs.readFile(path.join(__dirname,'../Web/popup.html'),'utf8'));
    await page.exposeFunction('__getSettings',()=>stored);
    await page.exposeFunction('__setSettings',value=>{stored={...stored,...value}});
    await page.evaluate(()=>{
      globalThis.browser={
        storage:{local:{get:async()=>__getSettings(),set:async value=>__setSettings(value)}},
        runtime:{sendMessage:async()=>({provider:'Test',target:'en',ready:true,language:'uk',languages:[{code:'en',name:'English'},{code:'uk',name:'Українська'}]})},
        tabs:{query:async()=>[{id:2,url:'https://example.test/other'}],sendMessage:async()=>({phase:'idle',active:false,completed:0,total:0})},
        scripting:{executeScript:async()=>{}}
      };
    });
    await page.addScriptTag({path:path.join(__dirname,'../Web/strings.js')});
    await page.addScriptTag({path:path.join(__dirname,'../Web/popup.js')});
    await page.waitForFunction(()=>!document.getElementById('target').disabled);
    return page;
  }
  const first=await popup();
  try{
    assert.equal(await first.locator('#target').inputValue(),'en');
    await first.locator('#target').selectOption('uk');
    await first.waitForTimeout(50);assert.equal(stored.targetLanguage,'uk');
  }finally{await first.close()}
  const reopened=await popup();
  try{assert.equal(await reopened.locator('#target').inputValue(),'uk')}finally{await reopened.close()}
  stored.targetLanguage='unsupported';
  const fallback=await popup();
  try{assert.equal(await fallback.locator('#target').inputValue(),'en')}finally{await fallback.close()}
});

test('fallback selection persists for subsequent page fragments and appears in progress / Резервний сервіс залишається активним',async()=>{
  const {page,calls,command}=await setup('<p>Bonjour</p><p>Deuxième</p>',async text=>({text:text.toUpperCase(),usingFallback:true,fallbackRequests:1,provider:'Backup'}));
  try{
    await command('start');await settled(page);
    assert.deepEqual(calls.map(call=>call.useFallback),[false,true]);
    assert.deepEqual(calls.map(call=>call.fallbackRequests),[0,1]);
    assert.equal((await command('status')).usingFallback,true);
    assert.match(await page.locator('[data-deepl-ofm-progress]').getAttribute('aria-label'),/Резервний сервіс: Backup/);
    await command('restore');assert.equal((await command('status')).usingFallback,false);
  }finally{await page.close()}
});

test('popup requires a click, shows provider disclosure and fits mobile / Вікно має явний запуск', async () => {
  const page = await browser.newPage({viewport: {width: 320, height: 640}, colorScheme: 'dark'});
  try {
    await page.goto(origin);
    await page.setContent(await fs.readFile(path.join(__dirname, '../Web/popup.html'), 'utf8'));
    await page.addStyleTag({path: path.join(__dirname, '../Web/popup.css')});
    await page.evaluate(() => {
      globalThis.__injections = 0;
      globalThis.browser = {
        storage: {local: {get: async () => ({}), set: async () => {}}},
        runtime: {sendMessage: async () => ({provider: 'Groq', target: 'uk', ready: true, language: 'uk', languages: [{code: 'uk', name: 'Українська'}]})},
        tabs: {query: async () => [{id: 1, url: 'https://example.test'}], sendMessage: async (_id, message) => ({phase: message.operation === 'start' ? 'running' : 'idle', completed: 0, total: 2})},
        scripting: {executeScript: async () => { __injections += 1; }}
      };
    });
    await page.addScriptTag({path:path.join(__dirname,'../Web/strings.js')});
    await page.addScriptTag({path: path.join(__dirname, '../Web/popup.js')});
    await page.waitForFunction(() => !document.getElementById('translate').disabled);
    assert.equal(await page.evaluate(() => __injections), 0);
    assert.equal(await page.locator('#provider').textContent(), 'Groq');
    assert.ok((await page.locator('#notice').textContent()).includes('надіслано'));
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    await fs.mkdir(path.join(__dirname, '../../build/safari-evidence'), {recursive: true});
    await page.screenshot({path: path.join(__dirname, '../../build/safari-evidence/popup-uk-mobile.png')});
    // The main action must also be reachable and usable with the keyboard.
    // Основна дія має бути доступною та придатною до запуску з клавіатури.
    await page.locator('#target').focus();
    await page.keyboard.press('Tab');
    assert.equal(await page.evaluate(() => document.activeElement.id), 'translate');
    await page.keyboard.press('Enter');
    assert.equal(await page.evaluate(() => __injections), 1);
  } finally { await page.close(); }
});

test('desktop popup establishes its width even from a narrow bootstrap viewport / Панель Mac має власну ширину', async () => {
  const page = await browser.newPage({viewport: {width: 118, height: 800}, colorScheme: 'dark'});
  try {
    await page.setContent(await fs.readFile(path.join(__dirname, '../Web/popup.html'), 'utf8'));
    await page.addStyleTag({path: path.join(__dirname, '../Web/popup.css')});
    const size = await page.evaluate(() => ({
      root: document.documentElement.getBoundingClientRect().width,
      body: document.body.getBoundingClientRect().width,
      button: document.getElementById('translate').getBoundingClientRect().width
    }));
    assert.equal(size.root, 320);
    assert.equal(size.body, 320);
    assert.ok(size.button >= 280);
  } finally { await page.close(); }
});

test('touch popup fits a narrow system container / Панель iPhone вміщується у вузьке вікно', async () => {
  const page = await browser.newPage({viewport: {width: 280, height: 640}, isMobile: true, hasTouch: true});
  try {
    await page.setContent(await fs.readFile(path.join(__dirname, '../Web/popup.html'), 'utf8'));
    await page.addStyleTag({path: path.join(__dirname, '../Web/popup.css')});
    assert.equal(await page.evaluate(() => matchMedia('(pointer: coarse)').matches), true);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
    assert.ok(await page.locator('#translate').evaluate(button => button.getBoundingClientRect().width >= 240));
  } finally { await page.close(); }
});

test('inline words share full paragraph context and preserve live links / Слова отримують контекст абзацу', async () => {
  const {page,calls,command}=await setup('<p id="sentence">I sat on the <strong>bank</strong> of the river. <a href="/more">Learn more</a>.</p>');
  try {
    await page.evaluate(()=>{ globalThis.originalLink=document.querySelector('a'); originalLink.addEventListener('click',e=>{e.preventDefault();globalThis.clicked=true}); });
    await command('start');await settled(page);
    assert.equal(calls.length,1);
    assert.equal(calls[0].text,'I sat on the bank of the river. Learn more.');
    assert.deepEqual(calls[0].runs,['I sat on the ','bank',' of the river. ','Learn more','.']);
    assert.equal(await page.locator('strong').textContent(),'BANK');
    await page.locator('a').click();assert.equal(await page.evaluate(()=>clicked),true);
    await command('restore');
    assert.equal(await page.locator('#sentence').textContent(),'I sat on the bank of the river. Learn more.');
    assert.equal(await page.evaluate(()=>originalLink===document.querySelector('a')),true);
  } finally { await page.close(); }
});

test('malformed mapping cannot empty a link or partially overwrite a paragraph / Некоректна відповідь не пошкоджує абзац',async()=>{
  for(const runs of [['Bonjour'],['HELLO ',''],['HELLO ',null]]) {
    const {page,command}=await setup('<p>Bonjour <a href="/keep">monde</a></p>',async()=>({text:'ignored',runs}));
    try {await command('start');await settled(page);assert.equal(await page.locator('p').textContent(),'Bonjour monde');assert.equal((await command('status')).failed,1);}
    finally {await page.close()}
  }
});

test('moving one inline node during translation aborts the entire unit / Перенесення вузла скасовує запис абзацу',async()=>{
  let release,started;const waiting=new Promise(resolve=>started=resolve);
  const {page,command}=await setup('<p id="one">Bonjour <a>monde</a></p><p id="two"></p>',async()=>{started();return new Promise(resolve=>release=resolve)});
  try{
    await command('start');await waiting;
    await page.evaluate(()=>document.querySelector('#two').append(document.querySelector('a')));
    await command('stop');release({text:'HELLO WORLD',runs:['HELLO ','WORLD']});
    await page.waitForTimeout(150);
    assert.equal(await page.locator('#one').textContent(),'Bonjour ');assert.equal(await page.locator('a').textContent(),'monde');
  }finally{await page.close()}
});

test('asymmetric full clipping stays private and visible button labels translate / Прихований текст і видимі кнопки',async()=>{
  const {page,calls,command}=await setup('<p style="clip-path:inset(0 100% 0 0)">Private clipped</p><input type="submit" value="Continue"><input type="text" value="Private field"><p title="Private tooltip">Visible paragraph</p>');
  try{
    await command('start');await settled(page);
    assert.deepEqual(calls.map(call=>call.text),['Continue','Visible paragraph']);
    assert.equal(await page.locator('input[type=submit]').inputValue(),'CONTINUE');
    assert.equal(await page.locator('input[type=text]').inputValue(),'Private field');
    assert.equal(await page.locator('p[title]').getAttribute('title'),'Private tooltip');
    await command('restore');assert.equal(await page.locator('input[type=submit]').inputValue(),'Continue');
  }finally{await page.close()}
});

test('open component roots translate and observe updates while protected hosts stay private / Відкриті компоненти перекладаються',async()=>{
  const {page,calls,command}=await setup('<div id="component"></div><div id="private" translate="no"></div>');
  try{
    await page.evaluate(()=>{
      document.querySelector('#component').attachShadow({mode:'open'}).innerHTML='<p>Bonjour <strong>monde</strong></p>';
      document.querySelector('#private').attachShadow({mode:'open'}).innerHTML='<p>Private component</p>';
    });
    await command('start');await settled(page);
    assert.equal(await page.locator('#component p').textContent(),'BONJOUR MONDE');
    assert.ok(!calls.some(call=>call.text.includes('Private')));
    await page.evaluate(()=>document.querySelector('#component').shadowRoot.querySelector('p').textContent='Nouveau');
    await page.waitForFunction(()=>document.querySelector('#component').shadowRoot.querySelector('p').textContent==='NOUVEAU');
    await command('restore');assert.equal(await page.locator('#component p').textContent(),'Nouveau');
  }finally{await page.close()}
});

test('line breaks and protected inline elements form context boundaries / Розриви рядка та захищений текст розділяють запити',async()=>{
  const {page,calls,command}=await setup('<p>Hello<br>World <code>private code</code> again</p>');
  try{
    await command('start');await settled(page);
    assert.deepEqual(calls.map(call=>call.text.trim()),['Hello','World','again']);
    assert.equal(await page.locator('code').textContent(),'private code');
  }finally{await page.close()}
});

test('large prose splits on complete sentences and preserves whole words / Довгий текст ділиться на речення',async()=>{
  const sentence='This sentence contains several complete words. ';
  const {page,calls,command}=await setup('<p>'+sentence.repeat(100)+'</p>');
  try{
    await command('start');await settled(page);
    assert.ok(calls.length>1);assert.ok(calls.every(call=>call.text.endsWith('. ')));
    await command('restore');assert.equal(await page.locator('p').textContent(),sentence.repeat(100));
  }finally{await page.close()}
});

test('slotted component text translates while hidden slots stay private / Текст у вставках компонентів перекладається',async()=>{
  const {page,calls,command}=await setup('<div id="component"><span>Bonjour visible</span><span slot="private">Private slot</span></div>');
  try{
    await page.evaluate(()=>document.querySelector('#component').attachShadow({mode:'open'}).innerHTML='<p><slot></slot></p><slot name="private" style="visibility:hidden"></slot>');
    await command('start');await settled(page);
    assert.deepEqual(calls.map(call=>call.text),['Bonjour visible']);
    assert.equal(await page.locator('#component > span').first().textContent(),'BONJOUR VISIBLE');
    await command('restore');assert.equal(await page.locator('#component > span').first().textContent(),'Bonjour visible');
  }finally{await page.close()}
});

test('newly visible inline text is independent of completed or failed neighbors / Новий текст не блокується попередніми частинами',async()=>{
  for(const fail of [false,true]) {
    const {page,calls,command}=await setup('<style>body{height:3000px;margin:0}span{position:absolute}</style><p><span style="top:50px">Premier</span><span id="next" style="top:1300px">Deuxième</span></p>',async text=>fail&&text==='Premier'?{error:'translation'}:text.toUpperCase());
    try{
      await command('start');await settled(page);assert.equal(calls.length,1);
      await page.evaluate(()=>scrollTo(0,1100));await page.waitForFunction(()=>document.querySelector('#next').textContent==='DEUXIÈME');await settled(page);
      assert.equal(calls.filter(call=>call.text==='Premier').length,1);
      assert.equal(calls.filter(call=>call.text==='Deuxième').length,1);
    }finally{await page.close()}
  }
});

test('direct text children of open component roots translate / Прямий текст компонента перекладається',async()=>{
  const {page,calls,command}=await setup('<div id="component"></div>');
  try{
    await page.evaluate(()=>document.querySelector('#component').attachShadow({mode:'open'}).textContent='Bonjour composant');
    await command('start');await settled(page);assert.deepEqual(calls.map(call=>call.text),['Bonjour composant']);
    await command('restore');assert.equal(await page.locator('#component').evaluate(e=>e.shadowRoot.textContent),'Bonjour composant');
  }finally{await page.close()}
});

test('a provider error clears the previous local indicator / Помилка скидає попередню ознаку локального перекладу',async()=>{
  const {page,command}=await setup('<p>Bonjour</p><p>Deuxième</p>',async text=>text==='Bonjour'?{text:'HELLO',usingFallback:false,local:true}:{error:'connection'});
  try{
    await command('start');await page.waitForFunction(()=>__deepLOFMPage.status().phase==='error');
    assert.equal((await command('status')).local,false);
    assert.doesNotMatch(await page.locator('[data-deepl-ofm-progress]').getAttribute('aria-label'),/Apple/);
  }finally{await page.close()}
});

test('popup explains local-first routing and labels the active local engine / Панель пояснює локальний переклад',async()=>{
  const page=await browser.newPage({viewport:{width:320,height:640},colorScheme:'dark'});
  try{
    await page.goto(origin);await page.setContent(await fs.readFile(path.join(__dirname,'../Web/popup.html'),'utf8'));
    await page.addStyleTag({path:path.join(__dirname,'../Web/popup.css')});
    await page.evaluate(()=>{
      globalThis.browser={
        storage:{local:{get:async()=>({}),set:async()=>{}}},
        runtime:{sendMessage:async()=>({provider:'Groq',fallbackProvider:'Ollama Cloud',localEnabled:true,target:'uk',ready:true,language:'uk',languages:[{code:'uk',name:'Українська'}]})},
        tabs:{query:async()=>[{id:1,url:'https://example.test'}],sendMessage:async()=>({phase:'done',active:true,hasTranslation:true,completed:1,total:1,usingFallback:true,fallbackProvider:'Ollama Cloud',local:true})},
        scripting:{executeScript:async()=>{}}
      };
    });
    await page.addScriptTag({path:path.join(__dirname,'../Web/strings.js')});
    await page.addScriptTag({path:path.join(__dirname,'../Web/popup.js')});
    await page.waitForFunction(()=>document.querySelector('#provider').textContent==='Apple на пристрої');
    assert.match(await page.locator('#notice').textContent(),/Спочатку пробуємо встановлені мови Apple/);
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
    await page.screenshot({path:path.join(__dirname,'../../build/apple-context-implementation/local-popup.png')});
  }finally{await page.close()}
});

test('popup distinguishes scanning, waiting and continuation in both languages / Панель пояснює перевірку, паузу й продовження',async()=>{
  for(const language of ['en','uk'])for(const phase of ['scanning','waiting','error']){
    const page=await browser.newPage({viewport:{width:320,height:700}});
    try{
      await page.goto(origin);await page.setContent(await fs.readFile(path.join(__dirname,'../Web/popup.html'),'utf8'));
      await page.addStyleTag({path:path.join(__dirname,'../Web/popup.css')});
      await page.evaluate(({language,phase})=>{
        const state={phase:phase==='scanning'?'running':phase,scanning:phase==='scanning',active:phase!=='error',hasTranslation:true,error:'connection',completed:1,total:2,retryAttempt:2,retryAt:Date.now()+30000,providerErrors:[{provider:'Groq',error:'rateLimited'},{provider:'Backup',error:'translation'}]};
        globalThis.browser={storage:{local:{get:async()=>({}),set:async()=>{}}},runtime:{sendMessage:async()=>({provider:'Groq',target:'uk',language,ready:true,languages:[{code:'uk',name:'Українська'}]})},tabs:{query:async()=>[{id:1,url:'https://example.test'}],sendMessage:async()=>state},scripting:{executeScript:async()=>{}}};
      },{language,phase});
      await page.addScriptTag({path:path.join(__dirname,'../Web/strings.js')});
      await page.addScriptTag({path:path.join(__dirname,'../Web/popup.js')});
      const status=page.locator('#status');
      await page.waitForFunction(()=>document.querySelector('#status').textContent.length>0 && !document.querySelector('#restore').hidden);
      if(phase==='scanning')assert.match(await status.textContent(),language==='uk'?/Перевіряю/:/Checking/);
      if(phase==='waiting'){
        assert.match(await status.textContent(),language==='uk'?/Продовжу через/:/Continuing in/);
        assert.match(await status.textContent(),/Groq:/);assert.match(await status.textContent(),/Backup:/);
      }
      const button=page.locator('#translate');
      if(phase==='error')assert.equal(await button.textContent(),language==='uk'?'Продовжити переклад':'Continue translation');
      assert.equal(await button.isDisabled(),phase!=='error');
      assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
      await fs.mkdir(path.join(__dirname,'../../build/qa-audit/ui'),{recursive:true});
      await page.screenshot({path:path.join(__dirname,`../../build/qa-audit/ui/${engineName}-${language}-${phase}.png`)});
    }finally{await page.close()}
  }
});

test('a constantly changing large page still translates and settles / Велика сторінка з постійними змінами перекладається',async()=>{
  const {page,calls,command}=await setup('<div id="a" style="position:absolute">.</div>'+Array.from({length:5000},(_,i)=>`<div><div><p>Paragraph <b>number</b> ${i} text</p></div></div>`).join(''));
  try{
    await page.evaluate(()=>{let i=0;setInterval(()=>{document.querySelector('#a').style.transform=`translateX(${i++%50}px)`},16)});
    await command('start');
    await page.waitForFunction(()=>document.querySelector('p').textContent==='PARAGRAPH NUMBER 0 TEXT',null,{timeout:15000});
    assert.ok(calls.length>0);
  }finally{await page.close()}
});

test('rescans skip styles of translated text that left the screen / Повторна перевірка не рахує стилі позаекранного перекладу',async()=>{
  const {page,command}=await setup('<style>body{margin:0}p{height:40px;margin:0}</style>'+Array.from({length:60},(_,i)=>`<p>Paragraph ${i}</p>`).join('')+'<div style="height:5000px"></div>');
  try{
    await command('start');await settled(page);
    await page.evaluate(()=>scrollTo(0,document.body.scrollHeight));await settled(page);
    await page.evaluate(()=>{const read=getComputedStyle;globalThis.__styles=0;globalThis.getComputedStyle=(...args)=>{__styles+=1;return read(...args)};dispatchEvent(new Event('resize'))});
    await settled(page);
    assert.equal(await page.evaluate(()=>__styles),0);
  }finally{await page.close()}
});

test('named submit buttons keep the value sent with the form / Кнопка з іменем зберігає дані форми',async()=>{
  const {page,calls,command}=await setup('<form><input type="submit" name="action" value="Delete"><input type="submit" value="Continue"><input type="submit" name="" value="Send"></form>');
  try{
    await command('start');await settled(page);
    assert.equal(await page.evaluate(()=>new FormData(document.forms[0],document.querySelector('[name=action]')).get('action')),'Delete');
    assert.deepEqual(calls.map(call=>call.text),['Continue','Send']);
  }finally{await page.close()}
});

test('returning detached text is retranslated from cache and restores the original / Повернутий вузол не перекладається двічі',async()=>{
  for(const whileDetached of [false,true]){
    const {page,calls,command}=await setup('<p id="tab">Hello world</p><p>Other</p>',async text=>'UK '+text);
    try{
      await command('start');await page.waitForFunction(()=>document.querySelector('#tab').textContent==='UK Hello world');await settled(page);
      await page.evaluate(()=>{globalThis.tab=document.querySelector('#tab');tab.remove()});await page.waitForTimeout(whileDetached?0:400);
      if(whileDetached){
        await command('restore');await page.evaluate(()=>document.body.append(tab));
      }else{
        await page.evaluate(()=>document.body.append(tab));
        await page.waitForFunction(()=>tab.textContent==='UK Hello world');await settled(page);
        assert.equal(await page.evaluate(()=>tab.textContent),'UK Hello world');
        assert.deepEqual(calls.map(call=>call.text),['Hello world','Other']);
        assert.equal((await command('status')).skipped,0);
        await command('restore');
      }
      assert.equal(await page.evaluate(()=>tab.textContent),'Hello world');
    }finally{await page.close()}
  }
});

test('one answer from the other provider does not switch the page / Одна відповідь іншого сервісу не перемикає сторінку',async()=>{
  const {page,calls,command}=await setup('<p>GitHub</p><p>Deuxième</p>',async text=>({text,usingFallback:false,fallbackRequests:0,provider:'Backup'}));
  try{
    await command('start');await settled(page);
    assert.deepEqual(calls.map(call=>call.useFallback),[false,false]);
    const state=await command('status');
    assert.equal(state.failed,0);assert.equal(state.completed,2);assert.equal(state.usingFallback,false);
  }finally{await page.close()}
});

test('section links and an identical address keep translating while a route change stops / Розділи сторінки не зупиняють переклад',async()=>{
  const {page,calls,command}=await setup('<a id="jump" href="#next">Jump</a><p>First</p><div style="height:3000px"></div><p id="next">Second</p>');
  try{
    await command('start');await settled(page);
    await page.evaluate(()=>{history.replaceState({y:1},'',location.href);history.pushState({y:2},'',location.href);dispatchEvent(new PopStateEvent('popstate'))});
    assert.equal((await command('status')).active,true);
    await page.locator('#jump').click();
    await page.waitForFunction(()=>document.querySelector('#next').textContent==='SECOND');
    assert.equal(new URL(page.url()).hash,'#next');assert.equal((await command('status')).active,true);
    const count=calls.length;
    await page.evaluate(()=>{history.pushState({},'','#/orders');dispatchEvent(new PopStateEvent('popstate'))});
    assert.equal((await command('status')).phase,'stopped');assert.equal(calls.length,count);
  }finally{await page.close()}
});

test('starting again after Stop sends only unfinished text / Повторний запуск після зупинки надсилає лише решту',async()=>{
  let release;
  const {page,calls,command}=await setup('<p>First</p><p>Second</p>',text=>text==='Second'&&!release?new Promise(resolve=>release=()=>resolve('LATE')):text.toUpperCase());
  try{
    await command('start');await page.waitForFunction(()=>__deepLOFMPage.status().total===2);
    await command('stop');assert.equal(await page.locator('p').first().textContent(),'FIRST');
    await command('start');await settled(page);release();await page.waitForTimeout(100);
    assert.deepEqual(calls.map(call=>call.text),['First','Second','Second']);
    assert.equal(await page.locator('p').last().textContent(),'SECOND');
    const state=await command('status');assert.equal(state.completed,2);assert.equal(state.total,2);
    await command('restore');assert.deepEqual(await page.locator('p').allTextContents(),['First','Second']);
  }finally{await page.close()}
});

test('repeated labels use one request until provider settings change / Однакові написи перекладаються одним запитом',async()=>{
  const {page,calls}=await setup('<div>'+'<div><button>Reply</button></div>'.repeat(12)+'</div>');
  const send=(operation,source)=>page.evaluate(message=>__listeners[0]({type:'page-v2',target:'uk',language:'en',...message}),{operation,source});
  try{
    await send('start','one');await settled(page);
    assert.equal(calls.length,1);assert.ok((await page.locator('button').allTextContents()).every(text=>text==='REPLY'));
    await send('restore');await send('start','one');await settled(page);assert.equal(calls.length,1);
    await send('restore');await send('start','two');await settled(page);assert.equal(calls.length,2);
  }finally{await page.close()}
});

test('the translation cache is bounded / Кеш перекладів обмежений',async()=>{
  const {page,calls,command}=await setup('<p>First</p>');
  try{
    await command('start');await settled(page);
    await page.evaluate(()=>{document.body.innerHTML='<style>body{margin:0;font:1px/1px sans-serif}p{margin:0}</style>'+Array.from({length:1000},(_,i)=>`<p style="float:left">w${i}</p>`).join('')});
    await page.waitForFunction(()=>__deepLOFMPage.status().completed===1001,null,{timeout:20000});
    const before=calls.length;
    await page.evaluate(()=>{document.body.innerHTML='<p>w999</p><p>First</p>'});
    await page.waitForFunction(()=>document.body.textContent==='W999FIRST');
    assert.equal(calls.length,before+1);
  }finally{await page.close()}
});

test('a ticking countdown backs off and then waits for quiet text / Зворотний відлік не надсилає запити без кінця',async()=>{
  for(const replaceNode of [false,true]){
    const {page,calls,command}=await setup('<p>Static</p><p id="tick">Ends in 9999 seconds</p>',undefined,{clock:true});
    try{
      await command('start');await advanceUntil(page,()=>__deepLOFMPage.status().completed===2);
      await page.evaluate(replaceNode=>{
        let left=9999;const tick=document.querySelector('#tick');
        globalThis.__ticking=setInterval(()=>{const text=`Ends in ${--left} seconds`;if(replaceNode)tick.textContent=text;else tick.firstChild.nodeValue=text},1000);
      },replaceNode);
      const run=async seconds=>{for(let index=0;index<seconds*4;index++)await page.clock.runFor(250)};
      await run(40);const early=calls.length;
      assert.ok(early>=5&&early<=11,`Requests after 40s: ${early}`);
      await run(180);const limit=calls.length;
      assert.ok(limit<=13,`Requests after 220s: ${limit}`);
      await run(60);assert.equal(calls.length,limit);
      await page.evaluate(()=>clearInterval(__ticking));await run(35);
      assert.match(await page.locator('#tick').textContent(),/^ENDS IN/);assert.equal(calls.length,limit+1);
    }finally{await page.close()}
  }
});

test('a site that keeps its own text costs one request and no endless rewriting / Сайт, що повертає свій текст, не створює циклу',async()=>{
  const {page,calls,command}=await setup('<p id="live">Live</p>');
  try{
    await page.evaluate(()=>{globalThis.__rewrites=0;const node=document.querySelector('#live').firstChild;setInterval(()=>{if(node.nodeValue!=='Live'){__rewrites+=1;node.nodeValue='Live'}},20)});
    await command('start');await page.waitForTimeout(5000);
    assert.equal(calls.length,1);assert.ok(await page.evaluate(()=>__rewrites)<=15);
  }finally{await page.close()}
});

test('a hidden tab sends nothing and continues when shown / Фонова вкладка нічого не надсилає',async()=>{
  const {page,calls,command}=await setup('<p>First</p>');
  const show=hidden=>page.evaluate(hidden=>{Object.defineProperty(document,'hidden',{configurable:true,value:hidden});document.dispatchEvent(new Event('visibilitychange'))},hidden);
  try{
    await command('start');await settled(page);await show(true);
    await page.evaluate(()=>{const p=document.createElement('p');p.textContent='Second';document.body.append(p)});
    await page.waitForTimeout(500);assert.equal(calls.length,1);
    await show(false);await page.waitForFunction(()=>document.querySelectorAll('p')[1].textContent==='SECOND');
    assert.equal(calls.length,2);
  }finally{await page.close()}
});

test('a lost native reply times out with a loading message and can continue / Втрачена відповідь не блокує переклад',async()=>{
  let lost=true;
  const {page,calls}=await setup('<p>First</p>',text=>lost?new Promise(()=>{}):text.toUpperCase(),{clock:true});
  const start=()=>page.evaluate(()=>__listeners[0]({type:'page-v2',operation:'start',target:'uk',language:'en',timeout:35}));
  try{
    await start();for(let tick=0;tick<100&&!calls.length;tick++)await page.clock.runFor(10);
    await page.clock.runFor(33000);assert.equal(await page.evaluate(()=>__deepLOFMPage.status().phase),'running');
    await page.clock.runFor(2100);await advanceUntil(page,()=>__deepLOFMPage.status().phase==='error');
    assert.equal(await page.evaluate(()=>__deepLOFMPage.status().error),'timeout');
    const label=await page.locator('[data-deepl-ofm-progress]').getAttribute('aria-label');
    assert.match(label,/slow or still loading/);assert.doesNotMatch(label,/connect/i);
    lost=false;await start();await advanceUntil(page,()=>document.querySelector('p').textContent==='FIRST');
  }finally{await page.close()}
});

test('a rate-limit pause is announced once while the visible countdown runs / Паузу оголошуємо один раз',async()=>{
  const {page,command}=await setup('<p>Bonjour</p>',async()=>({error:'rateLimited',retryAfter:30}),{captureProgressShadow:true});
  try{
    await command('start');await page.waitForFunction(()=>__deepLOFMPage.status().phase==='waiting');
    const read=()=>page.evaluate(()=>({label:document.querySelector('[data-deepl-ofm-progress]').getAttribute('aria-label'),text:__progressRoot.querySelector('span').textContent,hidden:__progressRoot.querySelector('span').getAttribute('aria-hidden')}));
    const first=await read();await page.waitForTimeout(1500);const second=await read();
    assert.equal(second.label,first.label);assert.match(second.label,/30/);assert.notEqual(second.text,first.text);assert.equal(second.hidden,'true');
  }finally{await page.close()}
});

test('popup and badge support all nine app languages / Панель і плашка мають усі дев’ять мов',async()=>{
  const languages=['en','uk','ru','de','fr','es','pl','pt','it'];
  const {page}=await setup('<p>Bonjour</p>');
  try{
    const all=await page.evaluate(()=>__deepLOFMStrings);
    assert.deepEqual(Object.keys(all).sort(),[...languages].sort());
    const holes=text=>(text.match(/\{\w+\}/g)||[]).sort();
    for(const language of languages)for(const key of Object.keys(all.en)){
      assert.ok(all[language][key]?.trim(),`${language}.${key}`);assert.deepEqual(holes(all[language][key]),holes(all.en[key]),`${language}.${key}`);
      if(language!=='en'&&!['local'].includes(key))assert.notEqual(all[language][key],all.en[key],`${language}.${key}`);
    }
    for(const language of languages){
      const label=await page.evaluate(language=>{for(const listener of __listeners){listener({type:'page-v2',operation:'start',target:'uk',language});listener({type:'page-v2',operation:'stop'})}return document.querySelector('[data-deepl-ofm-progress]').getAttribute('aria-label')},language);
      assert.ok(label.startsWith(all[language].badgeStopped),`${language}: ${label}`);
    }
    for(const language of languages){
      const popup=await browser.newPage({viewport:{width:320,height:700}});
      try{
        await popup.goto(origin);await popup.setContent(await fs.readFile(path.join(__dirname,'../Web/popup.html'),'utf8'));
        await popup.addStyleTag({path:path.join(__dirname,'../Web/popup.css')});
        await popup.evaluate(language=>{
          globalThis.__sent=[];globalThis.__files=[];
          globalThis.browser={storage:{local:{get:async()=>({}),set:async()=>{}}},runtime:{sendMessage:async()=>({provider:'Groq',target:'uk',language,ready:true,source:'abc',timeout:35,languages:[{code:'uk',name:'Українська'}]})},
            tabs:{query:async()=>[{id:1,url:'https://example.test'}],sendMessage:async(_,message)=>{__sent.push(message);return message.type==='page-v2'?{phase:'error',error:'timeout',active:false,hasTranslation:true,completed:1,total:2,providerErrors:[{provider:'Groq',error:'timeout'}]}:undefined}},
            scripting:{executeScript:async options=>{__files.push(...options.files)}}};
        },language);
        await popup.addScriptTag({path:path.join(__dirname,'../Web/strings.js')});
        await popup.addScriptTag({path:path.join(__dirname,'../Web/popup.js')});
        await popup.waitForFunction(()=>!document.querySelector('#restore').hidden);
        assert.equal(await popup.locator('#translate').textContent(),all[language].resume);
        assert.equal(await popup.locator('#notice').textContent(),all[language].notice);
        const status=await popup.locator('#status').textContent();
        assert.ok(status.startsWith(all[language].timeout)&&status.includes(all[language].reason_timeout),status);
        assert.ok(await popup.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),language);
        await popup.locator('#translate').click();await popup.waitForFunction(()=>__sent.some(message=>message.operation==='start'));
        assert.deepEqual(await popup.evaluate(()=>__files),['strings.js','content.js']);
        const sent=await popup.evaluate(()=>__sent.find(message=>message.operation==='start'));
        assert.equal(sent.source,'abc');assert.equal(sent.timeout,35);assert.equal(sent.language,language);
      }finally{await popup.close()}
    }
  }finally{await page.close()}
});

test('source line breaks are sent as spaces, preformatted ones are kept / Переноси коду сторінки надсилаємо як пробіли',async()=>{
  const {page,calls,command}=await setup('<p id="a">The main\n      room is being\n      repaired.</p><p id="b">Read the\n   <a href="/x">whole\n   story</a> now.</p><p id="c" style="white-space:pre-wrap">First line\nSecond line</p>');
  await command('start');
  await page.waitForFunction(()=>document.querySelector('#c').textContent.includes('SECOND LINE'));
  const texts=calls.filter(call=>call.operation==='translate').map(call=>call.text);
  assert.ok(texts.includes('The main room is being repaired.'),JSON.stringify(texts));
  assert.ok(texts.includes('Read the whole story now.'),JSON.stringify(texts));
  assert.ok(texts.includes('First line\nSecond line'),JSON.stringify(texts));
  const linked=calls.find(call=>call.runs);assert.equal(linked.runs.join(''),linked.text);
  assert.equal(await page.textContent('#a'),'THE MAIN ROOM IS BEING REPAIRED.');
  await command('restore');
  assert.equal(await page.textContent('#a'),'The main\n      room is being\n      repaired.');
  assert.equal(await page.textContent('#b a'),'whole\n   story');
  await page.close();
});

// Safari keeps the previous popup until it restarts; that popup injects content.js alone.
// Safari тримає попередню панель до перезапуску, а вона вставляє лише content.js.
test('translates when an old popup injects only the page script / Працює зі старою панеллю',async()=>{
  const {page,command}=await setup('<p>Hello world</p>',async text=>text.toUpperCase(),{oldPopup:true});
  try{
    await command('start');await settled(page);
    assert.equal(await page.textContent('p'),'HELLO WORLD');
    const label=await page.locator('[data-deepl-ofm-progress]').getAttribute('aria-label');
    assert.ok(label && !label.includes('undefined'),label);
  }finally{await page.close()}
});

test('built-in badge texts match the English table / Вбудовані тексти збігаються з таблицею',async()=>{
  const source=await fs.readFile(path.join(__dirname,'../Web/content.js'),'utf8');
  const built=Function('return '+source.match(/const builtIn = (\{[\s\S]*?\n  \});/)[1])();
  Function(await fs.readFile(path.join(__dirname,'../Web/strings.js'),'utf8'))();
  const en=globalThis.__deepLOFMStrings.en;delete globalThis.__deepLOFMStrings;
  const needed=Object.keys(en).filter(key=>/^(badge|reason_)/.test(key)||['scanning','fallback'].includes(key));
  assert.deepEqual(Object.keys(built).sort(),needed.sort());
  for(const key of needed)assert.equal(built[key],en[key],key);
});

test('popup tells a failed start apart from a page Safari forbids / Різні причини невдалого запуску',async()=>{
  for(const [failing,expected] of [['inject',/regular website/],['start',/Quit Safari/]]){
    const page=await browser.newPage();
    try{
      await page.goto(origin);
      await page.setContent(await fs.readFile(path.join(__dirname,'../Web/popup.html'),'utf8'));
      await page.evaluate(failing=>{
        globalThis.browser={
          storage:{local:{get:async()=>({}),set:async()=>{}}},
          runtime:{sendMessage:async()=>({provider:'Test',target:'en',ready:true,language:'en',languages:[{code:'en',name:'English'}]})},
          tabs:{query:async()=>[{id:1,url:'https://example.test'}],sendMessage:async(_id,message)=>message.operation==='status'?{phase:'idle',completed:0,total:0}:undefined},
          scripting:{executeScript:async()=>{if(failing==='inject')throw new Error('denied')}}
        };
      },failing);
      await page.addScriptTag({path:path.join(__dirname,'../Web/strings.js')});
      await page.addScriptTag({path:path.join(__dirname,'../Web/popup.js')});
      await page.locator('#translate:not([disabled])').click();
      await page.waitForFunction(()=>/regular|Quit/.test(document.getElementById('status').textContent));
      assert.match(await page.locator('#status').textContent(),expected,failing);
    }finally{await page.close()}
  }
});

const missingLanguage = {source:'zh-Hans', target:'uk', title:'китайська (спрощена) → українська', platform:'mac'};
const badgeState = page => page.evaluate(() => {
  const download = [...__progressRoot.querySelectorAll('button')].find(button => button.textContent === 'Завантажити');
  return {label: document.querySelector('[data-deepl-ofm-progress]').getAttribute('aria-label'), download: Boolean(download) && !download.hidden};
});
const pressDownload = page => page.evaluate(() => [...__progressRoot.querySelectorAll('button')].find(button => button.textContent === 'Завантажити').click());

test('a failure names the language to download and the button asks the app / Помилка називає незавантажену мову, а кнопка звертається до застосунку',async()=>{
  for(const failure of [{error:'rateLimited',retryAfter:600},{error:'rateLimited',retryAfter:30},{error:'setup'},{error:'translation'}]){
    const {page,calls,command}=await setup('<p>Bonjour</p>',async text=>text===undefined?{opened:true}:{...failure,missingLanguage},{captureProgressShadow:true});
    try{
      await command('start');await page.waitForFunction(()=>['error','waiting','done'].includes(__deepLOFMPage.status().phase));
      const state=await badgeState(page);
      assert.match(state.label,/Локальний переклад не завантажено: китайська \(спрощена\) → українська\./);assert.equal(state.download,true);
      await pressDownload(page);await page.waitForTimeout(50);
      assert.deepEqual(calls.at(-1),{operation:'downloadLanguage',source:'zh-Hans',target:'uk'});
      assert.doesNotMatch((await badgeState(page)).label,/Системні параметри/);
    }finally{await page.close()}
  }
});

test('the badge explains the manual way when the app cannot be opened / Якщо застосунок не відкрився, плашка пояснює ручний шлях',async()=>{
  const {page,command}=await setup('<p>Bonjour</p>',async text=>text===undefined?{opened:false}:{error:'connection',missingLanguage},{captureProgressShadow:true});
  try{
    await command('start');await page.waitForFunction(()=>__deepLOFMPage.status().phase==='error');
    await pressDownload(page);
    await page.waitForFunction(()=>document.querySelector('[data-deepl-ofm-progress]').getAttribute('aria-label').includes('Мови перекладу'));
  }finally{await page.close()}
});

test('a failure without a missing language offers no download / Без відсутньої мови кнопки немає',async()=>{
  const {page,command}=await setup('<p>Bonjour</p>',async()=>({error:'connection'}),{captureProgressShadow:true});
  try{
    await command('start');await page.waitForFunction(()=>__deepLOFMPage.status().phase==='error');
    const state=await badgeState(page);
    assert.equal(state.download,false);assert.doesNotMatch(state.label,/не завантажено/);
  }finally{await page.close()}
});
