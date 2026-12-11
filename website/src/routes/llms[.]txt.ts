import { createFileRoute } from '@tanstack/react-router'
import { buildLlmsTxt } from '~/lib/markdown'

const body = buildLlmsTxt()

export const Route = createFileRoute('/llms.txt')({
  server: {
    handlers: {
      GET: () =>
        new Response(body, {
          headers: {
            'Content-Type': 'text/plain; charset=utf-8',
            'Cache-Control': 'public, max-age=3600',
          },
        }),
    },
  },
})
