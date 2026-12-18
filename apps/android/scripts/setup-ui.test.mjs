import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { JSDOM } from 'jsdom';

const root = new URL('../app/src/main/assets/setup/', import.meta.url);
const html = readFileSync(new URL('index.html', root), 'utf8');
const script = readFileSync(new URL('app.js', root), 'utf8');
const ready = Object.fromEntries(['arm64', 'storage', 'space', 'node', 'nodeVersion', 'npm', 'git', 'agent', 'agentVersion', 'runtime', 'authenticated'].map(key => [key, true]));

function setup(state = {}) {
  const dom = new JSDOM(html, { runScripts: 'outside-only', url: 'https://app.openaide.invalid/index.html' });
  const actions = [];
  dom.window.OpenAIDESetup = { send: message => actions.push(JSON.parse(message)) };
  dom.window.scrollTo = () => {};
  dom.window.eval(script);
  dom.window.receive({ initial: 'welcome', termux: true, permission: true, phoneAvailable: true, checks: ready, ...state });
  return { window: dom.window, document: dom.window.document, actions, close: () => dom.window.close() };
}

test('onboarding offers three understandable choices, not developer controls', () => {
  const view = setup();
  try {
    assert.match(view.document.querySelector('h1').textContent, /Where will youragents work/);
    assert.equal(view.document.querySelectorAll('.choice').length, 3);
    assert.doesNotMatch(view.document.querySelector('main').textContent, /checksum|supervisor|diagnostics/i);
    view.document.querySelector('[data-screen="local"]').click();
    assert.equal(view.actions.at(-1).action, 'check');
    assert.match(view.document.querySelector('h1').textContent, /Your phone is ready/);
  } finally { view.close(); }
});

test('missing tools offer installation without asking users for URLs or hashes', () => {
  const view = setup({ initial: 'local', checks: { ...ready, runtime: false } });
  try {
    view.document.querySelector('[data-action="install"]').click();
    assert.equal(view.actions.at(-1).action, 'install');
    assert.equal(view.document.querySelectorAll('input').length, 0);
  } finally { view.close(); }
});

test('permission and sign-in are separate guided steps', () => {
  const view = setup({ initial: 'local', permission: false });
  try {
    view.document.querySelector('[data-action="grant"]').click();
    assert.equal(view.actions.at(-1).action, 'grant');
    view.window.receive({ permission: true, termux: true, checks: { ...ready, authenticated: false } });
    view.document.querySelector('[data-action="signin"]').click();
    assert.equal(view.actions.at(-1).action, 'signin');
  } finally { view.close(); }
});

test('the first screen offers to use another computer, which says this phone uses it and where its code is', () => {
  const view = setup();
  try {
    view.document.querySelector('[data-screen="remote"]').click();
    assert.equal(view.document.querySelector('h1').textContent, 'Use another computer');
    assert.equal(view.document.querySelector('.direction').getAttribute('aria-label'), 'This phone uses a computer');
    assert.equal(view.document.querySelector('.path').getAttribute('aria-label'), 'Settings, then Remote, then Give another device access');
    assert.equal(view.document.querySelector('#pair-form button[type="submit"]').textContent, 'Connect');
  } finally { view.close(); }
});

test('using another computer offers SSH on a line of its own, apart from the code buttons', () => {
  const view = setup({ initial: 'remote', sshAvailable: true });
  try {
    const ssh = view.document.querySelector('[data-action="ssh_add"]');
    assert.match(ssh.textContent, /Use a computer over SSH/);
    assert.equal(ssh.closest('.actions'), null);
    ssh.click();
    assert.deepEqual(view.actions.at(-1), { action: 'ssh_add' });
  } finally { view.close(); }
  const without = setup({ initial: 'remote', sshAvailable: false });
  try {
    assert.equal(without.document.querySelector('[data-action="ssh_add"]'), null);
  } finally { without.close(); }
});

