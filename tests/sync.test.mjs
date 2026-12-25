// The rules for merging Notion's table with the widget's own list, tested
// against the real code in src/index.html with a pretend Notion.
// Run with: npm test
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const page = readFileSync(new URL('../src/index.html', import.meta.url), 'utf8');
const between = (from, to) => {
  const a = page.indexOf(from), b = page.indexOf(to, a);
  assert.ok(a >= 0 && b > a, `src/index.html no longer contains "${from}" … "${to}"`);
  return page.slice(a, b);
};
const startCode = between('  function renderWhenFree()', '  function queuePush()');
const syncCode = between('  const isoOf =', '  // ---- history + export ----');
const normCode = page.match(/^\s*const norm = .*$|^\s*function norm\(.*$/m)[0];

function widget({ tasks = [], rows = [], legacy = [], deletes = [], ready = true, offline = false, setup = null } = {}) {
  const calls = [], events = {}, view = { editing: false, renders: 0 };
  const notion = { rows, calls, fail: offline };
  const invoke = async (command, args) => {
    calls.push(command);
    if (setup) throw setup;
    if (notion.fail) throw new Error('request failed: no connection');
    if (command === 'notion_ensure_schema') return { topics: [] };
    if (command === 'notion_list_tasks') return { tasks: structuredClone(notion.rows), topics: [] };
    if (command === 'notion_archive_task') {
      notion.rows = notion.rows.filter(r => r.notionId !== args.pageId);
      return {};
    }
    const values = { text: args.text, topic: args.topic, done: args.done, completed: args.completed, added: args.added };
    if (command === 'notion_create_task') {
      const row = { notionId: 'new' + notion.rows.length, lastEdited: 'now', ...values };
      notion.rows.push(row);
      return row;
    }
    if (command === 'notion_update_task') {
      return Object.assign(notion.rows.find(r => r.notionId === args.pageId), values);
    }
    throw new Error('unexpected ' + command);
  };
  const build = new Function('invoke', 'tasks', 'pendingDeletes', 'legacyOrphanIds', 'notionReady', 'events', 'view', `
    const inTauri = true, POLL_MS = 1, KEY_BACKFILLED = 'b', KEY_ADDED_SENT = 'a', kept = { b: '1', a: '1' };
    const localStorage = { getItem: k => kept[k], setItem: (k, v) => { kept[k] = v; } };
    const listen = { addEventListener: (name, fn) => { events[name] = fn; } };
    const window = listen, document = { ...listen, hidden: false }, setInterval = fn => { events.poll = fn; };
    let syncing = false, syncQueued = false, pulledOnce = false;
    let notionTopics = [], renderDeferred = false, note = '', ids = 0;
    const newId = () => 'local' + (++ids), addTopic = t => t, save = async () => {}, render = () => { view.renders++; };
    const viewKey = () => JSON.stringify(tasks), listEl = { querySelector: () => view.editing || null };
    const setSyncNote = m => { note = m; }, getInvoke = () => invoke, console = { error() {}, log() {} };
    ${normCode}
    ${startCode}
    ${syncCode}
    return { initNotion, get renderDeferred() { return renderDeferred; }, syncNow, pushNow, get tasks() { return tasks; }, get note() { return note; } };
  `);
  return { notion, events, view, app: build(invoke, tasks, deletes, new Set(legacy), ready, events, view) };
}

const settle = () => new Promise(r => setTimeout(r, 20));
const local = (over) => ({ id: 'a', notionId: 'r1', text: 'water plants', topic: null, done: false,
  completedTs: null, createdTs: 1, dirty: false, syncedEdit: 'now', ...over });
const remote = (over) => ({ notionId: 'r1', text: 'water plants', topic: null, done: false,
  completed: null, added: null, lastEdited: 'now', ...over });

test('a task typed in the widget gets one row, however often it syncs', async () => {
  const { app, notion } = widget({ tasks: [local({ notionId: null, dirty: true })] });
  await app.syncNow(); await app.syncNow();
  assert.equal(notion.rows.length, 1);
  assert.equal(app.tasks.length, 1);
});

test('a row added in Notion appears; a blank one waits for a name', async () => {
  const { app } = widget({ rows: [remote(), remote({ notionId: 'r2', text: ' ' })] });
  await app.syncNow();
  assert.deepEqual(app.tasks.map(t => t.text), ['water plants']);
});

test('an edit in Notion arrives even within the same minute', async () => {
  const { app } = widget({ tasks: [local()], rows: [remote({ text: 'water cactus', topic: 'home' })] });
  await app.syncNow();
  assert.equal(app.tasks[0].text, 'water cactus');
  assert.equal(app.tasks[0].topic, 'home');
});

test('an unsent widget edit beats a change in Notion', async () => {
  const { app, notion } = widget({ tasks: [local({ text: 'mine', dirty: true })], rows: [remote({ text: 'theirs' })] });
  await app.syncNow();
  assert.equal(app.tasks[0].text, 'mine');
  assert.equal(notion.rows[0].text, 'mine');
});

test('un-ticking in Notion reopens the task and clears its date', async () => {
  const { app, notion } = widget({
    tasks: [local({ done: true, completedTs: 1767225600000 })],
    rows: [remote({ done: false, completed: '2026-01-01T00:00:00.000Z' })]
  });
  await app.syncNow();
  assert.equal(app.tasks[0].done, false);
  assert.equal(notion.rows[0].completed, null);
});

test('deletions travel both ways and do not come back', async () => {
  const gone = widget({ tasks: [local()], rows: [] });
  await gone.app.syncNow();
  assert.equal(gone.app.tasks.length, 0);

  const deleted = widget({ rows: [remote()], deletes: ['r1'] });
  await deleted.app.syncNow();
  assert.equal(deleted.app.tasks.length, 0);
  assert.equal(deleted.notion.rows.length, 0);
});

test('old tasks are matched to their row; newly typed twins get their own', async () => {
  const old = widget({ tasks: [local({ notionId: null })], rows: [remote()], legacy: ['a'] });
  await old.app.syncNow();
  assert.equal(old.notion.rows.length, 1);

  const fresh = widget({ tasks: [local({ notionId: null })], rows: [remote()] });
  await fresh.app.syncNow();
  assert.equal(fresh.notion.rows.length, 2);
});

test('nothing is lost offline, and it is sent once Notion is back', async () => {
  const { app, notion } = widget({ tasks: [local({ notionId: null, dirty: true })] });
  notion.fail = true;
  await app.syncNow();
  assert.equal(app.tasks.length, 1);
  assert.match(app.note, /saved locally/);
  notion.fail = false;
  await app.syncNow();
  assert.equal(notion.rows.length, 1);
});

test('an edit made during a sync is sent straight afterwards', async () => {
  const { app, notion } = widget({ tasks: [local()], rows: [remote()] });
  const running = app.syncNow();
  app.tasks[0].text = 'changed'; app.tasks[0].dirty = true;
  app.pushNow();
  await running;
  await new Promise(r => setTimeout(r, 30));
  assert.equal(notion.rows[0].text, 'changed');
});

for (const [what, notionId, rows] of [['update', 'r1', [remote()]], ['first send', null, []]]) {
  test(`an edit made while the task's own ${what} is in flight survives`, async () => {
    const { app, notion } = widget({ tasks: [local({ notionId, text: 'first', dirty: true })], rows });
    const running = app.pushNow();
    while (!notion.calls.some(c => /create|update/.test(c))) await Promise.resolve();
    app.tasks[0].text = 'second'; app.tasks[0].dirty = true;
    await running;
    await app.syncNow();
    assert.equal(app.tasks[0].text, 'second');
    assert.equal(notion.rows[0].text, 'second');
    assert.equal(notion.rows.length, 1);
  });
}

for (const trigger of ['poll', 'focus', 'online', 'visibilitychange']) {
  test(`opened without internet, it connects by itself later (${trigger})`, async () => {
    const { app, notion, events } = widget({
      tasks: [local({ notionId: null, dirty: true })], rows: [remote({ notionId: 'r9', text: 'from notion' })],
      ready: false, offline: true
    });
    await app.initNotion();
    assert.match(app.note, /saved locally/);
    events[trigger](); await settle();
    assert.equal(notion.rows.length, 1, 'still offline');

    notion.fail = false;
    events[trigger](); await settle();
    assert.equal(app.note, 'synced');
    assert.deepEqual(app.tasks.map(t => t.text).sort(), ['from notion', 'water plants']);
    assert.equal(notion.rows.length, 2);

    events[trigger](); await settle();
    assert.equal(notion.calls.filter(c => c === 'notion_ensure_schema').length, 3, 'set up only until it works');
  });
}

test('several wake-ups at once make one connection', async () => {
  const { app, notion, events } = widget({ ready: false, offline: true });
  await app.initNotion();
  notion.fail = false; notion.calls.length = 0;
  events.focus(); events.online(); events.poll();
  await settle();
  assert.equal(notion.calls.filter(c => c === 'notion_ensure_schema').length, 1);
});

test('connecting late does not wipe out a task being edited', async () => {
  const { app, notion, events, view } = widget({ tasks: [local()], rows: [remote()], ready: false, offline: true });
  await app.initNotion();
  notion.fail = false; view.editing = true; view.renders = 0;
  events.online(); await settle();
  assert.equal(app.note, 'synced');
  assert.equal(view.renders, 0);
  assert.equal(app.renderDeferred, true);
});

for (const reason of ['no config', 'disabled', 'token not set']) {
  test(`without Notion set up it stays quiet (${reason})`, async () => {
    const { app, events } = widget({ ready: false, setup: reason });
    await app.initNotion();
    assert.equal(app.note, 'notion off');
    assert.deepEqual(Object.keys(events), []);
  });
}
