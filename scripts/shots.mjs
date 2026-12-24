// Screenshots of the built page (dist/) with scripts/mock-tauri.js standing
// in for the app, the way Maskrom Studio's scripts/shots.mjs takes its own:
// a local server, a real Chrome through playwright-core, light and dark.
//
//   node scripts/shots.mjs OUT_DIR        (CHROME=/path/to/chrome to choose one)
//   node scripts/shots.mjs --readme       the README's pictures, as WebP, into docs/imgs
// SPDX-License-Identifier: GPL-2.0-only
import { createServer } from 'node:http';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { extname, join, normalize } from 'node:path';
import { chromium } from 'playwright-core';

const readme = process.argv[2] === '--readme';
const out = readme ? 'docs/imgs' : process.argv[2] || 'shots';
mkdirSync(out, { recursive: true });
const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png', '.woff2': 'font/woff2', '.woff': 'font/woff', '.ttf': 'font/ttf' };
const mock = readFileSync('scripts/mock-tauri.js', 'utf8');

const server = createServer((req, res) => {
  const path = normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname)).replace(/^(\.\.[/\\])+/, '');
  const file = join('dist', path === '/' ? 'index.html' : path);
  if (!existsSync(file)) { res.writeHead(404); res.end(); return; }
  res.writeHead(200, { 'content-type': types[extname(file)] || 'application/octet-stream' });
  res.end(readFileSync(file));
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}/`;

const chrome = process.env.CHROME || ['/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser'].find((p) => existsSync(p));
const browser = await chromium.launch({ executablePath: chrome, args: ['--font-render-hinting=none'] });
const errors = [];

async function shot(name, { scene = 'chat', lang = 'en', pull = '', dark = false, size = [1280, 800], then } = {}) {
  const ctx = await browser.newContext({ viewport: { width: size[0], height: size[1] }, deviceScaleFactor: 1, colorScheme: dark ? 'dark' : 'light', locale: lang });
  await ctx.addInitScript(mock);
  const page = await ctx.newPage();
  page.on('pageerror', (e) => errors.push(`${name}: ${e.message}`));
  page.on('console', (m) => { if (m.type() === 'error') errors.push(`${name}: console: ${m.text()}`); });
  await page.goto(`${base}?scene=${scene}&lang=${lang}&pull=${pull}`);
  await page.waitForSelector('.pf-chatbot', { timeout: 15000 });
  await page.waitForTimeout(800);
  if (then) await then(page);
  if (readme) {
    // WebP from Chrome's own encoder, so the README's pictures stay small
    // without another tool.
    const png = (await page.screenshot()).toString('base64');
    const blank = await ctx.newPage();
    const url = await blank.evaluate(async (b64) => {
      const img = new Image();
      img.src = `data:image/png;base64,${b64}`;
      await img.decode();
      const c = document.createElement('canvas');
      c.width = img.width;
      c.height = img.height;
      c.getContext('2d').drawImage(img, 0, 0);
      return c.toDataURL('image/webp', 0.85);
    }, png);
    const buf = Buffer.from(url.slice(url.indexOf(',') + 1), 'base64');
    writeFileSync(join(out, `${name}.webp`), buf);
    console.log(`${name}.webp ${Math.round(buf.length / 1024)} KiB`);
  } else {
    await page.screenshot({ path: join(out, `${name}.png`) });
    console.log(`${name}.png`);
  }
  await ctx.close();
}

const history = async (p) => { await p.click('.pf-chatbot__canvas-history-toggle'); await p.waitForTimeout(700); };
const settings = async (p) => { await p.locator('.pf-chatbot__canvas-docked-nav .pf-v6-c-nav__list').last().locator('button').click(); await p.waitForTimeout(700); };
const status = async (p) => { await p.click('.pf-chatbot__footnote button'); await p.waitForTimeout(700); };
const models = async (p) => { await settings(p); await p.click('#models'); await p.waitForTimeout(900); };
const download = async (p) => { await models(p); await p.locator('.models-action button').first().click(); await p.waitForTimeout(900); };
const addModel = async (p) => { await models(p); await p.click('#model-add'); await p.waitForTimeout(900); };
const wide = [2560, 1440];

if (readme) {
  await shot('welcome-zh', { scene: 'welcome', lang: 'zh-CN' });
  await shot('chat-en', {});
  await shot('history-zh', { lang: 'zh-CN', then: history });
  await shot('dark-zh', { lang: 'zh-CN', dark: true });
} else {
await shot('chat-light-zh', { lang: 'zh-CN' });
await shot('chat-dark-zh', { lang: 'zh-CN', dark: true });
await shot('chat-light-en');
await shot('welcome-light-zh', { scene: 'welcome', lang: 'zh-CN' });
await shot('welcome-dark-en', { scene: 'welcome', dark: true });
await shot('history-light-zh', { lang: 'zh-CN', then: history });
await shot('history-dark-en', { dark: true, then: history });
await shot('settings-light-zh', { lang: 'zh-CN', then: settings });
await shot('settings-dark-en', { dark: true, then: settings });
await shot('status-light-zh', { lang: 'zh-CN', then: status });
await shot('models-dark-en', { dark: true, then: models });
await shot('models-no-source-light-zh', { lang: 'zh-CN', pull: 'no_source', then: download });
await shot('models-no-source-light-en', { pull: 'no_source', then: download });
await shot('models-modelscope-light-zh', { lang: 'zh-CN', pull: 'modelscope', then: download });
await shot('models-added-light-en', { then: addModel });
await shot('loading-light-en', { scene: 'loading' });
await shot('calibrating-light-zh', { scene: 'calibrating', lang: 'zh-CN' });
await shot('calibrating-light-en', { scene: 'calibrating' });
await shot('memory-light-zh', { scene: 'memory', lang: 'zh-CN' });
await shot('better-model-light-zh', { scene: 'poor', lang: 'zh-CN' });
await shot('no-table-cpu-light-zh', { scene: 'cpu', lang: 'zh-CN' });
await shot('failed-light-zh', { scene: 'failed', lang: 'zh-CN' });
await shot('chat-light-zh-2560', { lang: 'zh-CN', size: wide });
await shot('history-dark-en-2560', { dark: true, size: wide, then: history });
}

if (!readme) {
// Two questions in a row must both be answered: after the first reply Send
// stays available, even when a staging heartbeat arrives after "ready"
// (Charsiu Desktop 0.1.0 on the board kept Send disabled after one reply).
{
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  await ctx.addInitScript(mock);
  const page = await ctx.newPage();
  page.on('pageerror', (e) => errors.push(`two-prompts: ${e.message}`));
  await page.goto(`${base}?scene=welcome&lang=en&fast=1`);
  const box = page.locator('textarea');
  for (const [i, q] of ['First question', 'Second question'].entries()) {
    await box.waitFor();
    await page.waitForFunction(() => !document.querySelector('textarea')?.disabled);
    await box.fill(q);
    await box.press('Enter');
    await page.waitForFunction((n) => document.querySelectorAll('.msg-stats').length >= n, i + 1, { timeout: 20000 })
      .catch(() => errors.push(`two-prompts: reply ${i + 1} never finished`));
  }
  const replies = await page.locator('.msg-stats').count();
  if (replies !== 2) errors.push(`two-prompts: ${replies} answered replies, expected 2`);
  await page.screenshot({ path: join(out, 'two-prompts-light-en.png') });
  console.log(`two-prompts-light-en.png (${replies} replies)`);
  await ctx.close();
}

// Export as Markdown: the rail's button for the open conversation, and the
// history menu's item for any other. What reaches the save dialog is the
// Markdown itself; mock-tauri.js keeps it in window.__exports.
{
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  await ctx.addInitScript(mock);
  const page = await ctx.newPage();
  page.on('pageerror', (e) => errors.push(`export: ${e.message}`));
  await page.goto(`${base}?scene=welcome&lang=en`);
  await page.waitForSelector('.pf-chatbot');
  if (await page.getAttribute('.pf-chatbot__canvas-docked-nav button[aria-label="Export conversation"]', 'aria-disabled') !== 'true') {
    errors.push('export: the rail offers Export with no conversation');
  }
  await page.goto(`${base}?scene=chat&lang=en`);
  await page.waitForSelector('.msg-stats');
  await page.click('.pf-chatbot__canvas-docked-nav button[aria-label="Export conversation"]');
  await page.waitForSelector('.pf-v6-c-alert-group .pf-m-success', { timeout: 5000 })
    .catch(() => errors.push('export: no success alert'));
  const [sent] = await page.evaluate(() => window.__exports || []);
  if (!sent) errors.push('export: export_markdown was not called');
  else {
    if (sent.name !== 'What is an NPU.md') errors.push(`export: offered the name ${sent.name}`);
    for (const want of ['# What is an NPU\n\n', '\n\n**You:**\n\nWhat is an NPU?', '\n\n**Assistant:**\n\nAn NPU', '```python\ndef reverse(s: str) -> str:\n    return s[::-1]\n']) {
      if (!sent.text.includes(want)) errors.push(`export: the Markdown lacks ${JSON.stringify(want)}`);
    }
  }
  await page.screenshot({ path: join(out, 'export-light-en.png') });
  // the history menu: the open one can be exported, an empty one cannot
  await history(page);
  const menuOf = async (title) => {
    await page.click(`[aria-label="Actions for ${title}"]`);
    return page.getByRole('menuitem', { name: 'Export as Markdown' });
  };
  const empty = await menuOf('Translate a paragraph');
  if (!(await empty.isDisabled())) {
    errors.push('export: an empty conversation offers Export');
  }
  await page.keyboard.press('Escape');
  await (await menuOf('What is an NPU')).click();
  await page.waitForFunction(() => (window.__exports || []).length === 2, null, { timeout: 5000 })
    .catch(() => errors.push('export: the history menu did not export'));
  await page.screenshot({ path: join(out, 'export-history-light-en.png') });
  console.log('export-light-en.png, export-history-light-en.png');
  await ctx.close();
}

}

await browser.close();
server.close();
if (errors.length) {
  console.error(errors.join('\n'));
  process.exitCode = 1;
}
