/**
 * The suite checker's own readings of the input admission cases, which take
 * everything they read as arguments.
 *
 * An admitted Snapshot stands for a committed vector when it holds the
 * vector's tree read by value: a number as the binary64 its JSON text gives,
 * negative zero as zero, an object's members in any order, and every other
 * node as the vector writes it. A programmatic entry or a call-site sidecar
 * admits a non-empty `safe-label` or a canonical `safe-uri`, which the
 * checker reads by RFC 3986's syntax-based normal form. A case ID names the
 * admitted case or a row's case, or a variation of one, and each kind has
 * its admitted case and a case for each row.
 */

import { isDeepStrictEqual } from 'node:util'

import { normalizeReference, parseReference, recompose } from './uri.mjs'

/** A JSON number's text, the form a fixture writes a Snapshot number in. */
const DECIMAL = /^-?(?:0|[1-9]\d*)(?:\.\d+)?(?:e[+-]?\d+)?$/i

/** Each scheme's default port, which a `safe-uri` leaves out. */
const DEFAULT_PORTS = { http: '80', ws: '80', https: '443', wss: '443' }

/**
 * A Snapshot node in the vectors' notation, which names a terminal marker's
 * bound path `bound`.
 *
 * @param node - The node in the Case Schema's notation.
 * @returns The node in the vectors' notation.
 */
export function vectorNotation(node) {
  if (Array.isArray(node)) {
    return node.map(vectorNotation)
  }
  if (node === null || typeof node !== 'object') {
    return node
  }
  return Object.fromEntries(
    Object.entries(node).map(([name, value]) => [
      name === 'boundPath' ? 'bound' : name,
      vectorNotation(value)
    ])
  )
}

/**
 * Whether a fixture's Snapshot node stands for a vector's node: a number
 * written as a JSON number of the same binary64 value however long, negative
 * zero as zero, an object's [key, node] pairs under unique keys in any order,
 * and every other node as the vector writes it.
 *
 * @param node - The fixture's node, in the Case Schema's notation.
 * @param vector - The vector's node.
 * @returns Whether it does.
 */
export function sameNode(node, vector) {
  if (node === null || typeof node !== 'object' || Object.keys(node).length !== 1) {
    return false
  }
  const [[kind, own]] = Object.entries(node)
  const other = vector?.[kind]
  if (other === undefined) {
    return false
  }
  switch (kind) {
    case 'number':
      return typeof own === 'string' && DECIMAL.test(own) && Number(own) === Number(other)
    case 'array':
      return (
        Array.isArray(own) &&
        own.length === other.length &&
        own.every((item, at) => sameNode(item, other[at]))
      )
    case 'object':
      return (
        Array.isArray(own) &&
        own.length === other.length &&
        own.every(pair => Array.isArray(pair) && pair.length === 2) &&
        new Set(own.map(pair => pair[0])).size === own.length &&
        other.every(([key, value]) => {
          const pair = own.find(candidate => candidate[0] === key)
          return pair !== undefined && sameNode(pair[1], value)
        })
      )
    default:
      return isDeepStrictEqual(vectorNotation(node), vector)
  }
}

/**
 * A vector's node in the Case Schema's notation, which names a terminal
 * marker's bound path `boundPath`.
 *
 * @param node - The node in the vectors' notation.
 * @returns The node in the Case Schema's notation.
 */
export function caseNotation(node) {
  if (Array.isArray(node)) {
    return node.map(caseNotation)
  }
  if (node === null || typeof node !== 'object') {
    return node
  }
  return Object.fromEntries(
    Object.entries(node).map(([name, value]) => [
      name === 'bound' ? 'boundPath' : name,
      caseNotation(value)
    ])
  )
}

/**
 * The admitted Snapshot of a fixture whose Snapshot stands for one of the
 * vectors with that vector's digest: the vector's canonical tree and digest.
 *
 * @param snapshot - The fixture's Snapshot.
 * @param vectors - The committed Snapshot vectors.
 * @returns The admitted Snapshot, or undefined.
 */
export function canonicalSnapshot(snapshot, vectors) {
  const vector = vectors.find(
    candidate =>
      candidate.digest === snapshot?.digest && sameNode(snapshot?.snapshot, candidate.snapshot)
  )
  return vector === undefined
    ? undefined
    : { snapshot: caseNotation(vector.snapshot), digest: vector.digest }
}

/**
 * Whether a payload is a canonical `safe-uri`: an absolute URI with no query
 * or fragment, of a scheme other than `file`, whose authority, when it has
 * one, holds no user information, escapes no byte past ASCII, and has no
 * port or the shortest decimal of one that is not its scheme's default, and
 * which RFC 3986's syntax-based normalization leaves as it is.
 *
 * @param payload - The payload.
 * @returns Whether it is.
 */
export function safeUri(payload) {
  const uri = parseReference(payload)
  if (
    uri === null ||
    uri.scheme === undefined ||
    uri.query !== undefined ||
    uri.fragment !== undefined ||
    uri.scheme === 'file'
  ) {
    return false
  }
  if (uri.authority !== undefined) {
    const host = uri.authority.slice(uri.authority.lastIndexOf(']') + 1)
    const port = host.includes(':') ? host.slice(host.indexOf(':') + 1) : undefined
    if (
      uri.authority.includes('@') ||
      /%[89a-f]/i.test(uri.authority) ||
      (port !== undefined && (!/^(?:0|[1-9]\d*)$/.test(port) || DEFAULT_PORTS[uri.scheme] === port))
    ) {
      return false
    }
  }
  return recompose(normalizeReference(uri)) === payload
}

/**
 * Whether a programmatic entry or a call-site sidecar admits a locator: a
 * non-empty `safe-label` or a canonical `safe-uri`.
 *
 * @param variant - The candidate's variant.
 * @param payload - Its payload.
 * @returns Whether it does.
 */
export const programmaticLocator = (variant, payload) =>
  (variant === 'safe-label' && payload !== '') || (variant === 'safe-uri' && safeUri(payload))

/**
 * The ID of the case for a row of a kind's precedence: the row's check, and
 * its reason when the check repeats in the precedence.
 *
 * @param short - The kind's short name in case IDs.
 * @param row - The row.
 * @param rows - The kind's precedence.
 * @returns The case ID.
 */
export const rowCaseId = (short, row, rows) =>
  rows.filter(other => other.check === row.check).length > 1
    ? `015-admission-${short}-${row.check}-${row.reason}`
    : `015-admission-${short}-${row.check}`

/**
 * Whether a case ID names a case: it is that case's ID, or that ID and a
 * variation's name.
 *
 * @param id - The case ID.
 * @param named - The named case's ID.
 * @returns Whether it does.
 */
export const namesCase = (id, named) => id === named || id.startsWith(`${named}-`)

/**
 * The cases of a kind's own that the suite does not list: its admitted case
 * and the case for each row of its precedence.
 *
 * @param short - The kind's short name in case IDs.
 * @param rows - The kind's precedence.
 * @param listed - The IDs the suite lists for the kind.
 * @returns The IDs of the kind's own cases that are missing, in order.
 */
export function missingOwnCases(short, rows, listed) {
  const own = [`015-admission-${short}-admitted`, ...rows.map(row => rowCaseId(short, row, rows))]
  return own.filter(id => !listed.has(id))
}
