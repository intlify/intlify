import { init, normalizeResult, parseMessage } from '@intlify/ox-mf2-wasm'
import { computed, onMounted, ref } from 'vue'

import { formatDiagnostic, serializeParseResult } from '../ast/serializeParseResult.ts'

import type { ParserOptions, ParseView } from '../types/playground'
import type { Ref } from 'vue'

const emptyCounts = {
  diagnostics: 0,
  nodes: 0,
  roots: 0,
  sources: 0,
  tokens: 0,
  trivia: 0
} as const

type UseMf2ParserOptions = {
  options: ParserOptions
  source: Ref<string>
}

/**
 * Initialize the WASM parser and expose a reactive parse view.
 *
 * @param options - Parser option state.
 * @returns Reactive parse view for the current source text.
 */
export function useMf2Parser({ options, source }: UseMf2ParserOptions) {
  const wasmReady = ref(false)
  const wasmError = ref<string | null>(null)

  onMounted(async () => {
    try {
      await init()
      wasmReady.value = true
    } catch (error) {
      wasmError.value = error instanceof Error ? error.message : String(error)
    }
  })

  const parseView = computed<ParseView>(() => {
    if (!wasmReady.value) {
      if (wasmError.value) {
        return {
          status: 'error',
          ast: createErrorAst(wasmError.value),
          diagnostics: [wasmError.value],
          duration: null,
          snapshotBytes: 0,
          counts: emptyCounts
        }
      }

      return {
        status: 'loading',
        ast: null,
        diagnostics: ['Initializing WASM runtime...'],
        duration: null,
        snapshotBytes: 0,
        counts: emptyCounts
      }
    }

    const start = performance.now()

    try {
      const result = parseMessage(
        {
          source: source.value,
          path: 'playground.mf2',
          messageId: 'playground'
        },
        {
          collectTrivia: options.collectTrivia,
          includeDiagnostics: true,
          includeSourceText: options.includeSourceText,
          includeTrivia: options.includeTrivia
        }
      )
      const summary = normalizeResult(result)
      const diagnostics = result.diagnostics.map(formatDiagnostic)
      const snapshotBytes = result.snapshot.toBytes().byteLength

      return {
        status: diagnostics.length === 0 ? 'ok' : 'invalid',
        ast: serializeParseResult(result, summary, snapshotBytes),
        diagnostics,
        duration: performance.now() - start,
        snapshotBytes,
        counts: summary.counts
      }
    } catch (error) {
      return {
        status: 'error',
        ast: createErrorAst(error instanceof Error ? error.message : String(error)),
        diagnostics: [error instanceof Error ? error.message : String(error)],
        duration: performance.now() - start,
        snapshotBytes: 0,
        counts: emptyCounts
      }
    }
  })

  return {
    parseView
  }
}

function createErrorAst(message: string): unknown {
  return {
    type: 'OxMf2Error',
    message
  }
}
