// Development fixtures, never loaded into the synthesis engine.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const base = new URL('../../crates/speech-server/data/acting/', import.meta.url)
export function read(file) {
  assert.match(file, /^[a-z0-9-]+\.json$/)
  return JSON.parse(readFileSync(new URL(file, base), 'utf8'))
}

const strings = (...values) => values.forEach(value => assert.ok(typeof value === 'string' && value.trim()))
const segmenter = new Intl.Segmenter(undefined, { granularity: 'grapheme' })
export function slice(text, range) {
  const units = [...text]
  const boundaries = new Set([...segmenter.segment(text)].map(part => part.index))
  boundaries.add(text.length)
  assert.equal(range.length, 2)
  const [start, end] = range
  assert.ok(0 <= start && start < end && end <= units.length)
  for (const index of range) {
    assert.ok(Number.isInteger(index) && boundaries.has(units.slice(0, index).join('').length))
  }
  return units.slice(start, end).join('')
}

function segments(c) {
  let end = 0
  for (const span of c.segments ?? []) {
    assert.ok(span.range[0] >= end)
    assert.equal(slice(c.text, span.range), span.expected)
    end = span.range[1]
  }
}

export function validate(registry, load = read) {
  assert.equal(registry.schema, 1)
  const ids = new Set()
  const cases = new Set()
  return registry.corpora.map(entry => {
    strings(entry.id, entry.lang, entry.variant, entry.profile, entry.unit)
    assert.ok(!ids.has(entry.id) && entry.id !== 'ru_hard')
    ids.add(entry.id)
    const unit = { WER: 'word', CER: 'normalized_scalar', manual: 'listener' }[entry.metric]
    assert.equal(entry.unit, unit)
    if (entry.metric === 'manual') strings(entry.protocol)
    const c = load(entry.file)
    assert.equal(c.schema, registry.schema)
    assert.equal(c.spec_revision, registry.spec_revision)
    assert.equal(c.corpus, entry.id)
    assert.equal(c.profile, entry.profile)
    assert.equal(c.lang, entry.lang)
    strings(c.provenance)
    assert.doesNotMatch(JSON.stringify(c), /\.wav\b|[a-z]:[\\/]|"(?:voice_?id|path|asset_?id|embedding)"\s*:/i)
    assert.ok(c.cases.length)
    for (const row of c.cases) {
      strings(row.id, row.text, row.intent)
      assert.ok(!cases.has(row.id))
      cases.add(row.id)
      if (row.range === null) assert.equal(row.focus, null)
      else assert.equal(slice(row.text, row.range), row.focus, row.id)
      if (row.pause) {
        slice(row.text, [0, row.pause.after])
        assert.ok(Number.isInteger(row.pause.ms) && row.pause.ms > 0)
      }
      segments(row)
    }
    for (const line of c.scene) {
      strings(line.role, line.text, line.state)
      if (line.focus) assert.ok(line.text.includes(line.focus))
    }
    for (const check of c.negative_tests) {
      assert.equal(check.length, 2)
      strings(...check)
    }
    return { entry, c }
  })
}

export const registry = read('speech-studio-acting-corpora.json')
registry.language_checks.forEach(segments)
export const corpora = validate(registry)
export const integration = read(registry.integration)
export const byId = new Map(corpora.flatMap(({ c }) => c.cases.map(row => [row.id, row])))
export const projects = [...registry.corpora.map(({ id }) => [id, 400, 200]),
  ['ru_hard', 200, 200], ['unknown_acting', 400, 400]].map(([corpus, baseline, target]) =>
  ({ method: 'POST', route: '/projects', body: { corpus }, baseline, target }))

export const focuses = { ru: ['RU03', 'RU17', 'RU01'], zh: ['ZH01', 'ZH02', 'ZH03'], contrast: ['RU02'] }
export const scene = [
  ['b1', 'hero', 'shared', 'ru', 'calm', 's1', 'RU03'],
  ['b2', 'other', 'shared', 'ru', 'doubt', 's1', 'Ты так говорил и вчера.'],
  ['b3', 'hero', 'shared', 'ru', 'contained', 's1', 'RU17'],
  ['b4', 'narrator', 'neutral', 'ru', 'neutral', 's1', 'Он отвёл глаза.'],
  ['b5', 'hero', 'shared', 'zh', 'contained', 's1', 'ZH02'],
  ['b6', 'hero', 'shared', 'ru', 'calm', 's2', 'RU01'],
].map(([id, role, castSlot, lang, state, sceneId, source]) =>
  ({ id, role, castSlot, lang, state, sceneId, text: byId.get(source)?.text ?? source,
    focus: byId.get(source)?.focus ?? null, audioParent: null }))

const setups = {
  U01: { scene: scene.slice(0, 2), initialProfile: 'calm@1', edit: 'hero' },
  U02: { cases: ['RU11', 'RU12'], samples: ['noise', 'whisper-proxy'], purpose: 'style' },
  U03: { cases: ['RU06'], omit: 'не', purpose: 'line' },
  U04: { scene, resume: 'b3', edit: 'b2', hide: 'b4' },
  U05: { cases: ['RU18', 'ZH05', 'ZH06'] },
  U06: { cases: ['RU10'], purpose: 'line', routes: ['unavailable', 'approved-handler'] },
  U07: { scene, edit: 'b3', cancelAfter: 'b2' },
  U08: { scene, accept: 'b3', offline: true },
}
export const cards = integration.cases.filter(row => row.id.startsWith('U')).map(row => ({
  ...row, ...setups[row.id], lines: setups[row.id].cases?.map(id => byId.get(id).text),
  checks: ['reopen', 'history', 'listen', 'export'],
}))
export const sameScript = [{ text: 'Je rentrerai demain.', speechLang: 'fr' },
  { text: 'I will return tomorrow.', speechLang: 'en' }]

export function signal(kind, rate = 16000) {
  assert.ok(['noise', 'whisper-proxy'].includes(kind))
  let state = 107
  let previous = 0
  return Float32Array.from({ length: rate }, (_, i) => {
    state = Math.imul(1664525, state) + 1013904223 >>> 0
    const noise = state / 2 ** 31 - 1
    const t = i / rate
    const sample = kind === 'noise' ? noise * 0.45 + Math.sin(2 * Math.PI * 152 * t) * 0.04
      : (noise - previous) * Math.sin(Math.PI * 3 * t) ** 2 * 0.035
    previous = noise
    return sample
  })
}
