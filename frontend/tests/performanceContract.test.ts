import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import { fromSelection, toSelection } from '../src/lib/performance/ranges'
import type { BlockBinding, Performance } from '../src/lib/performance/types'

function read<T>(path: string): T {
  return JSON.parse(readFileSync(resolve('..', path), 'utf8'))
}

const prefix = 'crates/speech-server/data/acting/speech-studio-'
const example = read<Performance>('contracts/performance-v1/example.json')
const binding: BlockBinding = {
  schema: 1, blockId: 'b17', mode: 'explicit', styleRev: 'contained@3', intensity: 0.65,
  intent: 'сдержать обиду', focus: [{ from: 5, to: 11, expected: 'сказал' }],
  pauses: [{ after: 12, ms: 240 }], sample: { id: 'demo-17', purpose: 'line' }, locks: ['voice', 'words', 'focus'],
}

describe('performance v1 wire contract', () => {
  it('reads the same binding, reference and seed as Rust', () => {
    expect(example.bindings).toEqual([binding])
    const plan = example.plans![0]
    expect(plan.referencePolicy?.effective).toBe('x_vector_only')
    expect(plan.referencePolicy).not.toHaveProperty('transcriptHash')
    expect(plan.snapshot.languagePlan.voiceRefLang?.effective).toBe('zh-Hans')
    expect(plan.snapshot.languagePlan.speechLang.effective).toBe('ru')
    expect(example.takes![0].seed).toBe('18446744073709551615')
    expect(example.styles![0].features.pace.low).toBe(0)
    expect(toSelection(example.samples![0].transcript!.text, binding.focus![0])).toEqual([5, 11])
    expect(JSON.parse(JSON.stringify(example))).toEqual(example)
  })
  for (const lang of ['ru', 'zh']) {
    const corpus = read<{
      cases: { id: string; text: string; focus: string; range: [number, number] }[]
      alignment_checks: { case_id: string; expected: string; atomic_source?: [number, number] }[]
    }>(prefix + lang + '-acting.json')
    for (const check of corpus.alignment_checks) {
      it(check.case_id + ' distinguishes scalar and UTF-16, including CRLF', () => {
        const c = corpus.cases.find(row => row.id === check.case_id)!
        const [from, to] = c.range
        const focus = { from, to, expected: c.focus }
        const selection = toSelection(c.text, focus)
        if (c.id === 'RU19') expect(selection).toEqual([33, 39])
        if (c.id === 'ZH14') expect(selection).toEqual([10, 12])
        expect(fromSelection(c.text, ...selection)).toEqual(focus)
        if (check.atomic_source) {
          const [a, b] = check.atomic_source
          expect(from >= a && to <= b && (from > a || to < b)).toBe(true)
          expect(check.expected).toBe('blocked_422')
        }
      })
    }
  }
  it('rejects split clusters, malformed UTF-16 and stale anchors', () => {
    const checks = read<{ language_checks: { id: string; text: string; invalidRange: [number, number] }[] }>(prefix + 'acting-corpora.json')
    const cluster = checks.language_checks.find(c => c.id === 'cluster')!
    expect(() => fromSelection(cluster.text, ...cluster.invalidRange)).toThrow('ambiguous_range')
    expect(() => fromSelection('📖', 0, 1)).toThrow('ambiguous_range')
    expect(() => fromSelection('a\r\nb', 0, 2)).toThrow('ambiguous_range')
    expect(() => fromSelection('a\ud800', 0, 1)).toThrow('invalid_scalar')
    expect(() => toSelection('aaa', { from: 2, to: 3, expected: 'b' })).toThrow('stale_source')
    expect(() => toSelection('aaa', { from: 2, to: 2, expected: '' })).toThrow('invalid_range')
  })
})

it('shares typed scene transition details while old transition IDs remain independent', () => {
  const scene = example.scenes![0]
  const [detail] = scene.transitionDetails!
  expect(detail).toEqual({
    id: 'change-1', blockId: 'b17', steps: 3, untilBlock: 'b19', action: 'hide', strength: 0.65, addressee: 'b',
  })
  expect(scene.transitions).toEqual([detail.id, 'old-transition'])
  const legacy: typeof scene = { ...scene }
  delete legacy.transitionDetails
  expect(JSON.parse(JSON.stringify(legacy))).not.toHaveProperty('transitionDetails')
  const explicitUnknown: typeof detail = { ...detail, action: 'unknown' }
  expect(JSON.parse(JSON.stringify(explicitUnknown)).action).toBe('unknown')
})

it('reads the M2 line review observation without treating it as permission', () => {
  const receipt = read<import('../src/lib/performance/types').LineReviewReceipt>(
    'contracts/performance-v1/line-review-example.json',
  )
  const outcome: import('../src/lib/performance/types').LineReviewOutcome = { schema: 1, status: 'lexical_mismatch' }
  expect(receipt.context.audio).toMatchObject({ from: 320, to: 20000, sampleRate: 16000 })
  expect(receipt.anchors).toEqual([{ after: 4, frame: 5000 }])
  expect(receipt.units[1]).toEqual({ source: [2, 4], transcript: [2, 4], frames: [3000, 4800], speechLang: 'ru' })
  expect(outcome.status).not.toBe('stale')
  expect(JSON.parse(JSON.stringify(receipt))).toEqual(receipt)
})
