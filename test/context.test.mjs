// What of a conversation is sent when the model's context is small.
// SPDX-License-Identifier: GPL-2.0-only
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { fitContext, requestMessages, tokensOf } from '../src/context.ts';

const turn = (i, size) => [
  { role: 'user', content: `q${i} ${'word '.repeat(size)}` },
  { role: 'assistant', content: `a${i} ${'word '.repeat(size)}` },
];
const long = (n, size = 40) => [...Array.from({ length: n }, (_x, i) => turn(i, size)).flat(), { role: 'user', content: 'last' }];
const total = (ms) => ms.reduce((s, m) => s + tokensOf(m.content) + 8, 0);

test('a conversation that fits is sent whole', () => {
  const ms = long(2);
  assert.deepEqual(fitContext(ms, 2048, 512), { messages: ms, dropped: 0 });
  assert.deepEqual(fitContext(long(50), null, 512).dropped, 0, 'no context known');
});

test('at 1024 tokens the oldest go, and there is room for the reply', () => {
  const ms = long(30);
  const r = fitContext(ms, 1024, 512);
  assert.ok(r.dropped > 0);
  assert.equal(r.messages.length + r.dropped, ms.length);
  assert.ok(total(r.messages) <= 1024 - 512, `${total(r.messages)} tokens`);
  assert.equal(r.messages[0].role, 'user', 'begins with a question');
  assert.equal(r.messages.at(-1).content, 'last');
  assert.ok(fitContext(ms, 2048, 512).dropped < r.dropped, 'more room, more messages');
});

test('the system prompt stays, and the last message whatever its size', () => {
  const system = { role: 'system', content: 'be brief' };
  const r = fitContext([system, ...long(30)], 1024, 512);
  assert.deepEqual(r.messages[0], system);
  const huge = [...long(3).slice(0, -1), { role: 'user', content: 'x'.repeat(20000) }];
  assert.deepEqual(fitContext(huge, 1024, 512).messages, [huge.at(-1)]);
});

test('a long reply limit leaves half of the context for the conversation', () => {
  assert.ok(fitContext(long(30), 1024, 4096).messages.length > 1);
});

test('Chinese counts a token a character, failed replies are not sent', () => {
  assert.equal(tokensOf('你好世界'), 4);
  assert.ok(tokensOf('The quick brown fox jumps over the lazy dog') >= 10);
  const sent = requestMessages(' ', [{ role: 'user', content: 'a' }, { role: 'assistant', content: 'b', error: 'x' }]);
  assert.deepEqual(sent, [{ role: 'user', content: 'a' }]);
});
