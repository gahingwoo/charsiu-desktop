// The texts the page asks for are there, and what "Report a problem" puts
// into a public GitHub issue holds nothing private. Plain node:test.
//
//   node --experimental-strip-types --test test/page-texts.test.mjs
// SPDX-License-Identifier: GPL-2.0-only
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { MESSAGES } from '../src/messages.ts';
import { issueUrl, MAX_URL, scrub, scrubbedLog } from '../src/report.ts';

const src = new URL('../src/', import.meta.url);
const files = readdirSync(src).filter((f) => /\.tsx?$/.test(f) && f !== 'messages.ts');
const code = files.map((f) => [f, readFileSync(new URL(f, src), 'utf8')]);

test('every key the page passes to t() is in messages.ts (it would show the bare key)', () => {
  const missing = [];
  let used = 0;
  for (const [f, text] of code) {
    for (const m of text.matchAll(/\bt\(\s*['"]([\w.-]+)['"]/g)) {
      used++;
      if (!MESSAGES[m[1]]) missing.push(`${f}: ${m[1]}`);
    }
  }
  assert.ok(used > 60, `only ${used} calls of t() found: the pattern in this test needs an update`);
  assert.deepEqual(missing, []);
});

test('both languages fill in the same {placeholders}', () => {
  const holes = (s) => [...new Set([...s.matchAll(/\{\w+\}/g)].map((m) => m[0]))].sort().join();
  const differ = Object.entries(MESSAGES).filter(([, v]) => holes(v.en) !== holes(v['zh-CN'])).map(([k]) => k);
  assert.deepEqual(differ, []);
});

const ann = { home: 'C:\\Users\\ann.lee', user: 'ann.lee' };
const facts = {
  version: '0.4.0', commit: 'abc1234', os: 'Windows 11 arm64, version 10.0.22631.2428', backend: 'stopped (spawn)',
  npu: 'on', model: 'C:/Users/ann.lee/models/x.gguf', what: 'mail me at ann@example.com', log: [],
};

test('a report has no home folder, user name, address or token', () => {
  const log = ['open C:\\Users\\ann.lee\\x', 'C:/users/ANN.LEE/y', 'peer 192.168.2.42', `token=abcdef ghp_${'a1'.repeat(15)}`, 'hello ann.lee', 'Serial Number: X123456'];
  const body = decodeURIComponent(issueUrl({ ...facts, log }, ann).replaceAll('+', ' '));
  for (const secret of [/ann/i, /192\.168/, /abcdef/, /ghp_/, /X123456/, /@example/]) assert.doesNotMatch(body, secret);
  assert.match(body, /10\.0\.22631\.2428/, 'a Windows version is not an address');
  assert.doesNotMatch(scrubbedLog(log, ann), /ann|192\.168/i);
});

test('a user name that is an ordinary word stays: "user" and "root" are in every log', () => {
  assert.equal(scrub('user root said', { home: '/root', user: 'root' }), 'user root said');
});

test('a long log still gives a link GitHub takes, with the end of the log', () => {
  const log = Array.from({ length: 500 }, (_x, i) => `line ${i} ${'x'.repeat(200)}`);
  const url = issueUrl({ ...facts, log }, ann);
  assert.ok(url.length <= MAX_URL, `${url.length} characters`);
  assert.match(url, /line\+499/);
  assert.doesNotMatch(url, /line\+1\+/);
});
