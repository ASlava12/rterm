// Isolated headless browser, no debugging TCP endpoint and no shared profile.
import {spawn} from 'node:child_process';
import {mkdtempSync, rmSync, readFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';
const url = readFileSync(0,'utf8').trim();
const profile = mkdtempSync(join(tmpdir(),'rtweb-'));
const chrome = spawn(process.env.CHROME || (process.platform === 'darwin'
  ? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' : 'chromium'),
  ['--headless','--disable-background-networking','--disable-extensions','--no-first-run',
    '--no-default-browser-check','--remote-debugging-pipe','--user-data-dir='+profile,'about:blank'],
  {stdio:['ignore','ignore','ignore','pipe','pipe']});
const pending = new Map();
let n = 0, buffer = '', sessionId;
function rpc(method,params={}) {
  const id = ++n;
  return new Promise((resolve,reject) => {
    pending.set(id,{resolve,reject});
    chrome.stdio[3].write(JSON.stringify({id,method,params,sessionId})+'\0');
  });
}
chrome.stdio[4].setEncoding('utf8');
chrome.stdio[4].on('data',data=>{
  const parts=(buffer+data).split('\0');
  buffer=parts.pop();
  for (const part of parts){
    const event=JSON.parse(part);
    const entry=pending.get(event.id);
    if(!entry) continue;
    pending.delete(event.id);
    if(event.error) entry.reject(new Error(event.error.message));
    else entry.resolve(event.result);
  }
});
const watchdog=setTimeout(()=>{chrome.kill();process.exitCode=1;},30000);
const evaluate=async expression=>(await rpc('Runtime.evaluate',{expression,returnByValue:true})).result.value;
async function waitFor(text) {
  for(let i=0;i<80;i++){
    if(await evaluate('document.body?.innerText.includes('+JSON.stringify(text)+')')) return;
    await delay(150);
  }
  throw Error('Missing '+text+': '+await evaluate('document.body?.innerText'));
}
try {
  const {targetId} = await rpc('Target.createTarget',{url:'about:blank'});
  ({sessionId}=await rpc('Target.attachToTarget',{targetId,flatten:true}));
  await rpc('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:true});
  await rpc('Page.navigate',{url});
  await waitFor('READY_BROWSER');
  assert.equal(await evaluate('location.hash'),'');
  assert.equal(await evaluate('document.body.innerText.includes("LOCAL_DRAFT")'),false);
  assert.equal(await evaluate('document.querySelector("#chat script")'),null);
  assert.equal(await evaluate('document.documentElement.scrollWidth'),390);
  await evaluate(`const area=document.querySelector('textarea');area.value='MOBILE_MESSAGE';area.dispatchEvent(new Event('input'));document.querySelector('form button').click()`);
  await waitFor('END_BROWSER');
  assert.equal(await evaluate('document.querySelector("textarea").value'),'');
  assert.equal(await evaluate('document.querySelectorAll("#chat .ask").length'),2);
  assert.equal(await evaluate('document.querySelectorAll("#tools li").length'),1);
  await evaluate(`area.value='STOP_ME';area.dispatchEvent(new Event('input'));document.querySelector('form button').click()`);
  await waitFor('Ждёт решения в rterm');
  await evaluate('document.querySelector("#stop").click()');
  await waitFor('Можно отправить запрос');
} finally {
  clearTimeout(watchdog);
  chrome.kill();
  if (chrome.exitCode===null && chrome.signalCode===null) await new Promise(resolve=>chrome.once('exit',resolve));
  rmSync(profile,{recursive:true,force:true,maxRetries:4});
}
