// What goes back to the model (src/history.ts).
//
//   npm test
// SPDX-License-Identifier: GPL-2.0-only
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { forModel, withoutThinking } from '../src/history.ts';

const u = (content) => ({ role: 'user', content });
const a = (content) => ({ role: 'assistant', content });

test('an answer goes back without its thinking', () => {
  assert.equal(withoutThinking('<think>\nRed, blue?\n</think>\n\nRed and blue.'), 'Red and blue.');
  assert.equal(withoutThinking('Red and blue.'), 'Red and blue.');
  assert.deepEqual(forModel([u('Colors?'), a('<think>\nhm\n</think>\n\nRed.'), u('7 x 8?')]), [u('Colors?'), a('Red.'), u('7 x 8?')]);
});
test('only the thinking at the start: an answer may write about the tag', () => {
  assert.equal(withoutThinking('Use <think> and </think> as tags.'), 'Use <think> and </think> as tags.');
});
test('an answer that was cut off while thinking goes, and its question', () => {
  assert.deepEqual(forModel([u('Colors?'), a('<think>\nRed, bl'), u('7 x 8?')]), [u('7 x 8?')]);
});
test('the question being asked stays, and what the user wrote is not touched', () => {
  assert.deepEqual(forModel([u('What does <think>x</think> mean?')]), [u('What does <think>x</think> mean?')]);
});