test('pairing asks for a code, never an address or password, and keeps a pasted code through progress', () => {
  const view = setup({ initial: 'remote' });
  try {
    assert.equal(view.document.querySelectorAll('input').length, 0);
    view.document.querySelector('[data-action="scan"]').click();
    assert.deepEqual(view.actions.at(-1), { action: 'scan' });
    view.document.getElementById('code').value = 'OAI1 ABCD';
    view.document.getElementById('pair-form').dispatchEvent(new view.window.Event('submit', { cancelable: true }));
    assert.deepEqual(view.actions.at(-1), { action: 'pair', code: 'OAI1 ABCD' });
    view.window.receive({ busy: true, notice: 'Pairing with your computer…' });
    assert.equal(view.document.getElementById('code').value, 'OAI1 ABCD');
    assert.equal(view.document.querySelector('button[type="submit"]').disabled, true);
    view.window.receive({ busy: false, notice: '<img src=x onerror=alert(1)>' });
    assert.equal(view.document.getElementById('code').value, 'OAI1 ABCD');
    assert.equal(view.document.querySelectorAll('img').length, 0);
  } finally { view.close(); }
});

test('a paired computer is named without interpreting its name as HTML', () => {
  const id = 'a'.repeat(64);
  const view = setup({ initial: 'remote', paired: true, remote: false, computers: [{ id, name: '<img src=x onerror=alert(1)>', current: false }] });
  try {
    assert.equal(view.document.querySelectorAll('img').length, 0);
    assert.match(view.document.querySelector('.panel h2').textContent, /<img/);
    view.document.querySelector('[data-action="use_computer"]').click();
    assert.deepEqual(view.actions.at(-1), { action: 'use_computer', id });
  } finally { view.close(); }
});

test('after Forget, Connection offers saved computers and Back returns to the first screen', () => {
  const view = setup({ initial: 'settings', configured: false, termux: false,
    computers: [{ id: 'laptop', name: 'Laptop' }, { id: 'ssh:lab', name: 'Lab', ssh: 'dev@lab' }],
    sshComputers: [{ id: 'lab', name: 'Lab', destination: 'dev@lab' }] });
  try {
    const page = view.document.querySelector('main');
    assert.equal(page.querySelector('h1').textContent, 'Connection');
    assert.doesNotMatch(page.textContent, /In use/);
    assert.equal(page.querySelectorAll('[data-action="use_computer"]').length, 1);
    page.querySelector('[data-action="use_computer"]').click();
    assert.deepEqual(view.actions.pop(), { action: 'use_computer', id: 'laptop' });
    page.querySelector('[data-action="local_screen"]').click();
    assert.deepEqual(view.actions.pop(), { action: 'check' });
    view.window.back();
    assert.equal(page.querySelector('h1').textContent, 'Connection');
    view.window.back();
    assert.match(page.querySelector('h1').textContent, /Where will youragents work/);
    assert.deepEqual(view.actions, []);
  } finally { view.close(); }
});

test('settings list every place, mark the one in use and switch to the one tapped', () => {
  const computers = [{ id: 'a'.repeat(64), name: 'Studio', current: true }, { id: 'b'.repeat(64), name: 'Laptop', current: false }];
  const view = setup({ initial: 'settings', remote: true, paired: true, computer: 'Studio', computers, connected: true });
  try {
    assert.equal(view.document.querySelector('.row.current strong').textContent, 'Studio');
    assert.equal(view.document.querySelectorAll('.row.current').length, 1);
    view.document.querySelector('[data-action="use_computer"]').click();
    assert.deepEqual(view.actions.at(-1), { action: 'use_computer', id: 'b'.repeat(64) });
    assert.match(view.document.querySelector('[data-action="remote_screen"]').textContent, /Use another computer/);
  } finally { view.close(); }
});

