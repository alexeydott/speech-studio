import './check-tools-guide-locales.mjs';
import assert from 'node:assert/strict';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { ORDER, STRINGS } from '../docs/site/strings.mjs';

const root = new URL('../', import.meta.url);
const read = (path) => readFileSync(new URL(path, root), 'utf8');
const json = (path) => JSON.parse(read(path));
const version = json('desktop/src-tauri/tauri.conf.json').version;
const release = 'https://github.com/alexeydott/speech-studio/releases/tag/v' + version;
const [feed] = json('desktop/src-tauri/tauri.windows.conf.json').plugins.updater.endpoints;
const readme = (lang) => lang === 'en' ? 'README.md' : 'README.' + lang + '.md';
const page = (lang) => 'docs/' + (lang === 'en' ? 'index' : lang) + '.html';

assert.deepEqual(
  readdirSync(root).filter((name) => /^README(?:\.[a-z-]+)?\.md$/.test(name)).sort(),
  ORDER.map(readme).sort(),
  'README languages and site languages must agree',
);
const news = json('frontend/src/data/news.json').find((entry) => entry.release === release);
assert.ok(news, 'Add the news entry for ' + release);
assert.ok(read('CHANGELOG.md').includes('## ' + version + ' — '), 'Date the changelog entry');
for (const lang of ORDER) {
  const file = readme(lang);
  const md = read(file);
  const blocks = [...md.matchAll(/<!-- fork-release:start -->([\s\S]*?)<!-- fork-release:end -->/g)];
  assert.equal(blocks.length, 1, file + ': expected one release section');
  assert.ok(blocks[0][1].includes('[v' + version + '](' + release + ')'), file + ': wrong release');
  assert.ok(blocks[0][1].includes(feed), file + ': missing or wrong update feed');
  for (const other of ORDER.filter((item) => item !== lang)) {
    assert.ok(md.includes('](' + readme(other) + ')'), file + ': missing language link ' + other);
  }
  const html = read(page(lang));
  assert.ok(html.includes('<html lang="' + lang + '">'), page(lang) + ': wrong HTML language');
  assert.ok(html.includes('data-fork-preview><a href="' + release + '">'), page(lang) + ': regenerate the site');
  assert.ok(html.includes('v' + version + '</a>'), page(lang) + ': stale displayed version');
  assert.ok(STRINGS[lang].forkPreviewTitle && STRINGS[lang].forkPreviewNote, page(lang) + ': missing translation');
  assert.ok(STRINGS[lang].forkPreviewNote.includes('speech-studio.exe') && html.includes('speech-studio.exe'), page(lang) + ': mention the standalone download');
  assert.ok(news.title[lang]?.trim() && news.body[lang]?.trim(), 'Missing news translation: ' + lang);

  // The fork's voice-transfer workflow is a shipped tool, not a link to English-only examples.
  const transferPath = 'docs/VOICE-TRANSFER' + (lang === 'en' ? '' : '-' + lang.toUpperCase()) + '.md';
  const transferText = read(transferPath);
  assert.ok(md.includes('](' + transferPath + ')'), file + ': link the local-language voice guide');
  assert.ok(html.includes('data-transfer-guide href="https://github.com/alexeydott/speech-studio/blob/main/' + transferPath + '"'), page(lang) + ': link the local-language voice guide');
  const labels = json('frontend/src/locales/' + lang + '.json').voices;
  for (const key of ['transfer', 'transferOpenGuide', 'transferLanguage', 'transferText', 'transferWithText', 'transferAudioOnly', 'transferFresh', 'transferBlind', 'transferBlindChoose', 'transferBlindShow', 'designKeep']) {
    assert.ok(labels[key]?.trim() && transferText.toLowerCase().includes(labels[key].toLowerCase()), transferPath + ': explain the current button or field: ' + key);
  }
  for (const tool of ['voice_transfer_reference', 'voice_transfer_suggest', 'voice_transfer', 'voice_transfer_sample', 'voice_transfer_keep', 'studio_wait']) {
    assert.ok(transferText.includes('`' + tool + '`'), transferPath + ': missing MCP tool ' + tool);
  }
}
for (const path of ['docs/USER-GUIDE.md', 'llms.txt']) {
  assert.ok(existsSync(new URL(path, root)) && read(path).includes(release), path + ': update the Windows fork download');
}
console.log('Release documentation verified for v' + version + ': ' + ORDER.join(', '));
