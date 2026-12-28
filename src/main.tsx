// SPDX-License-Identifier: GPL-2.0-only
import '@patternfly/react-core/dist/styles/base.css';
import '@patternfly/patternfly/patternfly-addons.css';
import '@patternfly/chatbot/dist/css/main.css';
import './app.css';
import { useCallback, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { DEFAULTS, invoke, tauri, type Settings } from './api';
import { I18nProvider } from './i18n';
import { applyTheme } from './theme';

// Ctrl+A (Cmd+A) selects the text of the field it is typed in, never the
// whole window (Maskrom Studio's rule).
window.addEventListener('keydown', (e) => {
  if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === 'a') {
    const el = e.target as HTMLElement | null;
    const editable = !!el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName));
    if (!editable) e.preventDefault();
  }
}, true);

async function loadSettings(): Promise<Settings> {
  if (tauri()) {
    try {
      const d = await invoke<{ settings?: Partial<Settings> }>('load_data');
      if (d.settings && typeof d.settings === 'object') return { ...DEFAULTS, ...d.settings };
    } catch (e) { console.error('load_data', e); }
  }
  return { ...DEFAULTS };
}

function Root({ first }: { first: Settings }) {
  const [settings, setState] = useState<Settings>(first);
  const setSettings = useCallback((s: Settings) => {
    setState(s);
    if (tauri()) invoke('save_settings', { value: s }).catch((e) => console.error('save_settings', e));
  }, []);
  return <I18nProvider setting={settings.language}><App settings={settings} setSettings={setSettings} /></I18nProvider>;
}

// index.html shows a start screen in #root; the first render replaces it, so
// nothing is rendered before the settings are here.
loadSettings().then((s) => {
  applyTheme(s.theme);
  createRoot(document.getElementById('root')!).render(<Root first={s} />);
});
