/**
 * The plain tree the playground shows for a parse result.
 *
 * @module
 */

import {
  diagnosticCodeName,
  diagnosticSeverityName,
  sectionKindName,
  syntaxKindName
} from '@intlify/ox-mf2-wasm'

import type {
  ChildHandle,
  DiagnosticLabelView,
  DiagnosticView,
  NodeHandle,
  normalizeResult,
  ParseMessageResult,
  RootHandle,
  SourceView,
  Span,
  TokenHandle,
  TriviaHandle
} from '@intlify/ox-mf2-wasm'

type NormalizedParseResult = ReturnType<typeof normalizeResult>

/**
 * The tree the playground shows for one parse: its roots with their nodes,
 * tokens and trivia, its sources, its diagnostics and its sections.
 *
 * @param result - The parse result.
 * @param summary - The result's normalized summary.
 * @param snapshotBytes - The size of the result's snapshot.
 * @returns The tree, of plain values.
 */
export function serializeParseResult(
  result: ParseMessageResult,
  summary: NormalizedParseResult,
  snapshotBytes: number
): unknown {
  return {
    type: 'OxMf2ParseResult',
    snapshotBytes,
    counts: summary.counts,
    roots: result.roots.map(root => serializeRoot(root, result.source)),
    sources: result.sources.map(serializeSource),
    diagnostics: result.diagnostics.map(serializeDiagnostic),
    sections: summary.sections.map(section => ({
      ...section,
      kindName: sectionKindName(section.kind)
    }))
  }
}

function serializeRoot(root: RootHandle, source: SourceView): unknown {
  return {
    type: 'Root',
    id: root.id,
    node: serializeNode(root.node(), source),
    diagnostics: root.diagnostics().map(serializeDiagnostic)
  }
}

function serializeNode(node: NodeHandle, source: SourceView): unknown {
  const kind = node.kind()

  return {
    type: 'Node',
    id: node.id,
    kind: syntaxKindName(kind),
    kindValue: kind,
    span: copySpan(node.span()),
    children: node.children().map(child => serializeChild(child, source))
  }
}

function serializeChild(child: ChildHandle, source: SourceView): unknown {
  return isNodeHandle(child) ? serializeNode(child, source) : serializeToken(child, source)
}

function serializeToken(token: TokenHandle, source: SourceView): unknown {
  const span = token.span()
  const kind = token.kind()

  return {
    type: 'Token',
    id: token.id,
    kind: syntaxKindName(kind),
    kindValue: kind,
    span: copySpan(span),
    text: source.sourceSlice(span),
    leadingTrivia: token.leadingTrivia().map(trivia => serializeTrivia(trivia, source)),
    trailingTrivia: token.trailingTrivia().map(trivia => serializeTrivia(trivia, source))
  }
}

function serializeTrivia(trivia: TriviaHandle, source: SourceView): unknown {
  const span = trivia.span()
  const kind = trivia.kind()

  return {
    type: 'Trivia',
    id: trivia.id,
    kind: syntaxKindName(kind),
    kindValue: kind,
    span: copySpan(span),
    text: source.sourceSlice(span)
  }
}

function serializeSource(source: SourceView): unknown {
  return {
    type: 'Source',
    id: source.id,
    path: source.path(),
    locale: source.locale(),
    messageId: source.messageId(),
    baseOffset: source.baseOffset()
  }
}

function serializeDiagnostic(diagnostic: DiagnosticView): unknown {
  return {
    type: 'Diagnostic',
    rootId: diagnostic.rootId,
    sourceId: diagnostic.sourceId,
    severity: diagnosticSeverityName(diagnostic.severity),
    severityValue: diagnostic.severity,
    code: diagnosticCodeName(diagnostic.code),
    codeValue: diagnostic.code,
    message: diagnostic.message,
    span: copySpan(diagnostic.span),
    location: diagnostic.location,
    labels: diagnostic.labels.map(serializeDiagnosticLabel)
  }
}

function serializeDiagnosticLabel(label: DiagnosticLabelView): unknown {
  return {
    span: copySpan(label.span),
    message: label.message
  }
}

/**
 * One diagnostic on one line: its severity, code, place and message.
 *
 * @param diagnostic - The diagnostic.
 * @returns The line.
 */
export function formatDiagnostic(diagnostic: DiagnosticView): string {
  const severity = diagnosticSeverityName(diagnostic.severity)
  const code = diagnosticCodeName(diagnostic.code)
  const location = diagnostic.location
    ? `${diagnostic.location.line}:${diagnostic.location.column}`
    : `${diagnostic.span.start}..${diagnostic.span.end}`
  const message = diagnostic.message ?? 'No diagnostic message'

  return `${severity} ${code} at ${location}: ${message}`
}

function copySpan(span: Span): Span {
  return {
    start: span.start,
    end: span.end
  }
}

/**
 * Whether a child of a node is a node rather than a token.
 *
 * @param child - The child.
 * @returns Whether it is a node.
 */
export function isNodeHandle(child: ChildHandle): child is NodeHandle {
  return typeof (child as NodeHandle).childCount === 'function'
}
