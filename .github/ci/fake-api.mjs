// Usage: node fake-api.mjs PORT LOG
// A local Messages API for the probe of the real Claude Code. The user's text drives the answers, one order per line:
//   tool: NAME {json input}   one tool call per answer, in order, then the results as text
//   say: TEXT                 text sent before the first of these calls
//   slow: SECONDS             text sent little by little
//   wait: SECONDS             silence before the answer
// {{plan}} in an input is the plan file Claude Code named.
// Any other text is answered with its length and digest. Each request is one JSON line in LOG.
import { createHash } from 'node:crypto'
import { appendFileSync } from 'node:fs'
import { createServer } from 'node:http'

const [port, log] = process.argv.slice(2)
let count = 0

const sleep = (ms) => new Promise((done) => setTimeout(done, ms))

const blocks = (message) => (typeof message.content === 'string' ? [{ type: 'text', text: message.content }] : message.content)
const own = (block) => block.type === 'text' && !block.text.trimStart().startsWith('<system-reminder>')
const flat = (content) => (typeof content === 'string' ? content : (content ?? []).map((b) => b.text ?? `[${b.type}]`).join('\n'))

// As it stands inside a JSON string.
const planFile = (messages) => JSON.stringify(messages).match(/[A-Za-z]:(?:\\\\|\/)[^"\s]*?plans(?:\\\\|\/)[\w-]+\.md/)?.[0] ?? 'none'

function plan(body) {
  const messages = body.messages ?? []
  const asked = messages.findLastIndex((m) => m.role === 'user' && blocks(m).some(own) && !blocks(m).some((b) => b.type === 'tool_result'))
  const texts = asked < 0 ? [] : blocks(messages[asked]).filter(own).map((b) => b.text)
  const results = messages.slice(asked + 1).flatMap((m) => (m.role === 'user' ? blocks(m) : [])).filter((b) => b.type === 'tool_result')
  const text = texts.join('\n')
  const orders = [...text.matchAll(/^tool: (\S+) (\{.*\})\s*$/gm)].map(([, name, input]) => ({ name, input: JSON.parse(input.replaceAll('{{plan}}', planFile(messages))) }))
  const say = [...text.matchAll(/^say: ?(.*)$/gm)].map((m) => m[1]).join('\n')
  const slow = Number(text.match(/^slow: (\d+)\s*$/m)?.[1] ?? 0)
  const wait = Number(text.match(/^wait: (\d+)\s*$/m)?.[1] ?? 0)
  const seen = results.map((r) => ({ error: r.is_error === true, text: flat(r.content) }))
  return { texts, orders, say, slow, wait, seen }
}

function answer(body, { texts, orders, say, slow, seen }) {
  if (!body.tools?.length) return { text: texts.some((t) => t.includes('"items"')) ? '{"items": []}' : '{"title": "Sonde été"}' }
  if (seen.length < orders.length) return { tool: orders[seen.length], text: seen.length ? '' : say }
  if (orders.length) return { text: ['results:', ...seen.map((r, i) => `${i + 1}. ${orders[i]?.name} error=${r.error} ${r.text.slice(0, 300)}`)].join('\n') }
  if (slow) return { text: 'slowly '.repeat(slow * 2), every: 500 }
  const last = texts.at(-1) ?? ''
  return { text: `got ${last.length} characters, ${last.split('\n').length} lines, sha ${createHash('sha256').update(last).digest('hex').slice(0, 12)}` }
}

async function stream(res, model, id, made) {
  const send = (type, data) => res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`)
  const usage = { input_tokens: 1200, cache_creation_input_tokens: 0, cache_read_input_tokens: 0, output_tokens: 1 }
  res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache', 'request-id': `req_${id}` })
  send('message_start', { message: { id: `msg_${id}`, type: 'message', role: 'assistant', model, content: [], stop_reason: null, stop_sequence: null, usage } })
  let index = 0
  if (made.text) {
    send('content_block_start', { index, content_block: { type: 'text', text: '' } })
    for (const part of made.every ? made.text.match(/\S+\s*/g) : [made.text]) {
      if (res.destroyed) return
      send('content_block_delta', { index, delta: { type: 'text_delta', text: part } })
      if (made.every) await sleep(made.every)
    }
    send('content_block_stop', { index: index++ })
  }
  if (made.tool) {
    send('content_block_start', { index, content_block: { type: 'tool_use', id: `toolu_${id}`, name: made.tool.name, input: {} } })
    send('content_block_delta', { index, delta: { type: 'input_json_delta', partial_json: JSON.stringify(made.tool.input) } })
    send('content_block_stop', { index })
  }
  send('message_delta', { delta: { stop_reason: made.tool ? 'tool_use' : 'end_turn', stop_sequence: null }, usage: { output_tokens: 20 } })
  send('message_stop', {})
  res.end()
}

const whole = (model, id, made) => ({
  id: `msg_${id}`,
  type: 'message',
  role: 'assistant',
  model,
  content: [made.tool ? { type: 'tool_use', id: `toolu_${id}`, ...made.tool } : { type: 'text', text: made.text }],
  stop_reason: made.tool ? 'tool_use' : 'end_turn',
  stop_sequence: null,
  usage: { input_tokens: 1200, output_tokens: 20 },
})

const json = (res, status, value) => res.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(value))

createServer(async (req, res) => {
  const parts = []
  for await (const part of req) parts.push(part)
  const path = req.url.split('?')[0]
  const n = ++count
  const note = { n, at: new Date().toISOString(), method: req.method, path, agent: req.headers['user-agent'] }
  const write = () => appendFileSync(log, `${JSON.stringify(note)}\n`)
  if (req.method !== 'POST' || !path.startsWith('/v1/messages')) {
    write()
    return json(res, path === '/ready' ? 200 : 404, path === '/ready' ? { ok: true } : { type: 'error', error: { type: 'not_found_error', message: 'not in the fake API' } })
  }
  const body = JSON.parse(Buffer.concat(parts).toString('utf8'))
  const asked = plan(body)
  const system = flat(body.system)
  Object.assign(note, {
    model: body.model,
    stream: body.stream === true,
    tools: (body.tools ?? []).map((t) => t.name),
    messages: body.messages?.length,
    system: system.length,
    shell: system.match(/^.*(?:Shell|Platform|OS Version): .*$/gm),
    texts: asked.texts,
    seen: asked.seen,
  })
  // The first request of a conversation holds what Claude Code says of its skills and context.
  if (body.messages?.length === 1) note.first = { system, content: blocks(body.messages[0]).map((b) => b.text) }
  write()
  if (path.endsWith('/count_tokens')) return json(res, 200, { input_tokens: 1200 })
  const made = answer(body, asked)
  if (asked.wait && note.tools.length) await sleep(asked.wait * 1000)
  if (res.destroyed) return
  return body.stream ? stream(res, body.model, `probe${n}`, made) : json(res, 200, whole(body.model, `probe${n}`, made))
}).listen(Number(port), '127.0.0.1')