test('SSH computers are offered by every build, and switch like the others', () => {
  const welcome = setup({ sshAvailable: true });
  try {
    assert.match(welcome.document.querySelector('[data-action="ssh_add"]').textContent, /A Linux computer you sign in to/);
    welcome.document.querySelector('[data-action="ssh_add"]').click();
    assert.deepEqual(welcome.actions.at(-1), { action: 'ssh_add' });
  } finally { welcome.close(); }
  const sshComputers = [
    { id: 'c'.repeat(32), name: 'Devbox', destination: 'dev@devbox', current: true },
    { id: 'd'.repeat(32), name: '<b>Lab</b>', destination: 'dev@lab:2222', current: false },
  ];
  const view = setup({ initial: 'settings', remote: true, computer: 'Devbox', sshAvailable: true, sshComputers, computers: [] });
  try {
    assert.equal(view.document.querySelector('.row.current strong').textContent, 'Devbox');
    assert.equal(view.document.querySelectorAll('b').length, 0);
    view.document.querySelector('[data-action="use_ssh"]').click();
    assert.deepEqual(view.actions.at(-1), { action: 'use_ssh', id: 'd'.repeat(32) });
    // Its work is watched from this phone, so background work stays a setting here.
    assert.ok(view.document.querySelector('[data-action="background_screen"]'));
  } finally { view.close(); }
});

test('a build without an App Server says so where it would be needed, not after a failed install', () => {
  // The native side answers ssh_add with the reason; the page only marks the option.
  const welcome = setup({ sshAvailable: false });
  try {
    const option = welcome.document.querySelector('[data-action="ssh_add"]');
    assert.match(option.textContent, /Not included in this build/);
    option.click();
    assert.deepEqual(welcome.actions.at(-1), { action: 'ssh_add' });
  } finally { welcome.close(); }
  const local = setup({ initial: 'local', phoneAvailable: false, checks: { ...ready, runtime: false } });
  try {
    assert.match(local.document.querySelector('h1').textContent, /This build can’t set up this phone/);
    assert.equal(local.document.querySelectorAll('[data-action="install"]').length, 0);
    local.document.querySelector('[data-action="remote_screen"]').click();
    assert.equal(local.document.querySelector('h1').textContent, 'Use another computer');
  } finally { local.close(); }
  // A runtime already in Termux keeps working: only a missing one needs this build's copy.
  const installed = setup({ initial: 'local', phoneAvailable: false });
  try { assert.match(installed.document.querySelector('h1').textContent, /Your phone is ready/); } finally { installed.close(); }
});

test('unsupported phones offer a remote workspace instead of repeated installation', () => {
  const view = setup({ initial: 'local', checks: { ...ready, arm64: false } });
  try {
    view.document.querySelector('[data-action="remote_screen"]').click();
    assert.equal(view.document.querySelector('h1').textContent, 'Use another computer');
    assert.equal(view.document.querySelectorAll('[data-action="install"]').length, 0);
  } finally { view.close(); }
});

test('an incompatible existing agent gets an explicit recovery, not an install loop', () => {
  const view = setup({ initial: 'local', checks: { ...ready, agentVersion: false } });
  try {
    assert.match(view.document.querySelector('h1').textContent, /agent needs an update/);
    assert.equal(view.document.querySelectorAll('[data-action="install"]').length, 0);
    view.document.querySelector('[data-action="termux"]').click();
    assert.equal(view.actions.at(-1).action, 'termux');
  } finally { view.close(); }
});

test('settings report the connection as it is on the row in use, under a title for the whole page', () => {
  const computers = [{ id: 'a'.repeat(64), name: 'Studio', current: true }];
  for (const [connected, detail] of [[true, 'Remote computer'], [false, 'Remote computer · Not connected']]) {
    const view = setup({ initial: 'settings', remote: true, paired: true, computer: 'Studio', computers, connected });
    try {
      assert.equal(view.document.querySelector('h1').textContent, 'Connection');
      assert.equal(view.document.querySelector('.row.current small').textContent, detail);
    } finally { view.close(); }
  }
});

