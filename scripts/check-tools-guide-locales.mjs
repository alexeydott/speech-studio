// The short, task-oriented guides cover the same MCP topics and operations in every
// UI language. Detailed English/Russian originals stay single-source. The separate
// Quick Transfer guides are checked by their own tests.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { ORDER } from '../docs/site/strings.mjs';

const root = new URL('../', import.meta.url);
const read = (url) => readFileSync(url, 'utf8');
const rustDir = new URL('crates/speech-server/src/app/tools/', root);
const guides = read(new URL('guides.rs', rustDir));
const topicList = guides.match(/const TOPICS\b[^=]*=\s*&\[([\s\S]*?)\n\];/)?.[1];
assert.ok(topicList, 'Cannot find the built-in guide topic catalogue');
const topics = [...topicList.matchAll(/\(\s*"([^"]+)"/g)].map((m) => m[1])
  .filter((t) => !t.includes('/') && t !== 'voice-transfer' && t !== 'tools-index');
assert.ok(topics.length > 0);

// Check identifiers against registered names, not just against another translation.
const source = readdirSync(rustDir).filter((name) => name.endsWith('.rs'))
  .map((name) => read(new URL(name, rustDir))).join('\n');
const tools = new Set([...source.matchAll(/\bname:\s*"([a-z0-9_]+)"/g)].map((m) => m[1]));
const prompt = 'select_cloned_take_with_jev';
assert.ok(guides.includes('"name": "' + prompt + '"'), prompt + ': not a registered prompt');
const languageNames = {
  en: ['English', 'Russian'], ru: ['английский', 'русский'],
  es: ['inglés', 'ruso'], fr: ['anglais', 'russe'],
  pt: ['inglês', 'russo'], zh: ['英语', '俄语'],
};
const sorted = (s) => [...s].sort();
const inlineIds = (s) => sorted(new Set(
  [...s.matchAll(/`([a-z][a-z0-9_]*_[a-z0-9_]+)`/g)].map((m) => m[1]),
));
const githubSlug = (s) => s.toLowerCase()
  .replace(/[^\p{L}\p{N}\s_-]/gu, '').replaceAll(' ', '-');
const canonical = new Map();

for (const lang of ['en', ...ORDER.filter((l) => l !== 'en')]) {
  const url = new URL('docs/tools/INDEX-' + lang + '.md', root);
  const md = read(url);
  assert.ok(md.includes('`tools/list`') && md.includes('`studio_guide`'), lang + ': missing discovery');
  const sections = md.split(/^## /m).slice(1);
  const covered = new Set();
  for (const section of sections) {
    const topic = section.match(/^.*· `([^\n`]+)`\r?\n/)?.[1];
    assert.ok(topic && !covered.has(topic), lang + ': missing or duplicate topic: ' + topic);
    covered.add(topic);
    assert.ok(section.includes('**MCP:**'), lang + '/' + topic + ': missing agent instructions');
    const ids = inlineIds(section);
    assert.ok(ids.length > 0, lang + '/' + topic + ': no tool or prompt');
    for (const id of ids) assert.ok(tools.has(id) || id === prompt, lang + ': unregistered identifier ' + id);
    const fallback = /\[([^\]\n]+)\]\((\.\.\/[^)\s]+)\)/.exec(section);
    assert.ok(fallback, lang + '/' + topic + ': no detailed guide');
    const sourceLanguage = languageNames[lang][Number(topic === 'russian-voiceover')];
    assert.ok(fallback[1].includes(sourceLanguage), lang + '/' + topic + ': missing source language');
    const detail = { ids, link: fallback[2] };
    if (lang === 'en') canonical.set(topic, detail);
    else assert.deepEqual(detail, canonical.get(topic), lang + '/' + topic + ': workflow drift');
  }
  assert.deepEqual(sorted(covered), sorted(topics), lang + ': does not cover current MCP guide topics');
  for (const other of ORDER.filter((l) => l !== lang)) {
    assert.ok(md.includes('](INDEX-' + other + '.md)'), lang + ': missing language ' + other);
  }
  for (const m of md.matchAll(/\[[^\]\n]+\]\(([^)\s]+)\)/g)) {
    const target = new URL(m[1], url);
    assert.ok(target.href.startsWith(root.href), lang + ': reference outside repo: ' + m[1]);
    const id = target.hash.slice(1);
    target.hash = '';
    const dest = read(target);
    if (id) {
      const slugs = [...dest.matchAll(/^#{1,6}\s+(.*)$/gm)].map((h) => githubSlug(h[1].trim()));
      assert.ok(slugs.includes(id), lang + ': unknown heading in ' + m[1]);
    }
  }
}
console.log('Localized tool guides: ' + topics.length + ' workflows × ' + ORDER.length + ' languages, tool IDs and documentation links verified.');
