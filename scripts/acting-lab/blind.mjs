import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { corpora, byId } from './fixtures.mjs'

const choices = ['left', 'right', 'tie', 'both_bad', 'skip']
const instruments = {
  identity: 'independent',
  manner: 'demo',
  naturalness: null,
  context: 'neighbor',
  words: null,
  focus: null,
  language: null,
  accent: null,
  stress: null,
  lexical_tone: null,
  mandarin_pronunciation: null,
}

// Accept canonical PCM16 only. Never include a filename, tags or a private receipt in a listener packet.
function pcm(bytes) {
  assert.ok(Buffer.isBuffer(bytes) && bytes.length > 44 && bytes.length % 2 === 0)
  assert.equal(bytes.toString('ascii', 0, 4), 'RIFF')
  assert.equal(bytes.readUInt32LE(4), bytes.length - 8)
  assert.equal(bytes.toString('ascii', 8, 16), 'WAVEfmt ')
  assert.equal(bytes.readUInt32LE(16), 16)
  assert.equal(bytes.readUInt16LE(20), 1)
  assert.equal(bytes.readUInt16LE(22), 1)
  assert.equal(bytes.readUInt16LE(32), 2)
  assert.equal(bytes.readUInt16LE(34), 16)
  assert.equal(bytes.toString('ascii', 36, 40), 'data')
  assert.equal(bytes.readUInt32LE(40), bytes.length - 44)
  return bytes.toString('base64')
}

export function packet(input, load) {
  const { seed, lang, fluent, question, pairs, stage = 'practice', frozenSettings } = input
  assert.ok(stage === 'practice' || (stage === 'holdout' && lang === 'zh' &&
    typeof frozenSettings === 'string' && frozenSettings.trim()), 'holdout requires a frozen settings receipt')
  const { entry, c } = corpora.find(item => item.c.lang === lang)
  assert.equal(fluent, entry.variant)
  assert.ok(Object.hasOwn(instruments, question))
  assert.ok(question !== 'stress' || lang === 'ru')
  assert.ok(!['lexical_tone', 'mandarin_pronunciation'].includes(question) || lang === 'zh')
  assert.ok(Number.isSafeInteger(seed) && pairs.length)
  let counter = 0
  const random = () => createHash('sha256').update(JSON.stringify([seed, question, counter++])).digest('hex')
  const key = { seed, question, profile: entry.profile, pairs: [], ...(stage === 'holdout' ? {stage, frozenSettings} : {}) }
  const tasks = []
  for (const row of pairs) {
    assert.equal(row.consent, true)
    assert.ok(c.cases.some(x => x.id === row.id && (x.holdout === true) === (stage === 'holdout')), 'case outside requested split')
    if (question === 'focus') assert.ok(byId.get(row.id).focus)
    const clips = [pcm(load(row.a)), pcm(load(row.b))]
    const ref = instruments[question]
    const sample = ref && pcm(load(row[ref]))
    if (ref === 'independent') assert.ok(!clips.includes(sample))
    for (let repeat = 0; repeat <= (row.repeat ? 1 : 0); repeat++) {
      const code = random().slice(0, 16)
      const left = parseInt(random()[0], 16) % 2
      key.pairs.push({ code, row, repeat, left: left ? 'b' : 'a' })
      const task = { code, left: clips[left], right: clips[1 - left] }
      if (sample) task.context = sample
      tasks.push(task)
    }
  }
  for (let i = tasks.length - 1; i > 0; i--) {
    const j = parseInt(random().slice(0, 8), 16) % (i + 1)
    ;[tasks[i], tasks[j]] = [tasks[j], tasks[i]]
  }
  return { key, listener: { question, tasks } }
}

export function journal(key, answers) {
  const rows = new Map(answers.map(answer => [answer.code, answer]))
  assert.equal(rows.size, answers.length)
  const records = key.pairs.map(({ code, row, repeat, left }) => {
    const answer = rows.get(code) ?? { choice: 'skip', reason: 'missing' }
    rows.delete(code)
    assert.ok(choices.includes(answer.choice))
    const { choice } = answer
    const result = choice === 'left' ? left : choice === 'right' ? (left === 'a' ? 'b' : 'a') : choice
    if (choice !== 'skip' && ['naturalness', 'context'].includes(key.question)) {
      for (const score of [answer.leftScore, answer.rightScore])
        assert.ok(Number.isInteger(score) && score >= 1 && score <= 5)
    }
    if (choice !== 'skip' && ['focus', 'words', 'mandarin_pronunciation'].includes(key.question))
      assert.ok(answer.leftText?.trim() && answer.rightText?.trim())
    return { code, id: row.id, repeat, control: row.natural === true, answer, left, result }
  })
  assert.equal(rows.size, 0, 'unknown answer code')
  const primary = records.filter(r => !r.repeat && !r.control)
  const totals = Object.fromEntries(['a', 'b', 'tie', 'both_bad', 'skip'].map(k =>
    [k, primary.filter(x => x.result === k).length]))
  const n = primary.length - totals.skip
  return { profile: key.profile, question: key.question, ...(key.stage ? {stage: key.stage, frozenSettings: key.frozenSettings} : {}), records, totals, n,
    mannerScore: n && key.question === 'manner' ? (totals.b + totals.tie * 0.5) / n : null }
}
