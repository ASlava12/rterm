'use strict';
const key = location.hash.slice(1);
history.replaceState(null, '', '/');
const get = id => document.getElementById(id);
const form = document.querySelector('form');
const draft = form.querySelector('textarea');
const send = form.querySelector('button');
const stop = get('stop');
const labels = {completed:'Готово', failed:'Ошибка', in_progress:'В работе', pending:'Ожидание'};
let current, writing = false, timer, epoch = 0, last;
function controls() {
  send.disabled = writing || !current?.send || !draft.value.trim();
  stop.disabled = writing;
}
function item(tag, text, cls = '') {
  const el = document.createElement(tag);
  el.textContent = text;
  el.className = cls;
  return el;
}
function render(data) {
  const follow = !last || document.documentElement.scrollHeight - scrollY - innerHeight < 90;
  current = data;
  get('mode').textContent = data.mode;
  get('life').textContent = Math.ceil(data.seconds / 60) + ' мин';
  get('status').textContent = data.pending ? 'Ждёт решения в rterm' :
    data.busy ? 'Rook работает…' : data.send ? 'Можно отправить запрос' :
    data.mode === 'Просмотр' ? 'Только просмотр' : 'Проверьте состояние чата в rterm';
  const content = JSON.stringify([data.turns,data.actions,data.agents]);
  if (last !== content) {
    last = content;
    get('chat').replaceChildren(...data.turns.flatMap(t => [
      item('p',t.question,'ask'), ...(t.answer ? [item('p',t.answer,'answer')] : [])
    ]));
    const rows = [...data.actions, ...data.agents];
    get('activity').hidden = !rows.length;
    get('tools').replaceChildren(...rows.map(t => {
      const row = item('li',t.title);
      row.append(item('span',labels[t.status] || t.status,t.status));
      return row;
    }));
  }
  form.hidden = data.mode === 'Просмотр';
  stop.hidden = !data.stop;
  controls();
  if (follow) scrollTo(0,document.documentElement.scrollHeight);
}
async function request(command) {
  const reply = await fetch('/api',{method:'POST',headers:{'X-Rterm-Key':key,'Content-Type':'application/json'},
    body:JSON.stringify(command),cache:'no-store',credentials:'omit',redirect:'error',signal:AbortSignal.timeout(8000)});
  if (!reply.ok) throw reply.status;
  return reply.json();
}
async function refresh() {
  const version = ++epoch;
  try {
    const data = await request({action:'state'});
    if (version === epoch) render(data);
  } catch (e) {
    if (version !== epoch) return;
    current = last = null;
    controls();
    get('chat').replaceChildren();
    get('tools').replaceChildren();
    get('activity').hidden = stop.hidden = true;
    get('mode').textContent = get('life').textContent = '';
    get('status').textContent = e === 403 ? 'Откройте полную ссылку из rterm' : 'Нет связи. Проверьте ссылку и SSH-туннель.';
    if (e === 403) return;
  }
  if (version === epoch) timer = setTimeout(refresh,current?.busy ? 850 : 2500);
}
async function write(action) {
  if (writing || !current?.[action]) return;
  const text = draft.value;
  ++epoch;
  clearTimeout(timer);
  writing = true;
  controls();
  get('error').textContent = '';
  try {
    await request({action,version:current.version,...(action === 'send' ? {text} : {})});
    if (action === 'send' && draft.value === text) draft.value = '';
  } catch (e) {
    get('error').textContent = e === 400 ? 'Введите обычный запрос до 8 КБ без команд / и @.' :
      e === 409 ? 'Состояние изменилось. Действие отклонено.' : 'Нет подтверждения. Проверьте чат перед повтором.';
  }
  await refresh();
  writing = false;
  controls();
}
form.onsubmit = event => {event.preventDefault(); if (!send.disabled) write('send');};
draft.oninput = controls;
draft.onkeydown = event => {
  if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {event.preventDefault(); form.requestSubmit();}
};
stop.onclick = () => write('stop');
if (/^[0-9a-f]{64}$/.test(key)) refresh();
else get('status').textContent = 'Откройте полную ссылку из rterm';