test('a switch that is connecting can be cancelled while every other control waits', () => {
  const computers = [{ id: 'a'.repeat(64), name: 'Studio', current: true }, { id: 'b'.repeat(64), name: 'Laptop', current: false }];
  const view = setup({ initial: 'settings', remote: true, paired: true, computers, busy: true, switching: true, notice: 'Connecting to Laptop…' });
  try {
    assert.match(view.document.getElementById('notice').textContent, /Connecting to Laptop…/);
    assert.equal(view.document.querySelector('[data-action="use_computer"]').disabled, true);
    const cancel = [...view.document.querySelectorAll('#notice button')].find(button => button.textContent === 'Cancel');
    assert.equal(cancel.disabled, false);
    cancel.click();
    assert.deepEqual(view.actions.at(-1), { action: 'cancel_switch' });
  } finally { view.close(); }
});

test('remote screens say what the connection uses, and the local one does not', () => {
  for (const state of [{ initial: 'remote' }, { initial: 'settings', remote: true, computer: 'Desk', computers: [{ id: 'a'.repeat(64), name: 'Desk', current: true }] }]) {
    const view = setup(state);
    try {
      view.document.getElementById('about').click();
      assert.match(view.document.querySelector('.sheet-body').textContent, /end to end/);
      assert.match(view.document.querySelector('.sheet-body').textContent, /public relays run by the iroh project/);
    } finally { view.close(); }
  }
  const local = setup({ initial: 'settings' });
  try { assert.equal(local.document.getElementById('about'), null); } finally { local.close(); }
});

test('a paired computer offers Task notifications where this phone offers background work', () => {
  const computers = [{ id: 'a'.repeat(64), name: 'Desk', current: true }];
  const view = setup({ initial: 'settings', remote: true, paired: true, computer: 'Desk', computers, background: false, appBattery: true, termuxBattery: false });
  try {
    const row = view.document.querySelector('[data-action="background_screen"]');
    assert.match(row.textContent, /Task notifications/);
    row.click();
    assert.equal(view.document.querySelector('h1').textContent, 'Stay notified');
    // Termux has no part in a paired computer's notifications.
    assert.match(view.document.querySelector('[data-action="battery"]').textContent, /Allowed/);
    view.document.getElementById('background').click();
    assert.deepEqual(view.actions.at(-1), { action: 'background', enabled: true });
    view.document.getElementById('about').click();
    assert.match(view.document.querySelector('.sheet-body').textContent, /not kept awake/);
  } finally { view.close(); }
  const local = setup({ initial: 'settings', background: true });
  try {
    local.document.querySelector('[data-action="background_screen"]').click();
    assert.equal(local.document.querySelector('h1').textContent, 'Keep work going');
  } finally { local.close(); }
});

test('a paired phone can check its connection step by step from Advanced', () => {
  const computers = [{ id: 'a'.repeat(64), name: 'Desk', current: true }];
  const view = setup({ initial: 'settings', remote: true, paired: true, computers });
  try {
    view.document.querySelector('[data-action="advanced_screen"]').click();
    view.document.querySelector('[data-action="remote_check"]').click();
    assert.deepEqual(view.actions.at(-1), { action: 'remote_check' });
  } finally { view.close(); }
  const local = setup({ initial: 'settings' });
  try {
    local.document.querySelector('[data-action="advanced_screen"]').click();
    assert.equal(local.document.querySelector('[data-action="remote_check"]'), null);
  } finally { local.close(); }
});

test('Back during a step in progress says why it stays, and the line goes when the step ends', () => {
  const base = { initial: 'local', termux: true, permission: true, phoneAvailable: true, checks: { ...ready, runtime: false } };
  const view = setup(base);
  try {
    view.document.querySelector('[data-action="install"]').click();
    view.window.receive({ ...base, busy: true, notice: 'Installing' });
    const title = view.document.querySelector('h1').textContent;
    view.window.back();
    view.window.back();
    assert.equal(view.document.querySelector('h1').textContent, title);
    assert.equal(view.document.querySelectorAll('#blocked-back').length, 1);
    assert.equal(view.document.getElementById('blocked-back').textContent, 'Back works again when this finishes.');
    assert.equal(view.document.getElementById('blocked-back').getAttribute('role'), 'status');
    view.window.receive({ ...base, checks: ready });
    assert.equal(view.document.getElementById('blocked-back'), null);
  } finally { view.close(); }
});
