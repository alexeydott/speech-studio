import assert from 'node:assert/strict'
import { registry } from './fixtures.mjs'

// Counts come from aligned and reviewed units, not inferred from raw orthography.
export function content(rows) {
  const profiles = new Map()
  for (const row of rows) {
    const { profile, metric, units, errors, status, engine, route, mode, arm } = row
    const entry = registry.corpora.find(c => c.profile === profile)
    assert.ok(entry && entry.metric === metric)
    for (const field of [engine, route, mode, arm]) assert.ok(typeof field === 'string' && field)
    const key = JSON.stringify([profile, engine, route, mode, arm])
    if (!profiles.has(key)) profiles.set(key, {
      profile, metric, engine, route, mode, arm, units: 0, errors: 0, measured: 0, rejected: 0, missing: 0,
    })
    const totals = profiles.get(key)
    assert.ok(['measured', 'rejected', 'missing'].includes(status))
    totals[status]++
    if (status !== 'measured') continue
    assert.notEqual(metric, 'manual')
    assert.ok(Number.isSafeInteger(units) && units > 0)
    assert.ok(Number.isSafeInteger(errors) && errors >= 0)
    totals.units += units
    totals.errors += errors
  }
  return [...profiles.values()].map(row => ({ ...row, rate: row.units ? row.errors / row.units : null }))
}
