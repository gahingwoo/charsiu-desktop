// What of a conversation goes into a request. charsiu refuses one longer than
// its context (it never cuts), and the context can be as small as 1024 tokens
// on a board short of memory, so the oldest messages stay out.
// SPDX-License-Identifier: GPL-2.0-only
import type { Msg } from './api';

export interface Sent { role: string; content: string }

export function requestMessages(system: string, history: Msg[]): Sent[] {
  const msgs: Sent[] = [];
  if (system.trim()) msgs.push({ role: 'system', content: system.trim() });
  for (const m of history) if (!m.error && m.content) msgs.push({ role: m.role, content: m.content });
  return msgs;
}

/**
 * Tokens of a text, estimated high: the app has no tokenizer. Chinese and
 * other wide characters are at most about one token each, English text about
 * one for four characters and code one for three; one for 2.5 leaves room.
 */
export function tokensOf(text: string): number {
  let wide = 0;
  let n = 0;
  for (const c of text) {
    n += 1;
    if ((c.codePointAt(0) ?? 0) >= 0x2e80) wide += 1;
  }
  return Math.ceil(wide + (n - wide) / 2.5);
}

/** The marks of the chat format around one message. */
const PER_MESSAGE = 8;

/**
 * The messages that fit `context` tokens beside a reply: the system prompt,
 * and as many of the newest as there is room for. The last message always
 * stays, and what is left begins with a question. `dropped` counts what is
 * not sent. With no context known, everything goes.
 */
export function fitContext(messages: Sent[], context: number | null | undefined, maxTokens: number): { messages: Sent[]; dropped: number } {
  if (!context) return { messages, dropped: 0 };
  // room for the reply asked for, but never more than half of the context
  const room = context - Math.min(maxTokens, Math.floor(context / 2)) - PER_MESSAGE;
  const system = messages[0]?.role === 'system' ? 1 : 0;
  const cost = (m: Sent) => tokensOf(m.content) + PER_MESSAGE;
  let used = system ? cost(messages[0]) : 0;
  let from = messages.length;
  while (from > system) {
    used += cost(messages[from - 1]);
    if (used > room && from < messages.length) break;
    from -= 1;
  }
  while (from < messages.length - 1 && messages[from].role !== 'user') from += 1;
  return { messages: [...messages.slice(0, system), ...messages.slice(from)], dropped: from - system };
}
