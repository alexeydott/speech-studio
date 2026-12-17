import { content } from './measures.mjs'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { packet, journal } from './blind.mjs'
import { plan } from './plan.mjs'

const [, , command, input, output] = process.argv
const read = file => JSON.parse(readFileSync(file, 'utf8'))
const json = data => JSON.stringify(data, null, 2) + '\n'
if (command === 'content') { process.stdout.write(json(content(read(input)))) }
else if (command === 'plan') {
  process.stdout.write(json(plan(input ?? 'style')))
} else if (command === 'packet') {
  const data = packet(read(input), path => readFileSync(path))
  mkdirSync(output, { mode: 0o700 })
  for (const name of ['key', 'listener'])
    writeFileSync(join(output, name + '.json'), json(data[name]), { mode: 0o600, flag: 'wx' })
} else if (command === 'journal') {
  process.stdout.write(json(journal(read(input), read(output))))
} else {
  throw Error('content rows.json | plan [style|line|VC|rank_only] | packet manifest.json new-dir | journal key.json answers.json')
}
