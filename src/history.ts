// The conversation as it goes back to the model.
//
// What a model thought (<think>...</think>) is not part of it: Qwen3 is
// trained on conversations without earlier thinking, and with it a small
// model went on with "Human: ... Computer: ..." instead of answering
// (Qwen3-0.6B, 4-bit and 8-bit weights, 2026-12-30).
//
// SPDX-License-Identifier: GPL-2.0-only

export type Turn = { role: string; content: string };

/** The answer without the thinking. Thinking that was cut off has no end. */
export const withoutThinking = (s: string) => s.replace(/^\s*<think>[\s\S]*?(<\/think>|$)/, '').trim();

/** Turns to send. A question whose answer was only thinking goes with it. */
export function forModel(turns: Turn[]): Turn[] {
  const out: Turn[] = [];
  for (const t of turns) {
    if (t.role !== 'assistant') { out.push({ role: t.role, content: t.content }); continue; }
    const content = withoutThinking(t.content);
    if (content) out.push({ role: t.role, content });
    else if (out.length && out[out.length - 1].role === 'user') out.pop();
  }
  return out;
}
